/*
 * net_replication_parity_test.c
 *
 * Runs the original C property replication (src/engine/network/replication/
 * net_replication.c, built with -ffp-contract=off) and the Rust port
 * (libengine_rs, rust/engine_net_replication) side by side. Each side has
 * its own NetReplicationSystem; both point at the same game objects (the
 * system only reads them), and the driver changes those objects between
 * ticks: numbers, vectors, strings with and without a terminator.
 *
 * Operations: register objects (NULL objects too, and one run to the 10000
 * limit), add properties of every type and unknown types, string properties
 * of every capacity, RPCs, relevancy and priority with ids out of range,
 * and server ticks with random delta times, refused packet buffers, NULL
 * callbacks, small byte budgets, delta compression off, other authorities
 * and local client ids. Many big strings overflow the 8192-byte packet.
 *
 * After every call it compares every field of both systems (objects,
 * properties, baselines byte for byte, masks, relevancy, priorities), the
 * buffer requests and sent packets (client, size, bytes) and every log line.
 */

#include "include/network/replication/net_replication.h"
#include "include/core/logger.h"

#include <math.h>
#include <stdarg.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifndef PARITY_REPORT_ONLY
#define PARITY_REPORT_ONLY 0
#endif

/* ---- the original C implementation, renamed by the build ---- */
NetReplicationSystem *c_ref_net_replication_create(NetAuthority authority,
                                                   u32 client_id);
void c_ref_net_replication_destroy(NetReplicationSystem *net);
u32 c_ref_net_register_object(NetReplicationSystem *net, void *object,
                              u32 owner_client_id);
void c_ref_net_add_property(NetReplicationSystem *net, u32 net_id,
                            const char *name, NetPropertyType type, u32 offset,
                            ReplicationFlags flags);
void c_ref_net_add_string_property(NetReplicationSystem *net, u32 net_id,
                                   const char *name, u32 offset, u32 capacity,
                                   ReplicationFlags flags);
void c_ref_net_register_rpc(NetReplicationSystem *net, u32 net_id,
                            const char *rpc_name,
                            void (*handler)(void *object, void *data));
void c_ref_net_update_relevancy(NetReplicationSystem *net, u32 net_id,
                                u32 client_id, bool relevant);
void c_ref_net_set_priority(NetReplicationSystem *net, u32 net_id,
                            u32 client_id, f32 priority);
void c_ref_net_replicate_objects(NetReplicationSystem *net, f32 delta_time,
                                 void *(*get_packet_buffer)(u32 size),
                                 void (*send_packet)(u32 client_id, void *data,
                                                     u32 size));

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

static float rnd_float(float lo, float hi) {
  return lo + (hi - lo) * (float)(rnd() & 0xFFFFFF) / 16777216.0f;
}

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

static void same_bytes(const void *c, const void *r, size_t n,
                       const char *what) {
  g_checks++;
  if (memcmp(c, r, n) != 0) {
    size_t i = 0;
    while (((const uint8_t *)c)[i] == ((const uint8_t *)r)[i])
      i++;
    report(what, ((const uint8_t *)c)[i], ((const uint8_t *)r)[i]);
  }
}

/* ---- the shared logger and the packet callbacks ---- */
enum { SIDE_C = 0, SIDE_RUST = 1 };
static int g_side = SIDE_C;

typedef struct {
  uint64_t log_hash, packet_hash;
  uint32_t logs, buffer_requests, packets;
  char first_log[200];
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

#define CLIENTS 64
#define CAP 8192
static uint8_t g_buffers[2][CLIENTS][CAP];
static uint64_t g_refuse; /* bit k: refuse the k-th buffer request */

static void *get_buffer(u32 size) {
  Record *rec = &g_rec[g_side];
  uint32_t k = rec->buffer_requests++;
  rec->packet_hash = fnv(rec->packet_hash, &size, sizeof size);
  if (k >= CLIENTS || (g_refuse >> k) & 1)
    return NULL;
  memset(g_buffers[g_side][k], 0xEE, CAP);
  return g_buffers[g_side][k];
}

static void send_packet(u32 client, void *data, u32 size) {
  Record *rec = &g_rec[g_side];
  rec->packets++;
  rec->packet_hash = fnv(rec->packet_hash, &client, sizeof client);
  rec->packet_hash = fnv(rec->packet_hash, &size, sizeof size);
  rec->packet_hash = fnv(rec->packet_hash, data, size);
}

static void rpc_handler(void *object, void *data) {
  (void)object;
  (void)data;
}

static void compare_records(void) {
  same_u64(g_rec[0].buffer_requests, g_rec[1].buffer_requests,
           "buffer requests");
  same_u64(g_rec[0].packets, g_rec[1].packets, "packets sent");
  same_u64(g_rec[0].packet_hash, g_rec[1].packet_hash, "packet bytes");
  same_u64(g_rec[0].logs, g_rec[1].logs, "log lines");
  g_checks++;
  if (g_rec[0].log_hash != g_rec[1].log_hash) {
    report("log text", g_rec[0].log_hash, g_rec[1].log_hash);
    if (g_fail <= 30)
      fprintf(stderr, "  first C log: \"%s\"\n  first Rust log: \"%s\"\n",
              g_rec[0].first_log, g_rec[1].first_log);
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

/* ---- the shared game objects ---- */
#define OBJECTS 24
#define OBJECT_BYTES 1024
static uint8_t g_objects[OBJECTS][OBJECT_BYTES];
static NetReplicationSystem *g_c, *g_r;

static u32 property_size(const NetProperty *p) {
  switch (p->type) {
  case NET_PROP_BOOL:
    return 1;
  case NET_PROP_INT:
  case NET_PROP_FLOAT:
    return 4;
  case NET_PROP_VEC3:
  case NET_PROP_QUAT:
    return 16;
  case NET_PROP_STRING:
    return p->capacity;
  default:
    return 0;
  }
}

static void compare_systems(bool objects) {
  same_u64(g_c->object_count, g_r->object_count, "object_count");
  same_u64(g_c->authority, g_r->authority, "authority");
  same_u64(g_c->local_client_id, g_r->local_client_id, "local client");
  same_u64(g_c->bytes_per_second_limit, g_r->bytes_per_second_limit, "limit");
  same_u64(g_c->bytes_sent_this_second, g_r->bytes_sent_this_second,
           "bytes sent");
  same_bytes(&g_c->second_accumulator, &g_r->second_accumulator, 4,
             "second accumulator");
  same_u64(g_c->enable_delta_compression, g_r->enable_delta_compression,
           "delta compression");
  if (!objects)
    return;
  u32 n = g_c->object_count < 64 ? g_c->object_count : 64;
  for (u32 i = 0; i < n; i++) {
    const ReplicatedObject *a = &g_c->objects[i], *b = &g_r->objects[i];
    same_u64(a->net_id, b->net_id, "net_id");
    same_u64(a->owner_client_id, b->owner_client_id, "owner");
    same_u64((uintptr_t)a->object_ptr, (uintptr_t)b->object_ptr, "object");
    same_u64(a->property_count, b->property_count, "property_count");
    same_bytes(a->is_relevant, b->is_relevant, sizeof a->is_relevant,
               "relevancy");
    same_bytes(a->priority, b->priority, sizeof a->priority, "priority");
    same_u64(a->send_mask, b->send_mask, "send_mask");
    same_u64(a->missed_mask, b->missed_mask, "missed_mask");
    same_u64(a->rpc_count, b->rpc_count, "rpc_count");
    for (u32 k = 0; k < 16; k++)
      same_u64((uintptr_t)a->rpc_handlers[k], (uintptr_t)b->rpc_handlers[k],
               "rpc handler");
    for (u32 j = 0; j < a->property_count && j < 64; j++) {
      const NetProperty *p = &a->properties[j], *q = &b->properties[j];
      same_bytes(p->name, q->name, sizeof p->name, "property name");
      same_u64(p->type, q->type, "property type");
      same_u64(p->offset, q->offset, "property offset");
      same_u64(p->capacity, q->capacity, "property capacity");
      same_u64(p->flags, q->flags, "property flags");
      same_u64(p->condition == NULL, q->condition == NULL, "condition");
      same_u64(p->dirty, q->dirty, "dirty");
      same_u64(p->last_value == NULL, q->last_value == NULL, "baseline");
      if (p->last_value && q->last_value)
        same_bytes(p->last_value, q->last_value, property_size(p),
                   "baseline bytes");
    }
  }
}

/* ---- operations ---- */
static char g_long[200];

static const char *pick_name(void) {
  static const char *const names[] = {"health", "pos", "", "name"};
  switch (below(12)) {
  case 0:
    return NULL;
  case 1:
    return g_long;
  default:
    return names[below(4)];
  }
}

static u32 pick_id(void) {
  u32 n = g_c->object_count;
  return below(8) == 0 ? n + below(3) : below(n ? n : 1);
}

static u32 pick_client(void) { return below(10) == 0 ? 64 + below(10) : below(CLIENTS); }

static void mutate_objects(void) {
  int k = (int)below(OBJECTS);
  uint8_t *o = g_objects[k];
  switch (below(4)) {
  case 0: /* a few random bytes */
    for (int i = 0, n = 1 + (int)below(6); i < n; i++)
      o[below(OBJECT_BYTES)] = (uint8_t)rnd();
    break;
  case 1: { /* a float */
    float f = rnd_float(-100.0f, 100.0f);
    memcpy(o + 4 * below(OBJECT_BYTES / 4), &f, 4);
    break;
  }
  case 2: { /* a terminated string */
    u32 at = below(OBJECT_BYTES - 300), len = below(280);
    for (u32 i = 0; i < len; i++)
      o[at + i] = (uint8_t)('a' + below(26));
    o[at + len] = 0;
    break;
  }
  default: /* clear a run */
    memset(o + below(OBJECT_BYTES - 64), 0, 64);
    break;
  }
}

static void step(void) {
  switch (below(24)) {
  case 0:
  case 1: {
    g_op = "register_object";
    void *object = below(10) == 0 ? NULL : g_objects[below(OBJECTS)];
    u32 owner = below(70);
    u64 rc = 0, rr = 0;
    BOTH(rc = c_ref_net_register_object(g_c, object, owner),
         rr = net_register_object(g_r, object, owner));
    same_u64(rc, rr, "register_object");
    break;
  }
  case 2:
  case 3:
  case 4:
  case 5: {
    g_op = "add_property";
    u32 id = pick_id();
    const char *name = pick_name();
    NetPropertyType type =
        (NetPropertyType)(below(12) == 0 ? (int)below(9) : (int)below(5));
    u32 offset = below(OBJECT_BYTES - 16 + 1);
    ReplicationFlags flags = (ReplicationFlags)below(16);
    BOTH(c_ref_net_add_property(g_c, id, name, type, offset, flags),
         net_add_property(g_r, id, name, type, offset, flags));
    break;
  }
  case 6:
  case 7: {
    g_op = "add_string_property";
    u32 id = pick_id();
    const char *name = pick_name();
    u32 capacity = below(8) == 0 ? below(400) : 1 + below(256);
    u32 room = capacity <= OBJECT_BYTES ? OBJECT_BYTES - capacity : 0;
    u32 offset = below(room + 1);
    ReplicationFlags flags = (ReplicationFlags)below(16);
    BOTH(c_ref_net_add_string_property(g_c, id, name, offset, capacity, flags),
         net_add_string_property(g_r, id, name, offset, capacity, flags));
    break;
  }
  case 8: {
    g_op = "register_rpc";
    u32 id = pick_id();
    const char *name = pick_name();
    void (*h)(void *, void *) = below(3) ? rpc_handler : NULL;
    BOTH(c_ref_net_register_rpc(g_c, id, name, h),
         net_register_rpc(g_r, id, name, h));
    break;
  }
  case 9:
  case 10: {
    g_op = "update_relevancy";
    u32 id = pick_id(), client = pick_client();
    bool relevant = below(3) != 0;
    BOTH(c_ref_net_update_relevancy(g_c, id, client, relevant),
         net_update_relevancy(g_r, id, client, relevant));
    break;
  }
  case 11: {
    g_op = "set_priority";
    u32 id = pick_id(), client = pick_client();
    f32 priority = below(20) == 0 ? NAN : rnd_float(-2.0f, 5.0f);
    BOTH(c_ref_net_set_priority(g_c, id, client, priority),
         net_set_priority(g_r, id, client, priority));
    break;
  }
  case 12:
  case 13:
  case 14:
  case 15:
    g_op = "mutate objects";
    mutate_objects();
    break;
  case 16: {
    g_op = "settings (direct)";
    switch (below(4)) {
    case 0:
      g_c->bytes_per_second_limit = g_r->bytes_per_second_limit =
          below(2) ? 100000 : below(20000);
      break;
    case 1:
      g_c->enable_delta_compression = g_r->enable_delta_compression =
          below(4) != 0;
      break;
    case 2:
      g_c->authority = g_r->authority =
          (NetAuthority)(below(4) ? NET_AUTHORITY_SERVER : (int)below(3));
      break;
    default:
      g_c->local_client_id = g_r->local_client_id = below(70);
      break;
    }
    break;
  }
  default: {
    g_op = "replicate_objects";
    f32 dt = below(10) == 0 ? rnd_float(-0.5f, 2.0f) : rnd_float(0.0f, 0.2f);
    g_refuse = below(4) == 0 ? ((uint64_t)rnd() << 32 | rnd()) &
                                   ((uint64_t)rnd() << 32 | rnd())
                             : 0;
    int nulls = (int)below(25);
    void *(*gb)(u32) = nulls == 0 ? NULL : get_buffer;
    void (*sp)(u32, void *, u32) = nulls == 1 ? NULL : send_packet;
    BOTH(c_ref_net_replicate_objects(g_c, dt, gb, sp),
         net_replicate_objects(g_r, dt, gb, sp));
    break;
  }
  }
  compare_systems(true);
}

static void fill_to_limit(void) {
  g_op = "register to the limit";
  for (u32 i = g_c->object_count; i <= NET_MAX_REPLICATED_OBJECTS; i++) {
    u64 rc = 0, rr = 0;
    BOTH(rc = c_ref_net_register_object(g_c, NULL, i),
         rr = net_register_object(g_r, NULL, i));
    same_u64(rc, rr, "register_object");
  }
  compare_systems(false);
  BOTH(c_ref_net_add_property(g_c, NET_MAX_REPLICATED_OBJECTS - 1, "last",
                              NET_PROP_INT, 0, REPLICATE_ALWAYS),
       net_add_property(g_r, NET_MAX_REPLICATED_OBJECTS - 1, "last",
                        NET_PROP_INT, 0, REPLICATE_ALWAYS));
  same_u64(g_c->objects[NET_MAX_REPLICATED_OBJECTS - 1].property_count,
           g_r->objects[NET_MAX_REPLICATED_OBJECTS - 1].property_count,
           "last object properties");
}

int main(void) {
  const uint32_t seeds = 60, steps = 1500;
  memset(g_long, 'L', sizeof g_long - 1);
  for (g_seed = 1; g_seed <= seeds; g_seed++) {
    g_rng = g_seed * 2246822519u + 307;
    for (int k = 0; k < OBJECTS; k++)
      for (int i = 0; i < OBJECT_BYTES; i++)
        g_objects[k][i] = (uint8_t)rnd();
    NetAuthority authority =
        (NetAuthority)(below(6) ? NET_AUTHORITY_SERVER : (int)below(3));
    u32 local = below(4) ? 0 : below(70);
    g_op = "create";
    BOTH(g_c = c_ref_net_replication_create(authority, local),
         g_r = net_replication_create(authority, local));
    if (!g_c || !g_r) {
      fprintf(stderr, "allocation failed\n");
      return 1;
    }
    compare_systems(true);
    for (g_step = 0; g_step < steps; g_step++)
      step();
    if (g_seed % 20 == 0)
      fill_to_limit();
    g_op = "destroy";
    BOTH(c_ref_net_replication_destroy(g_c), net_replication_destroy(g_r));
    g_c = g_r = NULL;
  }
  printf("net replication parity: %u seeds x %u steps, %lu comparisons, "
         "%lu mismatches\n",
         seeds, steps, g_checks, g_fail);
  if (g_fail && !PARITY_REPORT_ONLY)
    return 1;
  return 0;
}
