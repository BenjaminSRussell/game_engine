/*
 * net_rpc_parity_test.c
 *
 * Runs the original C packet serialisation and RPC system
 * (src/engine/network/packet.c, src/engine/network/rpc_system.c) and the
 * Rust port (libengine_rs, rust/engine_net_rpc) side by side on the same
 * random operation sequences: every packet_* and rpc_* function is called
 * with random (sometimes hostile) arguments, RPC datagrams one side sent are
 * fed back in (intact, truncated or corrupted), and acks and responses are
 * built for the request ids in flight.
 *
 * The logger and the network send functions are stubbed once and shared by
 * both sides. Before each call the driver records which side runs, so it can
 * compare per call:
 *   - every return value and out-parameter,
 *   - every datagram sent (function, client id, packet type, bytes), and the
 *     send result the stub returned,
 *   - every RPC handler and response callback call (arguments, payload bytes,
 *     the response packet),
 *   - every log line (level, category and the formatted text),
 * and the whole Packet / FragmentBuffer / FragmentHeader each call touched.
 *
 * Inputs the C code cannot handle without undefined behaviour are not
 * generated (the Rust port refuses them instead):
 *   - packet_write_bytes with a size of 65534 or 65535 (2 + size wraps to a
 *     small uint16_t and the bounds check passes),
 *   - packet_compress / packet_decompress with a length above 1400, or
 *     packet_decompress with a length below 16 (the payload size wraps),
 *   - a Packet whose length is above 1400 passed to any reader,
 *   - a response callback reading its packet when the response had no data
 *     (rpc_system.c then passes an uninitialised Packet).
 */

#include "include/core/logger.h"
#include "include/network/network_manager.h"
#include "include/network/network_types.h"
#include "include/network/packet.h"
#include "include/network/rpc_system.h"

#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifndef PARITY_REPORT_ONLY
#define PARITY_REPORT_ONLY 0
#endif

/* ---- the original C implementation, renamed by the build ---- */
void c_ref_packet_init_write(Packet *packet, uint8_t type, uint8_t flags);
bool c_ref_packet_init_read(Packet *packet, const void *data, uint16_t size);
bool c_ref_packet_write_u8(Packet *packet, uint8_t value);
bool c_ref_packet_write_u16(Packet *packet, uint16_t value);
bool c_ref_packet_write_u32(Packet *packet, uint32_t value);
bool c_ref_packet_write_u64(Packet *packet, uint64_t value);
bool c_ref_packet_write_i8(Packet *packet, int8_t value);
bool c_ref_packet_write_i16(Packet *packet, int16_t value);
bool c_ref_packet_write_i32(Packet *packet, int32_t value);
bool c_ref_packet_write_float(Packet *packet, float value);
bool c_ref_packet_write_string(Packet *packet, const char *str);
bool c_ref_packet_write_bytes(Packet *packet, const void *data, uint16_t size);
bool c_ref_packet_read_u8(Packet *packet, uint8_t *value);
bool c_ref_packet_read_u16(Packet *packet, uint16_t *value);
bool c_ref_packet_read_u32(Packet *packet, uint32_t *value);
bool c_ref_packet_read_u64(Packet *packet, uint64_t *value);
bool c_ref_packet_read_i8(Packet *packet, int8_t *value);
bool c_ref_packet_read_i16(Packet *packet, int16_t *value);
bool c_ref_packet_read_i32(Packet *packet, int32_t *value);
bool c_ref_packet_read_float(Packet *packet, float *value);
bool c_ref_packet_read_string(Packet *packet, char *buffer,
                              uint16_t buffer_size);
bool c_ref_packet_read_bytes(Packet *packet, void *buffer, uint16_t size);
PacketHeader c_ref_packet_get_header(const Packet *packet);
bool c_ref_packet_read_fragment_header(Packet *packet, FragmentHeader *header);
uint16_t c_ref_packet_finalize(Packet *packet);
uint16_t c_ref_packet_fragment_data(const void *data, uint32_t size,
                                    uint8_t type, uint8_t flags,
                                    Packet *fragments, uint16_t max_fragments);
bool c_ref_packet_reassemble_fragment(FragmentBuffer *buffer,
                                      const Packet *fragment);
bool c_ref_packet_compress(Packet *packet);
bool c_ref_packet_decompress(Packet *packet);

void c_ref_rpc_init(void);
void c_ref_rpc_shutdown(void);
void c_ref_rpc_update(float delta_time);
void c_ref_rpc_register(const char *name, RPCHandler handler);
bool c_ref_rpc_dispatch(const char *name, uint32_t sender_id,
                        uint32_t request_id, void *data, uint32_t size);
void c_ref_rpc_send(const char *name, void *data, uint32_t size);
void c_ref_rpc_send_reliable(const char *name, void *data, uint32_t size);
uint32_t c_ref_rpc_call(const char *name, Packet *params, RpcCallback callback,
                        void *user_data);
void c_ref_rpc_reply(uint32_t target_id, uint32_t request_id, Packet *results);
void c_ref_rpc_broadcast(const char *name, void *data, uint32_t size);
void c_ref_rpc_broadcast_reliable(const char *name, void *data, uint32_t size);
void c_ref_rpc_send_to_client(uint32_t client_id, const char *name, void *data,
                              uint32_t size);
void c_ref_rpc_send_to_client_reliable(uint32_t client_id, const char *name,
                                       void *data, uint32_t size);
void c_ref_rpc_process_packet(uint32_t sender_id, const void *packet_data,
                              uint16_t packet_size);
void c_ref_rpc_params_init(Packet *params);
void c_ref_rpc_params_from_data(Packet *params, const void *data,
                                uint32_t size);

/* ---- comparison bookkeeping ---- */
static uint32_t g_rng = 1;
static unsigned long g_checks, g_fail;
static uint32_t g_seed, g_step;
static const char *g_op = "";

static uint32_t rnd(void) {
  uint32_t x = g_rng;
  x ^= x << 13;
  x ^= x >> 17;
  x ^= x << 5;
  return g_rng = x;
}

static uint32_t below(uint32_t n) { return n ? rnd() % n : 0; }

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
  if (n && memcmp(c, r, n) != 0) {
    size_t at = 0;
    while (((const uint8_t *)c)[at] == ((const uint8_t *)r)[at])
      at++;
    report(what, at, n);
  }
}

static void same_packet(const Packet *c, const Packet *r, const char *what) {
  same_u64(c->write_pos, r->write_pos, what);
  same_u64(c->read_pos, r->read_pos, what);
  same_u64(c->length, r->length, what);
  same_bytes(c->buffer, r->buffer, sizeof c->buffer, what);
}

/* ---- stubs shared by both sides ---- */
enum { SIDE_C = 0, SIDE_RUST = 1 };

/* What one side did during one call. */
typedef struct {
  uint64_t send_hash, log_hash, call_hash;
  uint32_t sends, logs, calls;
  char first_log[160];
  uint8_t last_send[2048];
  size_t last_send_size;
} Record;

static Record g_rec[2];
static int g_side = SIDE_C;
static int g_send_result;
/* Whether the response callback may read its packet (see the header). */
static bool g_response_has_data;

static uint64_t fnv(uint64_t h, const void *p, size_t n) {
  const uint8_t *b = p;
  for (size_t i = 0; i < n; i++)
    h = (h ^ b[i]) * 1099511628211ull;
  return h;
}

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

static int record_send(int kind, uint32_t client_id, PacketType type,
                       const void *data, size_t size) {
  Record *rec = &g_rec[g_side];
  rec->sends++;
  uint64_t fields[4] = {(uint64_t)kind, client_id, (uint64_t)type, size};
  rec->send_hash = fnv(rec->send_hash, fields, sizeof fields);
  rec->send_hash = fnv(rec->send_hash, data, size);
  rec->last_send_size = 0;
  if (size <= sizeof rec->last_send) {
    memcpy(rec->last_send, data, size);
    rec->last_send_size = size;
  }
  return g_send_result;
}

int network_client_send(PacketType type, const void *data, size_t data_size) {
  return record_send(0, 0, type, data, data_size);
}

int network_server_send_to_client(uint32_t client_id, PacketType type,
                                  const void *data, size_t data_size) {
  return record_send(1, client_id, type, data, data_size);
}

int network_server_broadcast(PacketType type, const void *data,
                             size_t data_size) {
  return record_send(2, 0, type, data, data_size);
}

/* The buffer passed to rpc_dispatch, so handlers can tell it was passed on. */
static uint8_t g_payload[2048];
static const void *g_expected_data;

static void handler_common(uint32_t which, uint32_t sender_id,
                           uint32_t request_id, void *data, uint32_t size) {
  Record *rec = &g_rec[g_side];
  rec->calls++;
  uint32_t fields[5] = {which, sender_id, request_id, size, data == NULL};
  rec->call_hash = fnv(rec->call_hash, fields, sizeof fields);
  if (data) {
    uint32_t passed_on = g_expected_data && data == g_expected_data;
    rec->call_hash = fnv(rec->call_hash, &passed_on, sizeof passed_on);
    rec->call_hash = fnv(rec->call_hash, data, size);
  }
}

static void handler_a(uint32_t s, uint32_t r, void *d, uint32_t n) {
  handler_common(1, s, r, d, n);
}

static void handler_b(uint32_t s, uint32_t r, void *d, uint32_t n) {
  handler_common(2, s, r, d, n);
}

static int g_user_data[4];

static void response_callback(uint32_t request_id, Packet *response,
                              void *user_data) {
  Record *rec = &g_rec[g_side];
  rec->calls++;
  int which = -1;
  for (int i = 0; i < 4; i++)
    if (user_data == &g_user_data[i])
      which = i;
  uint32_t fields[3] = {100, request_id, (uint32_t)which};
  rec->call_hash = fnv(rec->call_hash, fields, sizeof fields);
  if (g_response_has_data) {
    uint16_t pos[3] = {response->write_pos, response->read_pos,
                       response->length};
    rec->call_hash = fnv(rec->call_hash, pos, sizeof pos);
    rec->call_hash = fnv(rec->call_hash, response->buffer, response->length);
  }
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
  same_u64(g_rec[0].calls, g_rec[1].calls, "handler calls");
  same_u64(g_rec[0].call_hash, g_rec[1].call_hash, "handler arguments");
  same_u64(g_rec[0].logs, g_rec[1].logs, "log lines");
  g_checks++;
  if (g_rec[0].log_hash != g_rec[1].log_hash) {
    report("log text", g_rec[0].log_hash, g_rec[1].log_hash);
    if (g_fail <= 20)
      fprintf(stderr, "  first C log: \"%s\"\n  first Rust log: \"%s\"\n",
              g_rec[0].first_log, g_rec[1].first_log);
  }
}

/* ---- state ---- */
#define NPK 4
static Packet g_pc[NPK], g_pr[NPK];
static Packet g_frag_c[MAX_FRAGMENTS], g_frag_r[MAX_FRAGMENTS];
static uint16_t g_frag_count;
static FragmentBuffer g_fb_c, g_fb_r;
static uint8_t g_big[MAX_LARGE_PACKET_SIZE + 2000];
/* The last datagram the C side sent, kept for redelivery. */
static uint8_t g_wire[MAX_PACKET_SIZE + 200];
static size_t g_wire_size;
/* Request ids handed out recently, for acks and responses. */
static uint32_t g_ids[16];

static const char *const k_names[] = {
    "ping",        "pong",          "spawn_entity", "chat",
    "__RESPONSE__", "__ACK__",      "",             "a",
    "fire_weapon", "update_health", "x_63", "y_64", "z_300"};
#define NNAMES (sizeof k_names / sizeof k_names[0])
static char g_long63[64], g_long64[65], g_long300[301];
static char g_numbered[16];

static const char *pick_name(void) {
  uint32_t k = below(NNAMES + 3);
  if (k == NNAMES)
    return NULL;
  if (k == NNAMES + 1 || k == NNAMES + 2) {
    snprintf(g_numbered, sizeof g_numbered, "fn_%u", below(160));
    return g_numbered;
  }
  const char *n = k_names[k];
  if (strcmp(n, "x_63") == 0)
    return g_long63;
  if (strcmp(n, "y_64") == 0)
    return g_long64;
  if (strcmp(n, "z_300") == 0)
    return g_long300;
  return n;
}

static uint32_t pick_size(void) {
  switch (below(8)) {
  case 0:
    return 0;
  case 1:
    return 1 + below(8);
  case 2:
    return 1000 + below(60); /* around the 1024-byte receive limit */
  case 3:
    return 1300 + below(120); /* around the packet size */
  case 4:
    return 65536 + below(100000); /* rejected before the data is read */
  default:
    return below(300);
  }
}

static void fill_random(uint8_t *p, size_t n) {
  uint32_t mode = below(3);
  uint8_t v = (uint8_t)rnd();
  for (size_t i = 0; i < n; i++) {
    if (mode == 0)
      p[i] = (uint8_t)rnd();
    else if (mode == 1) {
      if (below(6) == 0)
        v = (uint8_t)rnd();
      p[i] = v;
    } else
      p[i] = (uint8_t)below(3);
  }
}

static void remember_id(uint32_t id) {
  if (id)
    g_ids[below(16)] = id;
}

static uint32_t pick_id(void) {
  return below(4) ? g_ids[below(16)] : rnd() % 300;
}

/* ---- packet operations ---- */
static void packet_step(void) {
  int k = (int)below(NPK);
  Packet *pc = &g_pc[k], *pr = &g_pr[k];
  bool bc = false, br = false;
  switch (below(30)) {
  case 0: {
    g_op = "init_write";
    uint8_t t = (uint8_t)rnd(), f = (uint8_t)rnd();
    BOTH(c_ref_packet_init_write(pc, t, f), packet_init_write(pr, t, f));
    break;
  }
  case 1: {
    g_op = "init_read";
    uint16_t n = (uint16_t)(below(3) == 0 ? below(20) : below(1500));
    fill_random(g_big, n);
    bool null = below(20) == 0;
    BOTH(bc = c_ref_packet_init_read(pc, null ? NULL : g_big, n),
         br = packet_init_read(pr, null ? NULL : g_big, n));
    break;
  }
  case 2:
  case 3:
  case 4: {
    g_op = "write int";
    uint64_t v = ((uint64_t)rnd() << 32) | rnd();
    switch (below(7)) {
    case 0:
      BOTH(bc = c_ref_packet_write_u8(pc, (uint8_t)v),
           br = packet_write_u8(pr, (uint8_t)v));
      break;
    case 1:
      BOTH(bc = c_ref_packet_write_u16(pc, (uint16_t)v),
           br = packet_write_u16(pr, (uint16_t)v));
      break;
    case 2:
      BOTH(bc = c_ref_packet_write_u32(pc, (uint32_t)v),
           br = packet_write_u32(pr, (uint32_t)v));
      break;
    case 3:
      BOTH(bc = c_ref_packet_write_u64(pc, v), br = packet_write_u64(pr, v));
      break;
    case 4:
      BOTH(bc = c_ref_packet_write_i8(pc, (int8_t)v),
           br = packet_write_i8(pr, (int8_t)v));
      break;
    case 5:
      BOTH(bc = c_ref_packet_write_i16(pc, (int16_t)v),
           br = packet_write_i16(pr, (int16_t)v));
      break;
    default:
      BOTH(bc = c_ref_packet_write_i32(pc, (int32_t)v),
           br = packet_write_i32(pr, (int32_t)v));
      break;
    }
    break;
  }
  case 5: {
    g_op = "write_float";
    uint32_t bits = rnd();
    float f;
    memcpy(&f, &bits, sizeof f);
    BOTH(bc = c_ref_packet_write_float(pc, f), br = packet_write_float(pr, f));
    break;
  }
  case 6: {
    g_op = "write_string";
    const char *s = pick_name();
    BOTH(bc = c_ref_packet_write_string(pc, s),
         br = packet_write_string(pr, s));
    break;
  }
  case 7: {
    g_op = "write_bytes";
    uint16_t n = (uint16_t)(below(4) == 0 ? below(4) : below(1500));
    if (below(30) == 0)
      n = (uint16_t)(1500 + below(64000)); /* stays below 65534 */
    fill_random(g_big, n < 2000 ? n : 2000);
    bool null = below(20) == 0;
    BOTH(bc = c_ref_packet_write_bytes(pc, null ? NULL : g_big, n),
         br = packet_write_bytes(pr, null ? NULL : g_big, n));
    break;
  }
  case 8:
  case 9:
  case 10: {
    g_op = "read int";
    uint64_t vc = 0x5A5A5A5A5A5A5A5Aull, vr = vc;
    bool null = below(30) == 0;
    switch (below(8)) {
    case 0:
      BOTH(bc = c_ref_packet_read_u8(pc, null ? NULL : (uint8_t *)&vc),
           br = packet_read_u8(pr, null ? NULL : (uint8_t *)&vr));
      break;
    case 1:
      BOTH(bc = c_ref_packet_read_u16(pc, null ? NULL : (uint16_t *)&vc),
           br = packet_read_u16(pr, null ? NULL : (uint16_t *)&vr));
      break;
    case 2:
      BOTH(bc = c_ref_packet_read_u32(pc, null ? NULL : (uint32_t *)&vc),
           br = packet_read_u32(pr, null ? NULL : (uint32_t *)&vr));
      break;
    case 3:
      BOTH(bc = c_ref_packet_read_u64(pc, null ? NULL : &vc),
           br = packet_read_u64(pr, null ? NULL : &vr));
      break;
    /* The signed readers dereference the output unchecked once the read
     * succeeds, so they always get one. */
    case 4:
      BOTH(bc = c_ref_packet_read_i8(pc, (int8_t *)&vc),
           br = packet_read_i8(pr, (int8_t *)&vr));
      break;
    case 5:
      BOTH(bc = c_ref_packet_read_i16(pc, (int16_t *)&vc),
           br = packet_read_i16(pr, (int16_t *)&vr));
      break;
    case 6:
      BOTH(bc = c_ref_packet_read_i32(pc, (int32_t *)&vc),
           br = packet_read_i32(pr, (int32_t *)&vr));
      break;
    default:
      BOTH(bc = c_ref_packet_read_float(pc, (float *)&vc),
           br = packet_read_float(pr, (float *)&vr));
      break;
    }
    same_u64(vc, vr, "value read");
    break;
  }
  case 11: {
    g_op = "read_string";
    char sc[300], sr[300];
    memset(sc, 0x5A, sizeof sc);
    memset(sr, 0x5A, sizeof sr);
    uint16_t n = (uint16_t)(below(3) == 0 ? below(4) : below(sizeof sc + 1));
    bool null = below(30) == 0;
    BOTH(bc = c_ref_packet_read_string(pc, null ? NULL : sc, n),
         br = packet_read_string(pr, null ? NULL : sr, n));
    same_bytes(sc, sr, sizeof sc, "string read");
    break;
  }
  case 12: {
    g_op = "read_bytes";
    static uint8_t oc[1500], orr[1500];
    memset(oc, 0x5A, sizeof oc);
    memset(orr, 0x5A, sizeof orr);
    uint16_t n = (uint16_t)(below(3) == 0 ? below(4) : below(sizeof oc + 1));
    bool null = below(30) == 0;
    BOTH(bc = c_ref_packet_read_bytes(pc, null ? NULL : oc, n),
         br = packet_read_bytes(pr, null ? NULL : orr, n));
    same_bytes(oc, orr, sizeof oc, "bytes read");
    break;
  }
  case 13: {
    g_op = "get_header";
    PacketHeader hc, hr;
    bool null = below(20) == 0;
    BOTH(hc = c_ref_packet_get_header(null ? NULL : pc),
         hr = packet_get_header(null ? NULL : pr));
    same_u64(hc.packet_id, hr.packet_id, "header packet_id");
    same_u64(hc.type, hr.type, "header type");
    same_u64(hc.flags, hr.flags, "header flags");
    same_u64(hc.sequence, hr.sequence, "header sequence");
    same_u64(hc.timestamp, hr.timestamp, "header timestamp");
    same_u64(hc.data_size, hr.data_size, "header data_size");
    break;
  }
  case 14: {
    g_op = "read_fragment_header";
    FragmentHeader fc, fr;
    memset(&fc, 0x5A, sizeof fc);
    memset(&fr, 0x5A, sizeof fr);
    bool null = below(30) == 0;
    BOTH(bc = c_ref_packet_read_fragment_header(pc, null ? NULL : &fc),
         br = packet_read_fragment_header(pr, null ? NULL : &fr));
    same_u64(fc.packet_id, fr.packet_id, "fragment packet_id");
    same_u64(fc.fragment_index, fr.fragment_index, "fragment index");
    same_u64(fc.fragment_count, fr.fragment_count, "fragment count");
    same_u64(fc.total_size, fr.total_size, "fragment total_size");
    break;
  }
  case 15:
  case 16: {
    g_op = "finalize";
    uint16_t lc, lr;
    BOTH(lc = c_ref_packet_finalize(pc), lr = packet_finalize(pr));
    same_u64(lc, lr, "finalized length");
    break;
  }
  case 17:
  case 18: {
    g_op = "compress";
    if (pc->length > MAX_PACKET_SIZE)
      break;
    BOTH(bc = c_ref_packet_compress(pc), br = packet_compress(pr));
    break;
  }
  case 19:
  case 20: {
    g_op = "decompress";
    if (pc->length > MAX_PACKET_SIZE || pc->length < sizeof(PacketHeader))
      break;
    BOTH(bc = c_ref_packet_decompress(pc), br = packet_decompress(pr));
    break;
  }
  case 21: {
    g_op = "write runs";
    /* Runs and literals compress; set the flag sometimes to decompress raw
     * bytes as RLE. */
    uint32_t n = below(400);
    for (uint32_t i = 0; i < n && pc->write_pos < MAX_PACKET_SIZE; i++) {
      uint8_t v = (uint8_t)(below(4) ? below(3) : rnd());
      bool c = c_ref_packet_write_u8(pc, v);
      bool r = packet_write_u8(pr, v);
      same_u64(c, r, "write_u8");
    }
    c_ref_packet_finalize(pc);
    packet_finalize(pr);
    if (below(4) == 0) {
      pc->buffer[5] ^= NET_PACKET_FLAG_COMPRESSED;
      pr->buffer[5] ^= NET_PACKET_FLAG_COMPRESSED;
    }
    break;
  }
  case 22: {
    g_op = "poke";
    /* Hostile positions and lengths, all within the 1400-byte buffer. */
    uint16_t v = (uint16_t)(below(3) == 0 ? below(20) : below(MAX_PACKET_SIZE + 1));
    switch (below(4)) {
    case 0:
      pc->write_pos = pr->write_pos = v;
      break;
    case 1:
      pc->read_pos = pr->read_pos = v;
      break;
    case 2:
      pc->length = pr->length = v;
      break;
    default: {
      uint16_t at = (uint16_t)below(MAX_PACKET_SIZE);
      uint8_t b = (uint8_t)rnd();
      pc->buffer[at] = pr->buffer[at] = b;
    }
    }
    break;
  }
  case 23: {
    g_op = "fragment_data";
    uint32_t n = below(4) == 0 ? below(3000) : below(MAX_LARGE_PACKET_SIZE + 1500);
    fill_random(g_big, n);
    uint16_t max = (uint16_t)(below(8) == 0 ? below(4) : MAX_FRAGMENTS);
    uint8_t t = (uint8_t)rnd(), f = (uint8_t)rnd();
    bool null = below(30) == 0;
    uint16_t nc, nr;
    BOTH(nc = c_ref_packet_fragment_data(null ? NULL : g_big, n, t, f,
                                         g_frag_c, max),
         nr = packet_fragment_data(null ? NULL : g_big, n, t, f, g_frag_r,
                                   max));
    same_u64(nc, nr, "fragment count");
    for (int i = 0; i < MAX_FRAGMENTS; i++)
      same_packet(&g_frag_c[i], &g_frag_r[i], "fragment");
    if (nc)
      g_frag_count = nc;
    break;
  }
  case 24:
  case 25:
  case 26: {
    g_op = "reassemble";
    if (!g_frag_count)
      break;
    uint16_t i = (uint16_t)below(g_frag_count);
    Packet fc = g_frag_c[i], fr = g_frag_r[i];
    if (below(6) == 0) {
      uint16_t at = (uint16_t)(sizeof(PacketHeader) + below(12));
      uint8_t b = (uint8_t)rnd();
      fc.buffer[at] = fr.buffer[at] = b;
    }
    if (below(10) == 0)
      fc.length = fr.length = (uint16_t)below(MAX_PACKET_SIZE + 1);
    if (below(10) == 0)
      fc.read_pos = fr.read_pos = (uint16_t)below(40);
    bool null = below(40) == 0;
    BOTH(bc = c_ref_packet_reassemble_fragment(null ? NULL : &g_fb_c, &fc),
         br = packet_reassemble_fragment(null ? NULL : &g_fb_r, &fr));
    same_u64(g_fb_c.packet_id, g_fb_r.packet_id, "buffer packet_id");
    same_u64(g_fb_c.received_mask, g_fb_r.received_mask, "buffer mask");
    same_u64(g_fb_c.fragments_received, g_fb_r.fragments_received,
             "buffer fragments_received");
    same_u64(g_fb_c.total_fragments, g_fb_r.total_fragments,
             "buffer total_fragments");
    same_u64(g_fb_c.total_size, g_fb_r.total_size, "buffer total_size");
    same_u64(g_fb_c.active, g_fb_r.active, "buffer active");
    same_bytes(&g_fb_c.timeout, &g_fb_r.timeout, sizeof(float),
               "buffer timeout");
    same_bytes(g_fb_c.buffer, g_fb_r.buffer, sizeof g_fb_c.buffer,
               "buffer bytes");
    same_packet(&fc, &fr, "fragment after reassembly");
    break;
  }
  case 27: {
    g_op = "params_init";
    bool null = below(20) == 0;
    BOTH(c_ref_rpc_params_init(null ? NULL : pc),
         rpc_params_init(null ? NULL : pr));
    break;
  }
  case 28: {
    g_op = "params_from_data";
    uint32_t n = below(4) == 0 ? below(10) : below(1700);
    fill_random(g_big, n);
    bool null = below(15) == 0;
    BOTH(c_ref_rpc_params_from_data(pc, null ? NULL : g_big, n),
         rpc_params_from_data(pr, null ? NULL : g_big, n));
    break;
  }
  default: {
    g_op = "copy packet";
    int j = (int)below(NPK);
    g_pc[j] = *pc;
    g_pr[j] = *pr;
    break;
  }
  }
  same_u64(bc, br, "return value");
  same_packet(pc, pr, "packet");
}

/* ---- RPC operations ---- */

/* Wraps an RPC body in a 16-byte header, as the network layer does. */
static size_t wrap_body(const uint8_t *body, size_t n) {
  if (n + sizeof(PacketHeader) > sizeof g_wire)
    n = sizeof g_wire - sizeof(PacketHeader);
  memset(g_wire, 0, sizeof(PacketHeader));
  g_wire[4] = PACKET_TYPE_RPC;
  memcpy(g_wire + sizeof(PacketHeader), body, n);
  return n + sizeof(PacketHeader);
}

/* flags, name, request id, claimed size, then `payload_len` bytes. */
static size_t build_body(uint8_t *out, uint8_t flags, const char *name,
                         uint32_t id, uint16_t claimed, size_t payload_len) {
  size_t n = 0, len = strlen(name);
  if (len > 255)
    len = 255;
  out[n++] = flags;
  out[n++] = (uint8_t)len;
  memcpy(out + n, name, len);
  n += len;
  out[n++] = (uint8_t)(id >> 24);
  out[n++] = (uint8_t)(id >> 16);
  out[n++] = (uint8_t)(id >> 8);
  out[n++] = (uint8_t)id;
  out[n++] = (uint8_t)(claimed >> 8);
  out[n++] = (uint8_t)claimed;
  for (size_t i = 0; i < payload_len; i++)
    out[n++] = (uint8_t)rnd();
  return n;
}

/* Whether rpc_process_packet will hand the handler a non-NULL buffer: it
 * parses the same way rpc_system.c does. */
static bool body_has_data(const uint8_t *wire, size_t size) {
  size_t at = sizeof(PacketHeader);
  if (size < at || size > MAX_PACKET_SIZE)
    return false;
  if (at + 2 > size)
    return false;
  at += 1;
  size_t len = wire[at++];
  if (at + len + 4 + 2 > size)
    return false;
  at += len + 4;
  return ((wire[at] << 8) | wire[at + 1]) != 0;
}

static void deliver(uint32_t sender, size_t size, bool null) {
  g_response_has_data = !null && body_has_data(g_wire, size);
  g_expected_data = NULL;
  BOTH(c_ref_rpc_process_packet(sender, null ? NULL : g_wire, (uint16_t)size),
       rpc_process_packet(sender, null ? NULL : g_wire, (uint16_t)size));
}

static Packet g_params;

static void rpc_step(void) {
  g_send_result = below(8) == 0 ? -1 : 0;
  uint32_t client = below(4);
  switch (below(24)) {
  case 0:
  case 1:
  case 2: {
    g_op = "register";
    const char *name = pick_name();
    uint32_t h = below(7);
    RPCHandler handler = h == 0 ? NULL : (h & 1) ? handler_a : handler_b;
    BOTH(c_ref_rpc_register(name, handler), rpc_register(name, handler));
    break;
  }
  case 3:
  case 4: {
    g_op = "dispatch";
    const char *name = pick_name();
    uint32_t n = below(4) == 0 ? 0 : below(sizeof g_payload);
    fill_random(g_payload, n);
    bool null = below(5) == 0;
    uint32_t id = pick_id();
    bool bc, br;
    g_expected_data = null ? NULL : g_payload;
    g_response_has_data = !null;
    BOTH(bc = c_ref_rpc_dispatch(name, client, id, null ? NULL : g_payload, n),
         br = rpc_dispatch(name, client, id, null ? NULL : g_payload, n));
    same_u64(bc, br, "dispatch result");
    break;
  }
  case 5:
  case 6:
  case 7:
  case 8:
  case 9: {
    const char *name = pick_name();
    uint32_t n = pick_size();
    if (n < sizeof g_payload)
      fill_random(g_payload, n);
    void *data = below(15) == 0 ? NULL : g_payload;
    switch (below(6)) {
    case 0:
      g_op = "send";
      BOTH(c_ref_rpc_send(name, data, n), rpc_send(name, data, n));
      break;
    case 1:
      g_op = "broadcast";
      BOTH(c_ref_rpc_broadcast(name, data, n), rpc_broadcast(name, data, n));
      break;
    case 2:
      g_op = "send_to_client";
      BOTH(c_ref_rpc_send_to_client(client, name, data, n),
           rpc_send_to_client(client, name, data, n));
      break;
    case 3:
      g_op = "send_reliable";
      BOTH(c_ref_rpc_send_reliable(name, data, n),
           rpc_send_reliable(name, data, n));
      break;
    case 4:
      g_op = "broadcast_reliable";
      BOTH(c_ref_rpc_broadcast_reliable(name, data, n),
           rpc_broadcast_reliable(name, data, n));
      break;
    default:
      g_op = "send_to_client_reliable";
      BOTH(c_ref_rpc_send_to_client_reliable(client, name, data, n),
           rpc_send_to_client_reliable(client, name, data, n));
      break;
    }
    if (g_rec[0].sends && g_rec[0].last_send_size + sizeof(PacketHeader) <=
                              sizeof g_wire) {
      g_wire_size = wrap_body(g_rec[0].last_send, g_rec[0].last_send_size);
      /* The request id follows the flags and the name. */
      size_t at = sizeof(PacketHeader) + 2 + g_wire[sizeof(PacketHeader) + 1];
      if (at + 4 <= g_wire_size)
        remember_id(((uint32_t)g_wire[at] << 24) | (g_wire[at + 1] << 16) |
                    (g_wire[at + 2] << 8) | g_wire[at + 3]);
    }
    break;
  }
  case 10:
  case 11: {
    g_op = "call";
    const char *name = pick_name();
    if (below(2)) {
      c_ref_rpc_params_init(&g_params);
      uint32_t n = below(4) ? below(40) : below(MAX_PACKET_SIZE + 1);
      for (uint32_t i = 0; i < n; i++)
        c_ref_packet_write_u8(&g_params, (uint8_t)rnd());
    }
    Packet *params = below(10) == 0 ? NULL : &g_params;
    RpcCallback cb = below(5) == 0 ? NULL : response_callback;
    void *ud = &g_user_data[below(4)];
    uint32_t ic, ir;
    BOTH(ic = c_ref_rpc_call(name, params, cb, ud),
         ir = rpc_call(name, params, cb, ud));
    same_u64(ic, ir, "request id");
    remember_id(ic);
    break;
  }
  case 12: {
    g_op = "reply";
    Packet *results = below(10) == 0 ? NULL : &g_params;
    uint32_t id = pick_id();
    BOTH(c_ref_rpc_reply(client, id, results), rpc_reply(client, id, results));
    break;
  }
  case 13:
  case 14:
  case 15: {
    g_op = "update";
    static const float k_dt[] = {0.0f, 0.1f, 0.25f, 0.5f, 0.6f, 3.0f};
    float dt = below(3) == 0 ? (float)below(1000) / 997.0f : k_dt[below(6)];
    BOTH(c_ref_rpc_update(dt), rpc_update(dt));
    break;
  }
  case 16:
  case 17: {
    g_op = "process sent";
    if (!g_wire_size)
      break;
    size_t size = g_wire_size;
    if (below(4) == 0)
      size = below((uint32_t)size + 1);
    if (below(4) == 0) {
      size_t at = sizeof(PacketHeader) + below(12);
      if (at < g_wire_size)
        g_wire[at] ^= (uint8_t)(1u << below(8));
    }
    if (below(6) == 0)
      g_wire[sizeof(PacketHeader)] ^= RPC_FLAG_RELIABLE;
    deliver(client, size, below(40) == 0);
    break;
  }
  case 18:
  case 19:
  case 20: {
    g_op = "process built";
    static uint8_t body[MAX_PACKET_SIZE + 100];
    const char *name;
    uint32_t pick = below(5);
    name = pick == 0   ? "__ACK__"
           : pick == 1 ? "__RESPONSE__"
                       : pick_name();
    if (!name)
      name = "ping";
    uint16_t claimed;
    size_t payload;
    switch (below(5)) {
    case 0:
      claimed = 0;
      payload = below(3);
      break;
    case 1:
      claimed = (uint16_t)(1020 + below(10)); /* around the 1024 limit */
      payload = claimed - below(3);
      break;
    case 2:
      claimed = (uint16_t)rnd();
      payload = below(200);
      break;
    default:
      claimed = (uint16_t)below(200);
      payload = claimed + (below(4) == 0 ? below(4) : 0);
      break;
    }
    size_t n = build_body(body, (uint8_t)(below(3) == 0 ? rnd() : below(2)),
                          name, pick_id(), claimed,
                          payload < 1100 ? payload : 1100);
    g_wire_size = wrap_body(body, n);
    deliver(client, below(10) == 0 ? below((uint32_t)g_wire_size + 1)
                                   : g_wire_size,
            false);
    break;
  }
  case 21: {
    g_op = "process tiny";
    fill_random(g_wire, sizeof g_wire);
    size_t size = below(3) == 0 ? below(sizeof(PacketHeader) + 1)
                                : below(sizeof g_wire + 1);
    deliver(client, size, false);
    g_wire_size = 0;
    break;
  }
  case 22: {
    g_op = "shutdown/init";
    if (below(2))
      BOTH(c_ref_rpc_shutdown(), rpc_shutdown());
    if (below(4))
      BOTH(c_ref_rpc_init(), rpc_init());
    break;
  }
  default: {
    g_op = "register many";
    for (int i = 0; i < 20; i++) {
      snprintf(g_numbered, sizeof g_numbered, "fn_%u", below(160));
      BOTH(c_ref_rpc_register(g_numbered, handler_a),
           rpc_register(g_numbered, handler_a));
    }
    break;
  }
  }
}

int main(void) {
  memset(g_long63, 'm', 63);
  memset(g_long64, 'l', 64);
  memset(g_long300, 'k', 300);
  const uint32_t seeds = 150, steps = 3000;
  for (g_seed = 1; g_seed <= seeds; g_seed++) {
    g_rng = g_seed * 2654435761u + 7;
    memset(g_pc, 0, sizeof g_pc);
    memset(g_pr, 0, sizeof g_pr);
    memset(g_frag_c, 0x5A, sizeof g_frag_c);
    memset(g_frag_r, 0x5A, sizeof g_frag_r);
    memset(&g_fb_c, 0, sizeof g_fb_c);
    memset(&g_fb_r, 0, sizeof g_fb_r);
    memset(g_ids, 0, sizeof g_ids);
    g_frag_count = 0;
    g_wire_size = 0;
    g_send_result = 0;
    g_op = "init";
    BOTH(c_ref_rpc_init(), rpc_init());
    for (g_step = 0; g_step < steps; g_step++) {
      if (below(2))
        packet_step();
      else
        rpc_step();
    }
    g_op = "shutdown";
    BOTH(c_ref_rpc_shutdown(), rpc_shutdown());
  }

  printf("packet and RPC parity: %u seeds x %u steps, %lu comparisons, "
         "%lu mismatches\n",
         seeds, steps, g_checks, g_fail);
  if (g_fail && !PARITY_REPORT_ONLY)
    return 1;
  return 0;
}
