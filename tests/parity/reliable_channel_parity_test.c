/*
 * reliable_channel_parity_test.c
 *
 * Runs the original C reliable channel
 * (src/engine/network/transport/reliable_channel.c) and the Rust port
 * (libengine_rs, rust/engine_net_transport/src/reliable_channel.rs) side by
 * side on the same random operation sequences. Each side has two channels
 * talking to each other through a simulated network that drops, duplicates,
 * reorders, truncates and corrupts datagrams; the driver also calls every
 * exported function directly with random (sometimes hostile) arguments.
 *
 * The clock, the UDP send and the logger are stubbed once and shared by
 * both sides. Before each call the driver records which side runs, so it
 * can compare per call:
 *   - every return value and out-parameter,
 *   - every datagram sent (bytes, destination, socket),
 *   - every log line (level, category and the formatted text),
 * and, every few steps and at the end, the whole public ReliableChannel
 * struct (every field and the bytes behind every buffered packet).
 *
 * The C reference is built with -fwrapv: sequence_diff computes
 * (i32)b - (i32)a, which overflows (undefined behaviour) once two sequence
 * numbers are 2^31 apart. The Rust port wraps, which is what -fwrapv makes
 * C do. Some seeds start the sequence numbers just below 2^32 so wrapping
 * is exercised.
 */

#include "include/network/transport/reliable_channel.h"

#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifndef PARITY_REPORT_ONLY
#define PARITY_REPORT_ONLY 0
#endif

/* Implemented in reliable_channel.c, not declared in the header. */
void reliable_channel_send_packet(ReliableChannel *channel,
                                  ReliablePacket *packet);
void reliable_channel_process_packet(ReliableChannel *channel, const u8 *data,
                                     u32 size);
void reliable_channel_process_data_packet(ReliableChannel *channel,
                                          u32 sequence, const u8 *data,
                                          u32 size);
void reliable_channel_retransmit_lost_packets(ReliableChannel *channel,
                                              u64 current_time);
void reliable_channel_cleanup_old_packets(ReliableChannel *channel,
                                          u64 current_time);
void reliable_channel_cleanup_acked_packets(ReliableChannel *channel);
void reliable_channel_get_statistics(const ReliableChannel *channel,
                                     u32 *out_packets_sent,
                                     u32 *out_packets_received,
                                     u32 *out_packets_lost, f32 *out_rtt_ms);
void reliable_channel_reset_statistics(ReliableChannel *channel);
bool reliable_channel_is_connected(const ReliableChannel *channel);

/* ---- the original C implementation, renamed by the build ---- */
ReliableChannel *c_ref_reliable_channel_create(ReliableMode mode,
                                               UDPSocket *socket,
                                               const NetworkAddress *address);
void c_ref_reliable_channel_destroy(ReliableChannel *channel);
bool c_ref_reliable_channel_send(ReliableChannel *channel, const void *data,
                                 u32 size);
bool c_ref_reliable_channel_receive(ReliableChannel *channel, void *data,
                                    u32 *size);
void c_ref_reliable_channel_update(ReliableChannel *channel, f32 delta_time);
void c_ref_reliable_channel_send_ack(ReliableChannel *channel);
void c_ref_reliable_channel_process_ack(ReliableChannel *channel, u32 ack,
                                        u32 ack_bits);
void c_ref_reliable_channel_send_packet(ReliableChannel *channel,
                                        ReliablePacket *packet);
void c_ref_reliable_channel_process_packet(ReliableChannel *channel,
                                           const u8 *data, u32 size);
void c_ref_reliable_channel_process_data_packet(ReliableChannel *channel,
                                                u32 sequence, const u8 *data,
                                                u32 size);
void c_ref_reliable_channel_retransmit_lost_packets(ReliableChannel *channel,
                                                    u64 current_time);
void c_ref_reliable_channel_cleanup_old_packets(ReliableChannel *channel,
                                                u64 current_time);
void c_ref_reliable_channel_cleanup_acked_packets(ReliableChannel *channel);
void c_ref_reliable_channel_get_statistics(const ReliableChannel *channel,
                                           u32 *out_packets_sent,
                                           u32 *out_packets_received,
                                           u32 *out_packets_lost,
                                           f32 *out_rtt_ms);
void c_ref_reliable_channel_reset_statistics(ReliableChannel *channel);
bool c_ref_reliable_channel_is_connected(const ReliableChannel *channel);

/* ---- comparison bookkeeping ---- */
static u32 g_rng = 1;
static unsigned long g_checks, g_fail;
static u32 g_seed, g_step;
static const char *g_op = "";

static u32 rnd(void) {
  u32 x = g_rng;
  x ^= x << 13;
  x ^= x >> 17;
  x ^= x << 5;
  return g_rng = x;
}

static u32 below(u32 n) { return n ? rnd() % n : 0; }

static void report(const char *what, unsigned long long c,
                   unsigned long long r) {
  g_fail++;
  if (g_fail <= 20)
    fprintf(stderr, "MISMATCH seed %u step %u (%s) %s: C %llu, Rust %llu\n",
            g_seed, g_step, g_op, what, c, r);
}

static void same_u64(unsigned long long c, unsigned long long r,
                     const char *what) {
  g_checks++;
  if (c != r)
    report(what, c, r);
}

static void same_bytes(const void *c, const void *r, size_t n,
                       const char *what) {
  g_checks++;
  if (n && memcmp(c, r, n) != 0)
    report(what, 0, 1);
}

/* ---- stubs shared by both sides ---- */
enum { SIDE_C = 0, SIDE_RUST = 1, NCH = 2 };
#define QUEUE_MAX 64
#define DGRAM_MAX (12 + 1300)

typedef struct {
  u8 data[DGRAM_MAX];
  u32 size;
} Datagram;

/* What one side did during one call. */
typedef struct {
  u64 send_hash, log_hash;
  u32 sends, logs;
  char first_log[160];
} Record;

static UDPSocket g_socket[2][NCH];
static Record g_rec[2];
static int g_side = SIDE_C;
static u64 g_now_ms = 1000;
static bool g_allow_send = true;
/* g_queue[side][k]: datagrams on their way to channel k of that side. */
static Datagram g_queue[2][NCH][QUEUE_MAX];
static int g_queue_len[2][NCH];

static u64 fnv(u64 h, const void *p, size_t n) {
  const u8 *b = p;
  for (size_t i = 0; i < n; i++)
    h = (h ^ b[i]) * 1099511628211ull;
  return h;
}

u64 get_current_time_ms(void) { return g_now_ms; }

void unified_logger_log(LogLevel level, LogCategory category, const char *file,
                        int line, const char *function, const char *format,
                        ...) {
  (void)file;
  (void)line;
  (void)function;
  char text[512];
  va_list ap;
  va_start(ap, format);
  vsnprintf(text, sizeof text, format, ap);
  va_end(ap);
  Record *rec = &g_rec[g_side];
  int fields[2] = {(int)level, (int)category};
  rec->log_hash = fnv(rec->log_hash, fields, sizeof fields);
  rec->log_hash = fnv(rec->log_hash, text, strlen(text) + 1);
  if (rec->logs++ == 0)
    snprintf(rec->first_log, sizeof rec->first_log, "%s", text);
}

bool udp_socket_send_to(UDPSocket *socket, const NetworkAddress *address,
                        const void *data, u32 size) {
  Record *rec = &g_rec[g_side];
  rec->sends++;
  /* Which local channel is sending, from the socket it was created with. */
  int from = -1;
  for (int k = 0; k < NCH; k++)
    if (socket == &g_socket[g_side][k])
      from = k;
  rec->send_hash = fnv(rec->send_hash, &from, sizeof from);
  /* Field by field: struct padding is not part of the result. */
  rec->send_hash = fnv(rec->send_hash, address->address, sizeof address->address);
  rec->send_hash = fnv(rec->send_hash, &address->port, sizeof address->port);
  rec->send_hash = fnv(rec->send_hash, &address->addr, sizeof address->addr);
  rec->send_hash = fnv(rec->send_hash, &size, sizeof size);
  rec->send_hash = fnv(rec->send_hash, data, size);
  if (!g_allow_send)
    return false;
  if (from >= 0 && size <= DGRAM_MAX) {
    int to = 1 - from;
    if (g_queue_len[g_side][to] < QUEUE_MAX) {
      Datagram *d = &g_queue[g_side][to][g_queue_len[g_side][to]++];
      memcpy(d->data, data, size);
      d->size = size;
    }
  }
  return true;
}

/* Run `CALL_C` as the C side and `CALL_R` as the Rust side, then compare
 * what each did through the stubs. */
#define BOTH(CALL_C, CALL_R)                                                   \
  do {                                                                         \
    memset(g_rec, 0, sizeof g_rec);                                            \
    g_side = SIDE_C;                                                           \
    CALL_C;                                                                    \
    g_side = SIDE_RUST;                                                        \
    CALL_R;                                                                    \
    g_side = SIDE_C;                                                           \
    compare_records();                                                         \
  } while (0)

static void compare_records(void) {
  same_u64(g_rec[0].sends, g_rec[1].sends, "datagrams sent");
  same_u64(g_rec[0].send_hash, g_rec[1].send_hash, "datagram bytes");
  same_u64(g_rec[0].logs, g_rec[1].logs, "log lines");
  g_checks++;
  if (g_rec[0].log_hash != g_rec[1].log_hash) {
    report("log text", g_rec[0].log_hash, g_rec[1].log_hash);
    if (g_fail <= 20)
      fprintf(stderr, "  first C log: \"%s\"\n  first Rust log: \"%s\"\n",
              g_rec[0].first_log, g_rec[1].first_log);
  }
}

/* ---- channels ---- */
static ReliableChannel *g_c[NCH], *g_r[NCH];

static NetworkAddress address_for(int k) {
  NetworkAddress a;
  memset(&a, 0, sizeof a);
  snprintf(a.address, sizeof a.address, "10.0.0.%d", k + 1);
  a.port = (u16)(27015 + k);
  /* struct sockaddr_in: opaque bytes here, copied as they are. */
  u32 raw[4] = {0x0A000001u + (u32)k, 0x01020304u, 0, 0xFFu};
  memcpy(&a.addr, raw, sizeof a.addr < sizeof raw ? sizeof a.addr : sizeof raw);
  return a;
}

static void compare_channel(int k, bool deep) {
  const ReliableChannel *c = g_c[k], *r = g_r[k];
  same_u64(c == NULL, r == NULL, "channel exists");
  if (!c || !r)
    return;
  same_u64(c->mode, r->mode, "mode");
  same_u64(c->socket == &g_socket[SIDE_C][k], r->socket == &g_socket[SIDE_RUST][k],
           "socket");
  same_bytes(c->remote_address.address, r->remote_address.address,
             sizeof c->remote_address.address, "remote_address.address");
  same_u64(c->remote_address.port, r->remote_address.port,
           "remote_address.port");
  same_bytes(&c->remote_address.addr, &r->remote_address.addr,
             sizeof c->remote_address.addr, "remote_address.addr");
  same_u64(c->send_sequence, r->send_sequence, "send_sequence");
  same_u64(c->send_head, r->send_head, "send_head");
  same_u64(c->send_tail, r->send_tail, "send_tail");
  same_u64(c->send_count, r->send_count, "send_count");
  same_u64(c->recv_sequence, r->recv_sequence, "recv_sequence");
  same_u64(c->recv_head, r->recv_head, "recv_head");
  same_u64(c->recv_tail, r->recv_tail, "recv_tail");
  same_u64(c->recv_count, r->recv_count, "recv_count");
  same_u64(c->remote_sequence, r->remote_sequence, "remote_sequence");
  same_u64(c->ack_bits, r->ack_bits, "ack_bits");
  same_u64(c->last_ack, r->last_ack, "last_ack");
  same_u64(c->last_ack_bits, r->last_ack_bits, "last_ack_bits");
  same_u64(c->last_ack_send_time, r->last_ack_send_time, "last_ack_send_time");
  same_u64(c->last_ack_receive_time, r->last_ack_receive_time,
           "last_ack_receive_time");
  same_u64(c->packets_sent, r->packets_sent, "packets_sent");
  same_u64(c->packets_received, r->packets_received, "packets_received");
  same_u64(c->packets_resent, r->packets_resent, "packets_resent");
  same_u64(c->packets_dropped, r->packets_dropped, "packets_dropped");
  same_u64(c->acks_sent, r->acks_sent, "acks_sent");
  same_u64(c->acks_received, r->acks_received, "acks_received");
  same_bytes(&c->rtt_ms, &r->rtt_ms, sizeof c->rtt_ms, "rtt_ms");
  same_bytes(&c->packet_loss_rate, &r->packet_loss_rate,
             sizeof c->packet_loss_rate, "packet_loss_rate");
  same_u64(c->is_initialized, r->is_initialized, "is_initialized");
  if (!deep)
    return;
  for (u32 i = 0; i < RELIABLE_CHANNEL_BUFFER_SIZE; i++) {
    const ReliablePacket *pc = &c->send_buffer[i], *pr = &r->send_buffer[i];
    same_u64(pc->sequence, pr->sequence, "send slot sequence");
    same_u64(pc->data == NULL, pr->data == NULL, "send slot data");
    same_u64(pc->size, pr->size, "send slot size");
    same_u64(pc->timestamp, pr->timestamp, "send slot timestamp");
    same_u64(pc->retry_count, pr->retry_count, "send slot retry_count");
    same_u64(pc->acked, pr->acked, "send slot acked");
    same_u64(pc->in_flight, pr->in_flight, "send slot in_flight");
    if (pc->data && pr->data && pc->size == pr->size)
      same_bytes(pc->data, pr->data, pc->size, "send slot bytes");
  }
  for (u32 i = 0; i < RELIABLE_CHANNEL_BUFFER_SIZE; i++) {
    const ReceivedPacket *pc = &c->recv_buffer[i], *pr = &r->recv_buffer[i];
    same_u64(pc->sequence, pr->sequence, "recv slot sequence");
    same_u64(pc->data == NULL, pr->data == NULL, "recv slot data");
    same_u64(pc->size, pr->size, "recv slot size");
    same_u64(pc->received, pr->received, "recv slot received");
    if (pc->data && pr->data && pc->size == pr->size)
      same_bytes(pc->data, pr->data, pc->size, "recv slot bytes");
  }
}

static void create_pair(int k, ReliableMode mode) {
  NetworkAddress a = address_for(1 - k);
  BOTH(g_c[k] = c_ref_reliable_channel_create(mode, &g_socket[SIDE_C][k], &a),
       g_r[k] = reliable_channel_create(mode, &g_socket[SIDE_RUST][k], &a));
  g_queue_len[SIDE_C][k] = g_queue_len[SIDE_RUST][k] = 0;
}

static void destroy_pair(int k) {
  BOTH(c_ref_reliable_channel_destroy(g_c[k]),
       reliable_channel_destroy(g_r[k]));
  g_c[k] = g_r[k] = NULL;
}

/* A sequence number near `base`, or anywhere. */
static u32 near(u32 base) {
  switch (below(4)) {
  case 0:
    return rnd();
  case 1:
    return base + below(40) - 20;
  default:
    return base + below(8) - 4;
  }
}

static void fill(u8 *buf, u32 n) {
  for (u32 i = 0; i < n; i++)
    buf[i] = (u8)rnd();
}

static void take_datagram(Datagram *out_c, Datagram *out_r, int k,
                          bool *have) {
  int n = g_queue_len[SIDE_C][k];
  same_u64(n, g_queue_len[SIDE_RUST][k], "network queue length");
  if (g_queue_len[SIDE_RUST][k] < n)
    n = g_queue_len[SIDE_RUST][k];
  *have = n > 0;
  if (!*have)
    return;
  /* Mostly in order, sometimes reordered. */
  int idx = below(4) ? 0 : (int)below((u32)n);
  bool keep = below(10) == 0; /* duplicate: deliver and leave it queued */
  *out_c = g_queue[SIDE_C][k][idx];
  *out_r = g_queue[SIDE_RUST][k][idx];
  if (!keep) {
    for (int s = 0; s < 2; s++) {
      memmove(&g_queue[s][k][idx], &g_queue[s][k][idx + 1],
              (size_t)(g_queue_len[s][k] - idx - 1) * sizeof(Datagram));
      g_queue_len[s][k]--;
    }
  }
}

static void step(void) {
  int k = (int)below(NCH);
  ReliableChannel *c = g_c[k], *r = g_r[k];
  u32 op = below(100);

  if (op < 20) {
    g_op = "send";
    static u8 payload[1300];
    u32 size;
    switch (below(10)) {
    case 0:
      size = 0;
      break;
    case 1:
      size = 1199 + below(3);
      break;
    case 2:
      size = below(1300);
      break;
    default:
      size = 1 + below(48);
    }
    fill(payload, size);
    bool null_data = below(40) == 0;
    bool rc = false, rr = false;
    BOTH(rc = c_ref_reliable_channel_send(c, null_data ? NULL : payload, size),
         rr = reliable_channel_send(r, null_data ? NULL : payload, size));
    same_u64(rc, rr, "send result");
  } else if (op < 45) {
    g_op = "deliver";
    Datagram dc, dr;
    bool have;
    take_datagram(&dc, &dr, k, &have);
    if (!have)
      return;
    u32 mutate = below(12);
    if (mutate == 0 && below(2) == 0) {
      return; /* dropped */
    } else if (mutate == 1) {
      u32 cut = below(dc.size + 1);
      dc.size = dr.size = cut;
    } else if (mutate == 2 && dc.size) {
      u32 bit = below(dc.size * 8);
      dc.data[bit / 8] ^= (u8)(1u << (bit % 8));
      if (bit / 8 < dr.size)
        dr.data[bit / 8] ^= (u8)(1u << (bit % 8));
    }
    BOTH(c_ref_reliable_channel_process_packet(c, dc.data, dc.size),
         reliable_channel_process_packet(r, dr.data, dr.size));
  } else if (op < 50) {
    g_op = "process_packet(raw)";
    u8 buf[64];
    u32 size = below(48);
    fill(buf, sizeof buf);
    if (c && size >= 12) {
      u32 hdr[3] = {near(c->recv_sequence), near(c->send_sequence),
                    below(2) ? rnd() : 0};
      memcpy(buf, hdr, sizeof hdr);
    }
    bool null_data = below(30) == 0;
    BOTH(c_ref_reliable_channel_process_packet(c, null_data ? NULL : buf, size),
         reliable_channel_process_packet(r, null_data ? NULL : buf, size));
  } else if (op < 55) {
    g_op = "process_ack";
    u32 ack = c ? near(c->send_sequence) : rnd();
    u32 bits = below(3) ? rnd() : 0xFFFFFFFFu;
    BOTH(c_ref_reliable_channel_process_ack(c, ack, bits),
         reliable_channel_process_ack(r, ack, bits));
  } else if (op < 59) {
    g_op = "process_data_packet";
    u8 buf[32];
    fill(buf, sizeof buf);
    u32 seq = c ? near(c->recv_sequence) : rnd();
    u32 size = below(10) ? 1 + below(32) : 0;
    bool null_data = below(20) == 0;
    BOTH(c_ref_reliable_channel_process_data_packet(
             c, seq, null_data ? NULL : buf, size),
         reliable_channel_process_data_packet(r, seq, null_data ? NULL : buf,
                                              size));
  } else if (op < 72) {
    g_op = "receive";
    static u8 out_c[1300], out_r[1300];
    memset(out_c, 0xEE, sizeof out_c);
    memset(out_r, 0xEE, sizeof out_r);
    u32 cap = below(4) ? 1300 : below(64);
    u32 nc = cap, nr = cap;
    u32 shape = below(30);
    bool rc = false, rr = false;
    BOTH(rc = c_ref_reliable_channel_receive(c, shape == 0 ? NULL : out_c,
                                             shape == 1 ? NULL : &nc),
         rr = reliable_channel_receive(r, shape == 0 ? NULL : out_r,
                                       shape == 1 ? NULL : &nr));
    same_u64(rc, rr, "receive result");
    same_u64(nc, nr, "receive size");
    same_bytes(out_c, out_r, sizeof out_c, "receive bytes");
  } else if (op < 80) {
    g_op = "update";
    g_now_ms += below(4) ? below(160) : below(7000);
    float dt = (float)below(200) / 1000.0f;
    BOTH(c_ref_reliable_channel_update(c, dt),
         reliable_channel_update(r, dt));
  } else if (op < 85) {
    g_op = "send_ack";
    BOTH(c_ref_reliable_channel_send_ack(c), reliable_channel_send_ack(r));
  } else if (op < 88) {
    g_op = "maintenance";
    u64 when = g_now_ms + below(8000) - below(2000);
    switch (below(3)) {
    case 0:
      BOTH(c_ref_reliable_channel_retransmit_lost_packets(c, when),
           reliable_channel_retransmit_lost_packets(r, when));
      break;
    case 1:
      BOTH(c_ref_reliable_channel_cleanup_old_packets(c, when),
           reliable_channel_cleanup_old_packets(r, when));
      break;
    default:
      BOTH(c_ref_reliable_channel_cleanup_acked_packets(c),
           reliable_channel_cleanup_acked_packets(r));
    }
  } else if (op < 91) {
    g_op = "send_packet";
    u32 slot = below(RELIABLE_CHANNEL_BUFFER_SIZE);
    if (c && r && below(3)) {
      /* A slot that holds data, when there is one nearby. */
      for (u32 i = 0; i < 64; i++) {
        u32 s = (c->send_head + i) % RELIABLE_CHANNEL_BUFFER_SIZE;
        if (c->send_buffer[s].data) {
          slot = s;
          break;
        }
      }
    }
    bool null_packet = below(20) == 0 || !c || !r;
    BOTH(c_ref_reliable_channel_send_packet(
             c, null_packet ? NULL : &c->send_buffer[slot]),
         reliable_channel_send_packet(r, null_packet ? NULL
                                                     : &r->send_buffer[slot]));
  } else if (op < 94) {
    g_op = "get_statistics";
    u32 sc = 7, sr = 7, rc = 7, rr = 7, lc = 7, lr = 7;
    f32 tc = 7.0f, tr = 7.0f;
    u32 mask = below(16);
    BOTH(c_ref_reliable_channel_get_statistics(
             c, mask & 1 ? NULL : &sc, mask & 2 ? NULL : &rc,
             mask & 4 ? NULL : &lc, mask & 8 ? NULL : &tc),
         reliable_channel_get_statistics(
             r, mask & 1 ? NULL : &sr, mask & 2 ? NULL : &rr,
             mask & 4 ? NULL : &lr, mask & 8 ? NULL : &tr));
    same_u64(sc, sr, "stats sent");
    same_u64(rc, rr, "stats received");
    same_u64(lc, lr, "stats lost");
    same_bytes(&tc, &tr, sizeof tc, "stats rtt");
  } else if (op < 95) {
    g_op = "reset_statistics";
    BOTH(c_ref_reliable_channel_reset_statistics(c),
         reliable_channel_reset_statistics(r));
  } else if (op < 97) {
    g_op = "is_connected";
    bool rc = false, rr = false;
    BOTH(rc = c_ref_reliable_channel_is_connected(c),
         rr = reliable_channel_is_connected(r));
    same_u64(rc, rr, "is_connected");
  } else if (op < 99) {
    g_op = "allow_send";
    g_allow_send = below(4) != 0;
  } else {
    g_op = "recreate";
    if (below(3) == 0) {
      /* create() rejects a missing socket or address */
      NetworkAddress a = address_for(k);
      ReliableChannel *xc = NULL, *xr = NULL;
      bool no_socket = below(2);
      BOTH(xc = c_ref_reliable_channel_create(
               RELIABLE_MODE_RELIABLE, no_socket ? NULL : &g_socket[0][k],
               no_socket ? &a : NULL),
           xr = reliable_channel_create(
               RELIABLE_MODE_RELIABLE, no_socket ? NULL : &g_socket[1][k],
               no_socket ? &a : NULL));
      same_u64(xc == NULL, xr == NULL, "create(NULL)");
      return;
    }
    if (g_c[k])
      destroy_pair(k);
    if (below(5))
      create_pair(k, (ReliableMode)below(4));
  }
}

int main(void) {
  const u32 seeds = 200, steps = 1500;
  for (g_seed = 1; g_seed <= seeds; g_seed++) {
    g_rng = g_seed * 2654435761u + 11;
    g_now_ms = 1000 + below(100000);
    g_allow_send = true;
    g_op = "create";
    for (int k = 0; k < NCH; k++)
      create_pair(k, (ReliableMode)below(4));
    if (g_seed % 4 == 0) {
      /* Start just below 2^32 so the sequence numbers wrap. */
      u32 start = 0xFFFFFFFFu - below(40);
      for (int k = 0; k < NCH; k++) {
        g_c[k]->send_sequence = g_r[k]->send_sequence = start;
        g_c[k]->recv_sequence = g_r[k]->recv_sequence = start;
      }
    }
    for (g_step = 0; g_step < steps; g_step++) {
      step();
      for (int k = 0; k < NCH; k++)
        compare_channel(k, g_step % 16 == 0);
    }
    g_op = "final";
    for (int k = 0; k < NCH; k++) {
      compare_channel(k, true);
      if (g_c[k] || g_r[k])
        destroy_pair(k);
    }
  }

  printf("reliable channel parity: %u seeds x %u steps, %lu comparisons, "
         "%lu mismatches\n",
         seeds, steps, g_checks, g_fail);
  if (g_fail && !PARITY_REPORT_ONLY)
    return 1;
  return 0;
}
