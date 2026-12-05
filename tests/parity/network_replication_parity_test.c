/*
 * network_replication_parity_test.c
 *
 * Runs the original C snapshot replication
 * (src/engine/network/network_replication.c) and the Rust port
 * (libengine_rs, rust/engine_net_snapshots) side by side through the same
 * random operation sequences:
 * - server and client roles at every rate, ticks with odd delta times;
 * - entities added, removed (including the slot moves), updated with every
 *   data size, owned, and moved (including NaN and infinite positions);
 * - relevancy distances, including NaN, negative and infinite;
 * - connected client lists with duplicates and up to 64 clients;
 * - acknowledgements of real and random sequences;
 * - snapshots and destroys fed back in, real, mutated, cut short or junk;
 * - every query and the statistics with NULL outputs.
 *
 * The driver plays the network manager: it defines network_server_* and
 * network_client_send, which record every packet, and time(), which stamps
 * the snapshots. After every call it compares the return value, every packet
 * each side sent (kind, client, type and bytes), and every log line.
 */

#include "include/core/logger.h"
#include "include/network/network_manager.h"
#include "include/network/network_replication.h"
#include "include/network/packet.h"

#include <math.h>
#include <stdarg.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

#ifndef PARITY_REPORT_ONLY
#define PARITY_REPORT_ONLY 0
#endif

/* ---- the original C implementation, renamed by the build ---- */
bool c_ref_network_replication_init(bool is_server, uint32_t replication_rate,
                                    bool enable_compression);
void c_ref_network_replication_shutdown(void);
void c_ref_network_replication_server_update(void);
void c_ref_network_replication_client_update(void);
void c_ref_network_replication_update(float delta_time);
void c_ref_network_replication_set_relevancy_distance(float distance);
void c_ref_network_replication_set_entity_position(uint32_t entity_id, float x,
                                                   float y, float z);
void c_ref_network_replication_set_owner(uint32_t entity_id,
                                         uint32_t client_id);
uint32_t c_ref_network_replication_get_owner(uint32_t entity_id);
void c_ref_network_replication_process_ack(uint32_t client_id,
                                           uint16_t sequence);
bool c_ref_network_replication_process_snapshot(const uint8_t *packet_data,
                                                uint32_t packet_size);
bool c_ref_network_replication_process_destroy(const uint8_t *packet_data,
                                               uint32_t packet_size);
uint32_t c_ref_network_replication_add_entity(uint32_t entity_id,
                                              bool always_replicate);
void c_ref_network_replication_remove_entity(uint32_t entity_id);
void c_ref_network_replication_update_entity(uint32_t entity_id,
                                             uint32_t field_mask,
                                             const void *field_data,
                                             uint16_t data_size);
void c_ref_network_replication_set_replication_rate(uint32_t rate);
void c_ref_network_replication_set_compression_enabled(bool enabled);
uint32_t c_ref_network_replication_get_entity_count(void);
bool c_ref_network_replication_is_server(void);
uint32_t c_ref_network_replication_get_last_sequence_number(void);
void c_ref_network_replication_clear_all_entities(void);
void c_ref_network_replication_get_statistics(uint32_t *out_server_entities,
                                              uint32_t *out_client_states,
                                              uint32_t *out_last_sequence,
                                              bool *out_compression_enabled);

/* Exported by both, not declared in the header. */
void network_replication_server_update(void);
void network_replication_client_update(void);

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
  if (g_fail <= 30)
    fprintf(stderr, "MISMATCH seed %u step %u (%s) %s: C %llu, Rust %llu\n",
            g_seed, g_step, g_op, what, c, r);
}

static void same_u64(unsigned long long c, unsigned long long r,
                     const char *what) {
  g_checks++;
  if (c != r)
    report(what, c, r);
}

/* ---- what each side did: packets and log lines ---- */
enum { SIDE_C = 0, SIDE_RUST = 1 };
static int g_side = SIDE_C;

#define MAX_SENT 80
typedef struct {
  int kind; /* 1 = to a client, 2 = broadcast, 3 = client to server */
  uint32_t client_id;
  int type;
  size_t size;
  uint8_t data[MAX_PACKET_SIZE];
} Sent;

typedef struct {
  uint64_t log_hash;
  uint32_t logs;
  char first_log[200];
  Sent sent[MAX_SENT];
  int sent_count;
} Record;
static Record g_rec[2];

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
  if (rec->logs++ == 0) {
    size_t n = strlen(text);
    if (n >= sizeof rec->first_log)
      n = sizeof rec->first_log - 1;
    memcpy(rec->first_log, text, n);
    rec->first_log[n] = '\0';
  }
}

static void record(int kind, uint32_t client_id, PacketType type,
                   const void *data, size_t size) {
  Record *rec = &g_rec[g_side];
  if (rec->sent_count >= MAX_SENT) {
    rec->sent_count++; /* counted, not kept */
    return;
  }
  Sent *s = &rec->sent[rec->sent_count++];
  s->kind = kind;
  s->client_id = client_id;
  s->type = (int)type;
  s->size = size;
  if (size > sizeof s->data)
    size = sizeof s->data;
  if (data && size)
    memcpy(s->data, data, size);
}

/* The connected clients both sides see. */
static uint32_t g_clients[64];
static int g_client_count;

int network_server_get_clients(uint32_t *out_client_ids, size_t max_count) {
  size_t n = (size_t)g_client_count;
  if (!out_client_ids || max_count == 0)
    return 0;
  if (n > max_count)
    n = max_count;
  memcpy(out_client_ids, g_clients, n * sizeof *out_client_ids);
  return g_client_count;
}

int network_server_send_to_client(uint32_t client_id, PacketType type,
                                  const void *data, size_t data_size) {
  record(1, client_id, type, data, data_size);
  return 0;
}

int network_server_broadcast(PacketType type, const void *data,
                             size_t data_size) {
  record(2, 0, type, data, data_size);
  return 0;
}

int network_client_send(PacketType type, const void *data, size_t data_size) {
  record(3, 0, type, data, data_size);
  return 0;
}

static time_t g_time = 1700000000;

/* The snapshot timestamp on both sides. */
time_t time(time_t *t) {
  if (t)
    *t = g_time;
  return g_time;
}

/* The last snapshot body the C side sent, to feed back in. */
static uint8_t g_last_snapshot[MAX_PACKET_SIZE];
static size_t g_last_snapshot_size;
static uint16_t g_last_sequence;

static void compare_records(void) {
  Record *c = &g_rec[0], *r = &g_rec[1];
  same_u64(c->logs, r->logs, "log lines");
  g_checks++;
  if (c->log_hash != r->log_hash) {
    report("log text", c->log_hash, r->log_hash);
    if (g_fail <= 30)
      fprintf(stderr, "  first C log: \"%s\"\n  first Rust log: \"%s\"\n",
              c->first_log, r->first_log);
  }
  same_u64((unsigned)c->sent_count, (unsigned)r->sent_count, "packets sent");
  int n = c->sent_count < r->sent_count ? c->sent_count : r->sent_count;
  if (n > MAX_SENT)
    n = MAX_SENT;
  for (int i = 0; i < n; i++) {
    Sent *a = &c->sent[i], *b = &r->sent[i];
    same_u64((unsigned)a->kind, (unsigned)b->kind, "packet kind");
    same_u64(a->client_id, b->client_id, "packet client");
    same_u64((unsigned)a->type, (unsigned)b->type, "packet type");
    same_u64(a->size, b->size, "packet size");
    size_t m = a->size < b->size ? a->size : b->size;
    if (m > MAX_PACKET_SIZE)
      m = MAX_PACKET_SIZE;
    g_checks++;
    if (memcmp(a->data, b->data, m) != 0) {
      size_t k = 0;
      while (a->data[k] == b->data[k])
        k++;
      report("packet bytes", a->data[k], b->data[k]);
      if (g_fail <= 30)
        fprintf(stderr, "  first difference at byte %zu of %zu\n", k, m);
    }
  }
  /* Keep the C side's latest snapshot for later feedback. */
  for (int i = 0; i < c->sent_count && i < MAX_SENT; i++) {
    Sent *a = &c->sent[i];
    if (a->kind == 1 && a->type == PACKET_TYPE_SNAPSHOT && a->size >= 7 &&
        a->size <= MAX_PACKET_SIZE) {
      memcpy(g_last_snapshot, a->data, a->size);
      g_last_snapshot_size = a->size;
      g_last_sequence = (uint16_t)((a->data[1] << 8) | a->data[2]);
    }
  }
}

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

/* ---- inputs ---- */
static uint32_t pick_entity(void) {
  return below(8) ? below(24) : rnd();
}

static uint32_t pick_client(void) {
  switch (below(6)) {
  case 0:
    return 0;
  case 1:
    return rnd();
  default:
    return 1 + below(8);
  }
}

static float pick_coord(float old) {
  switch (below(12)) {
  case 0:
    return NAN;
  case 1:
    return below(2) ? INFINITY : -INFINITY;
  case 2:
    return old; /* unchanged */
  case 3:
    return -0.0f;
  default:
    return ((float)below(4001) - 2000.0f) * (below(3) ? 1.0f : 0.25f);
  }
}

static float pick_distance(void) {
  switch (below(10)) {
  case 0:
    return NAN;
  case 1:
    return INFINITY;
  case 2:
    return -50.0f;
  case 3:
    return 0.0f;
  default:
    return (float)below(3000);
  }
}

static float pick_dt(void) {
  switch (below(10)) {
  case 0:
    return -0.1f;
  case 1:
    return 0.0f;
  case 2:
    return 10.0f;
  default:
    return (float)below(200) / 1000.0f;
  }
}

static void pick_clients(void) {
  switch (below(8)) {
  case 0:
    g_client_count = 0;
    break;
  case 1:
    g_client_count = 64; /* the most the API can report */
    for (int i = 0; i < 64; i++)
      g_clients[i] = 1 + (uint32_t)i;
    break;
  default:
    g_client_count = (int)below(7);
    for (int i = 0; i < g_client_count; i++)
      g_clients[i] = pick_client();
    break;
  }
}

/* A received buffer: a PacketHeader with `type`, then `body`. */
static uint32_t wrap(uint8_t type, const uint8_t *body, size_t body_size,
                     uint8_t *out) {
  PacketHeader header;
  memset(&header, 0, sizeof header);
  header.type = type;
  header.data_size = (uint16_t)body_size;
  memcpy(out, &header, sizeof header);
  if (body_size)
    memcpy(out + sizeof header, body, body_size);
  return (uint32_t)(sizeof header + body_size);
}

static float g_pos[24][3]; /* last positions set, for "unchanged" moves */

/* ---- operations ---- */
static void step(void) {
  unsigned long long rc = 0, rr = 0;
  switch (below(28)) {
  case 0: {
    g_op = "init";
    if (below(3))
      break;
    bool server = below(4) != 0;
    uint32_t rate = below(5) == 0 ? 0 : 1 + below(60);
    bool compression = below(2);
    BOTH(rc = c_ref_network_replication_init(server, rate, compression),
         rr = network_replication_init(server, rate, compression));
    break;
  }
  case 1:
    g_op = "shutdown";
    if (below(6) == 0)
      BOTH(c_ref_network_replication_shutdown(),
           network_replication_shutdown());
    break;
  case 2:
  case 3: {
    g_op = "add_entity";
    uint32_t id = pick_entity();
    bool always = below(4) == 0;
    BOTH(rc = c_ref_network_replication_add_entity(id, always),
         rr = network_replication_add_entity(id, always));
    break;
  }
  case 4: {
    g_op = "remove_entity";
    uint32_t id = pick_entity();
    BOTH(c_ref_network_replication_remove_entity(id),
         network_replication_remove_entity(id));
    break;
  }
  case 5:
  case 6: {
    g_op = "update_entity";
    static uint8_t data[80];
    uint32_t id = pick_entity();
    uint32_t mask = below(3) ? 1u << below(32) : rnd();
    uint16_t size = below(6) == 0 ? (uint16_t)(60 + below(20))
                                  : (uint16_t)below(65);
    for (size_t i = 0; i < sizeof data; i++)
      data[i] = (uint8_t)rnd();
    const void *p = below(10) == 0 ? NULL : data;
    BOTH(c_ref_network_replication_update_entity(id, mask, p, size),
         network_replication_update_entity(id, mask, p, size));
    break;
  }
  case 7: {
    g_op = "set_owner";
    uint32_t id = pick_entity(), client = pick_client();
    BOTH(c_ref_network_replication_set_owner(id, client),
         network_replication_set_owner(id, client));
    break;
  }
  case 8:
  case 9: {
    g_op = "set_entity_position";
    uint32_t id = pick_entity();
    float *old = g_pos[id % 24];
    float x = pick_coord(old[0]), y = pick_coord(old[1]),
          z = pick_coord(old[2]);
    old[0] = x;
    old[1] = y;
    old[2] = z;
    BOTH(c_ref_network_replication_set_entity_position(id, x, y, z),
         network_replication_set_entity_position(id, x, y, z));
    break;
  }
  case 10: {
    g_op = "set_relevancy_distance";
    float d = pick_distance();
    BOTH(c_ref_network_replication_set_relevancy_distance(d),
         network_replication_set_relevancy_distance(d));
    break;
  }
  case 11:
  case 12:
  case 13: {
    g_op = "update";
    float dt = pick_dt();
    if (below(3) == 0)
      pick_clients();
    if (below(4) == 0)
      g_time += (time_t)below(3);
    BOTH(c_ref_network_replication_update(dt), network_replication_update(dt));
    break;
  }
  case 14:
    g_op = "server_update";
    if (below(4) == 0)
      pick_clients();
    BOTH(c_ref_network_replication_server_update(),
         network_replication_server_update());
    break;
  case 15: {
    g_op = "process_ack";
    uint32_t client = below(4) ? (g_client_count ? g_clients[below(
                                                       (uint32_t)g_client_count)]
                                                 : pick_client())
                               : pick_client();
    uint16_t seq = below(4) ? g_last_sequence : (uint16_t)rnd();
    BOTH(c_ref_network_replication_process_ack(client, seq),
         network_replication_process_ack(client, seq));
    break;
  }
  case 16:
  case 17: {
    g_op = "process_snapshot";
    static uint8_t body[MAX_PACKET_SIZE + 64], packet[MAX_PACKET_SIZE + 128];
    size_t size;
    if (g_last_snapshot_size && below(3)) {
      memcpy(body, g_last_snapshot, g_last_snapshot_size);
      size = g_last_snapshot_size;
      switch (below(6)) {
      case 0: /* flip a byte */
        body[below((uint32_t)size)] ^= (uint8_t)(1 + below(255));
        break;
      case 1: /* cut it */
        size = below((uint32_t)size + 1);
        break;
      case 2: /* another sequence */
        body[1] = (uint8_t)rnd();
        body[2] = (uint8_t)rnd();
        break;
      default:
        break;
      }
    } else {
      size = below(4) == 0 ? below(8) : 7 + below(200);
      for (size_t i = 0; i < size; i++)
        body[i] = (uint8_t)rnd();
      if (size >= 37 && below(2)) { /* a well-formed small record */
        body[7 + 28] = 0;
        body[7 + 29] = (uint8_t)below(8);
        size = 7 + 30 + body[7 + 29];
      }
    }
    uint8_t type = below(10) == 0 ? (uint8_t)rnd() : PACKET_TYPE_SNAPSHOT;
    uint32_t n = wrap(type, body, size, packet);
    if (below(20) == 0)
      n = below(n + 1); /* shorter than the header and prefix */
    const uint8_t *p = below(30) == 0 ? NULL : packet;
    BOTH(rc = c_ref_network_replication_process_snapshot(p, n),
         rr = network_replication_process_snapshot(p, n));
    break;
  }
  case 18: {
    g_op = "process_destroy";
    uint8_t id_bytes[4], packet[64];
    uint32_t id = pick_entity();
    id_bytes[0] = (uint8_t)(id >> 24);
    id_bytes[1] = (uint8_t)(id >> 16);
    id_bytes[2] = (uint8_t)(id >> 8);
    id_bytes[3] = (uint8_t)id;
    uint32_t n = wrap(PACKET_TYPE_ENTITY_DESTROY, id_bytes, 4, packet);
    if (below(8) == 0)
      n = below(n + 1);
    const uint8_t *p = below(30) == 0 ? NULL : packet;
    BOTH(rc = c_ref_network_replication_process_destroy(p, n),
         rr = network_replication_process_destroy(p, n));
    break;
  }
  case 19: {
    g_op = "get_owner";
    uint32_t id = pick_entity();
    BOTH(rc = c_ref_network_replication_get_owner(id),
         rr = network_replication_get_owner(id));
    break;
  }
  case 20:
    g_op = "queries";
    BOTH(rc = c_ref_network_replication_get_entity_count(),
         rr = network_replication_get_entity_count());
    same_u64(rc, rr, "entity count");
    BOTH(rc = c_ref_network_replication_is_server(),
         rr = network_replication_is_server());
    same_u64(rc, rr, "is server");
    BOTH(rc = c_ref_network_replication_get_last_sequence_number(),
         rr = network_replication_get_last_sequence_number());
    break;
  case 21:
    g_op = "clear_all_entities";
    if (below(4) == 0)
      BOTH(c_ref_network_replication_clear_all_entities(),
           network_replication_clear_all_entities());
    break;
  case 22: {
    g_op = "set_replication_rate";
    uint32_t rate = below(4) == 0 ? 0 : below(4) == 0 ? rnd() : below(80);
    BOTH(c_ref_network_replication_set_replication_rate(rate),
         network_replication_set_replication_rate(rate));
    break;
  }
  case 23: {
    g_op = "set_compression_enabled";
    bool on = below(2);
    BOTH(c_ref_network_replication_set_compression_enabled(on),
         network_replication_set_compression_enabled(on));
    break;
  }
  case 24:
    g_op = "client_update";
    BOTH(c_ref_network_replication_client_update(),
         network_replication_client_update());
    break;
  case 25: {
    g_op = "statistics";
    uint32_t c[3] = {7, 7, 7}, r[3] = {7, 7, 7};
    bool cb = true, rb = true;
    int mask = (int)below(16);
    BOTH(c_ref_network_replication_get_statistics(
             mask & 1 ? &c[0] : NULL, mask & 2 ? &c[1] : NULL,
             mask & 4 ? &c[2] : NULL, mask & 8 ? &cb : NULL),
         network_replication_get_statistics(
             mask & 1 ? &r[0] : NULL, mask & 2 ? &r[1] : NULL,
             mask & 4 ? &r[2] : NULL, mask & 8 ? &rb : NULL));
    same_u64(c[0], r[0], "stats server entities");
    same_u64(c[1], r[1], "stats client states");
    same_u64(c[2], r[2], "stats last sequence");
    same_u64(cb, rb, "stats compression");
    break;
  }
  default:
    g_op = "clients";
    pick_clients();
    break;
  }
  same_u64(rc, rr, "return value");
}

int main(void) {
  const uint32_t seeds = 120, steps = 3000;
  for (g_seed = 1; g_seed <= seeds; g_seed++) {
    g_rng = g_seed * 2246822519u + 77;
    g_time = 1700000000 + (time_t)below(100000);
    g_client_count = 0;
    g_last_snapshot_size = 0;
    g_last_sequence = 0;
    memset(g_pos, 0, sizeof g_pos);
    g_op = "init";
    bool server = below(5) != 0;
    BOTH(c_ref_network_replication_init(server, 20, true),
         network_replication_init(server, 20, true));
    for (g_step = 0; g_step < steps; g_step++)
      step();
    g_op = "shutdown";
    BOTH(c_ref_network_replication_shutdown(), network_replication_shutdown());
  }
  printf("network replication parity: %u seeds x %u steps, %lu comparisons, "
         "%lu mismatches\n",
         seeds, steps, g_checks, g_fail);
  if (g_fail && !PARITY_REPORT_ONLY)
    return 1;
  return 0;
}
