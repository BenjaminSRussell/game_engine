/*
 * state_sync_parity_test.c
 *
 * Runs the original C state synchronizer (src/engine/network/state_sync.c)
 * and the Rust port (libengine_rs, rust/engine_net_state_sync) side by side
 * on the same random operation sequences: synchronizers of every size,
 * register and unregister, position, rotation, velocity, animation and
 * property updates, snapshots with every change mask, applying states and
 * snapshots (taken or built by the driver), interpolation and prediction
 * at good and bad times, delta compression round trips, statistics and the
 * settings. Floats include zeros of both signs, NaN, infinities,
 * subnormals and huge values.
 *
 * Time is the driver's: it defines clock_gettime, so both sides read the
 * same clock. After every call the driver compares the return value and
 * every output byte (snapshots, interpolated and predicted states,
 * compressed buffers, statistics). Floats are compared bit for bit, except
 * that in interpolated and predicted states any NaN matches any NaN (which
 * NaN an operation on two NaNs returns depends on the compiler).
 */

#include "network/state_sync.h"

#include <float.h>
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

#ifndef PARITY_REPORT_ONLY
#define PARITY_REPORT_ONLY 0
#endif

/* ---- the original C implementation, renamed by the build ---- */
StateSynchronizer *c_ref_state_sync_create(uint32_t max_entities);
void c_ref_state_sync_destroy(StateSynchronizer *sync);
int c_ref_state_sync_register_entity(StateSynchronizer *sync,
                                     EntityID entity_id);
int c_ref_state_sync_unregister_entity(StateSynchronizer *sync,
                                       EntityID entity_id);
int c_ref_state_sync_update_position(StateSynchronizer *sync,
                                     EntityID entity_id, const Vec3 *position);
int c_ref_state_sync_update_rotation(StateSynchronizer *sync,
                                     EntityID entity_id, const Quat *rotation);
int c_ref_state_sync_update_velocity(StateSynchronizer *sync,
                                     EntityID entity_id, const Vec3 *velocity);
int c_ref_state_sync_update_animation(StateSynchronizer *sync,
                                      EntityID entity_id,
                                      uint32_t animation_id,
                                      float animation_time);
int c_ref_state_sync_update_property(StateSynchronizer *sync,
                                     EntityID entity_id, uint32_t property_id,
                                     const void *data, size_t data_size);
int c_ref_state_sync_create_snapshot(StateSynchronizer *sync,
                                     StateSnapshot **snapshot,
                                     StateChangeType change_mask);
void c_ref_state_sync_free_snapshot(StateSnapshot *snapshot);
int c_ref_state_sync_apply_state(StateSynchronizer *sync,
                                 const EntityState *state);
int c_ref_state_sync_apply_snapshot(StateSynchronizer *sync,
                                    const StateSnapshot *snapshot);
int c_ref_state_sync_get_interpolated_state(StateSynchronizer *sync,
                                            EntityID entity_id,
                                            float interpolation_time,
                                            InterpolatedState *state);
int c_ref_state_sync_delta_compress_snapshot(StateSynchronizer *sync,
                                             const StateSnapshot *snapshot,
                                             DeltaCompressed **compressed);
void c_ref_state_sync_free_delta_compressed(DeltaCompressed *compressed);
int c_ref_state_sync_delta_decompress(StateSynchronizer *sync,
                                      const DeltaCompressed *compressed,
                                      StateSnapshot **snapshot);
int c_ref_state_sync_predict_state(StateSynchronizer *sync, EntityID entity_id,
                                   float prediction_time,
                                   Vec3 *predicted_position);
int c_ref_state_sync_get_statistics(StateSynchronizer *sync,
                                    SyncStatistics *stats);
int c_ref_state_sync_set_update_rate(StateSynchronizer *sync,
                                     uint32_t updates_per_second);
int c_ref_state_sync_set_interpolation_enabled(StateSynchronizer *sync,
                                               bool enabled);
int c_ref_state_sync_set_prediction_enabled(StateSynchronizer *sync,
                                            bool enabled);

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

static void same_bytes(const void *c, const void *r, size_t n,
                       const char *what) {
  g_checks++;
  if (n && memcmp(c, r, n) != 0) {
    const uint8_t *a = c, *b = r;
    size_t i = 0;
    while (a[i] == b[i])
      i++;
    report(what, a[i], b[i]);
    if (g_fail <= 30)
      fprintf(stderr, "  first difference at byte %zu of %zu\n", i, n);
  }
}

/* Like same_bytes for structs of floats, except that a NaN matches any NaN.
 * When both operands of an add or multiply are NaN, x86 returns the first
 * one, and gcc and LLVM may order commutative operands differently. So
 * which NaN (sign and payload) comes out is up to the compiler, and IEEE 754
 * does not specify it either. Seen as C 0xFFC00000 vs Rust 0x7FC00000. */
static bool is_nan_bits(uint32_t w) {
  return (w & 0x7F800000u) == 0x7F800000u && (w & 0x007FFFFFu) != 0;
}

static void same_float_bytes(const void *c, const void *r, size_t n,
                             const char *what) {
  uint8_t a[256], b[256];
  memcpy(a, c, n);
  memcpy(b, r, n);
  for (size_t i = 0; i + 4 <= n; i += 4) {
    uint32_t wa, wb;
    memcpy(&wa, a + i, 4);
    memcpy(&wb, b + i, 4);
    if (is_nan_bits(wa) && is_nan_bits(wb))
      memcpy(b + i, a + i, 4);
  }
  same_bytes(a, b, n, what);
}

/* ---- the clock: both sides read the driver's ---- */
static struct timespec g_now = {5000, 0};

int clock_gettime(clockid_t clock_id, struct timespec *tp) {
  (void)clock_id;
  *tp = g_now;
  return 0;
}

static void advance(void) {
  long long nsec = (long long)g_now.tv_nsec + (long long)below(40000000);
  g_now.tv_sec += (time_t)(nsec / 1000000000);
  g_now.tv_nsec = (long)(nsec % 1000000000);
  if (below(200) == 0)
    g_now.tv_sec += (time_t)below(100000);
}

/* ---- inputs ---- */
static float rf(void) {
  switch (below(16)) {
  case 0:
    return 0.0f;
  case 1:
    return -0.0f;
  case 2:
    return NAN;
  case 3:
    return below(2) ? INFINITY : -INFINITY;
  case 4:
    return below(2) ? 1e-41f : -FLT_MIN;
  case 5:
    return below(2) ? FLT_MAX : -3e38f;
  case 6:
  case 7:
    return (float)((int)below(21) - 10);
  default:
    return (float)(int32_t)rnd() / 65536.0f;
  }
}

/* An interpolation or prediction time: mostly in [0, 1]. */
static float rt(void) {
  switch (below(10)) {
  case 0:
    return 0.0f;
  case 1:
    return 1.0f;
  case 2:
    return -0.25f;
  case 3:
    return 1.5f;
  case 4:
    return below(3) ? (float)below(1000) / 999.0f : NAN;
  case 5:
    return rf();
  default:
    return (float)below(1 << 20) / (float)(1 << 20);
  }
}

static Vec3 rv(void) {
  Vec3 v = {rf(), rf(), rf()};
  return v;
}

static Quat rq(void) {
  Quat q = {rf(), rf(), rf(), rf()};
  if (below(3) == 0) {
    q.x = q.y = q.z = 0.0f;
    q.w = below(2) ? 1.0f : -1.0f;
  }
  return q;
}

static EntityID rid(void) {
  return below(16) == 0 ? (EntityID)rnd() : (EntityID)below(13);
}

static uint32_t rmask(void) {
  switch (below(4)) {
  case 0:
    return rnd();
  case 1:
    return 63;
  default:
    return below(64);
  }
}

static void random_state(EntityState *s) {
  memset(s, 0, sizeof *s);
  s->entity_id = rid();
  s->timestamp = ((uint64_t)rnd() << 32) | rnd();
  s->change_flags = rmask();
  s->position = rv();
  s->rotation = rq();
  s->scale = rv();
  s->velocity = rv();
  s->angular_velocity = rv();
  s->animation_id = rnd();
  s->animation_time = rf();
  s->property_count = below(4);
}

/* ---- synchronizers ---- */
#define SLOTS 2
#define KEEP 3
typedef struct {
  StateSynchronizer *s[2];
  StateSnapshot *snap[2][KEEP]; /* snapshots taken on each side */
} Slot;
static Slot g_slot[SLOTS];

static void free_kept(Slot *g, int i) {
  c_ref_state_sync_free_snapshot(g->snap[0][i]);
  state_sync_free_snapshot(g->snap[1][i]);
  g->snap[0][i] = g->snap[1][i] = NULL;
}

static void compare_snapshots(const StateSnapshot *c, const StateSnapshot *r,
                              const char *what) {
  same_u64(c != NULL, r != NULL, what);
  if (!c || !r)
    return;
  same_u64(c->state_count, r->state_count, "state count");
  same_u64(c->snapshot_time, r->snapshot_time, "snapshot time");
  if (c->state_count == r->state_count)
    same_bytes(c->states, r->states, c->state_count * sizeof(EntityState),
               "states");
}

static void compare_stats(Slot *g) {
  SyncStatistics c, r;
  memset(&c, 0x55, sizeof c);
  memset(&r, 0x55, sizeof r);
  int rc = c_ref_state_sync_get_statistics(g->s[0], &c);
  int rr = state_sync_get_statistics(g->s[1], &r);
  same_u64((unsigned)rc, (unsigned)rr, "statistics");
  /* Bytes 12..15 are padding the C code never writes. */
  same_bytes(&c, &r, 12, "statistics counts");
  same_bytes((char *)&c + 16, (char *)&r + 16, 20, "statistics totals");
}

static int pick_slot(void) {
  int k = (int)below(SLOTS);
  return g_slot[k].s[0] && g_slot[k].s[1] ? k : -1;
}

/* ---- operations ---- */
static void op_create(void) {
  int k = (int)below(SLOTS);
  Slot *g = &g_slot[k];
  if (g->s[0] || g->s[1]) {
    if (below(3))
      return;
    g_op = "destroy";
    for (int i = 0; i < KEEP; i++)
      free_kept(g, i);
    c_ref_state_sync_destroy(g->s[0]);
    state_sync_destroy(g->s[1]);
    g->s[0] = g->s[1] = NULL;
    return;
  }
  uint32_t max = below(4) == 0 ? 0 : 1 + below(10);
  g_op = "create";
  g->s[0] = c_ref_state_sync_create(max);
  g->s[1] = state_sync_create(max);
  same_u64(g->s[0] != NULL, g->s[1] != NULL, "create");
}

static void op_register(void) {
  int k = pick_slot();
  if (k < 0)
    return;
  EntityID id = rid();
  bool null_sync = below(30) == 0;
  bool unreg = below(3) == 0;
  g_op = unreg ? "unregister" : "register";
  int rc, rr;
  if (unreg) {
    rc = c_ref_state_sync_unregister_entity(null_sync ? NULL : g_slot[k].s[0],
                                            id);
    rr = state_sync_unregister_entity(null_sync ? NULL : g_slot[k].s[1], id);
  } else {
    rc = c_ref_state_sync_register_entity(null_sync ? NULL : g_slot[k].s[0],
                                          id);
    rr = state_sync_register_entity(null_sync ? NULL : g_slot[k].s[1], id);
  }
  same_u64((unsigned)rc, (unsigned)rr, g_op);
}

static void op_update(void) {
  int k = pick_slot();
  if (k < 0)
    return;
  StateSynchronizer *c = g_slot[k].s[0], *r = g_slot[k].s[1];
  EntityID id = rid();
  bool null_sync = below(30) == 0, null_arg = below(30) == 0;
  if (null_sync)
    c = r = NULL;
  int rc = 0, rr = 0;
  switch (below(5)) {
  case 0: {
    Vec3 v = rv();
    g_op = "update position";
    rc = c_ref_state_sync_update_position(c, id, null_arg ? NULL : &v);
    rr = state_sync_update_position(r, id, null_arg ? NULL : &v);
    break;
  }
  case 1: {
    Quat q = rq();
    g_op = "update rotation";
    rc = c_ref_state_sync_update_rotation(c, id, null_arg ? NULL : &q);
    rr = state_sync_update_rotation(r, id, null_arg ? NULL : &q);
    break;
  }
  case 2: {
    Vec3 v = rv();
    g_op = "update velocity";
    rc = c_ref_state_sync_update_velocity(c, id, null_arg ? NULL : &v);
    rr = state_sync_update_velocity(r, id, null_arg ? NULL : &v);
    break;
  }
  case 3: {
    uint32_t anim = rnd();
    float t = rf();
    g_op = "update animation";
    rc = c_ref_state_sync_update_animation(c, id, anim, t);
    rr = state_sync_update_animation(r, id, anim, t);
    break;
  }
  default: {
    uint8_t data[300];
    for (size_t i = 0; i < sizeof data; i++)
      data[i] = (uint8_t)rnd();
    uint32_t prop = below(40);
    size_t size = below(8) == 0 ? 257 + below(40) : below(257);
    g_op = "update property";
    rc = c_ref_state_sync_update_property(c, id, prop,
                                          null_arg ? NULL : data, size);
    rr = state_sync_update_property(r, id, prop, null_arg ? NULL : data, size);
  }
  }
  same_u64((unsigned)rc, (unsigned)rr, g_op);
}

static void op_snapshot(void) {
  int k = pick_slot();
  if (k < 0)
    return;
  Slot *g = &g_slot[k];
  uint32_t mask = rmask();
  int i = (int)below(KEEP);
  free_kept(g, i);
  StateSnapshot *c = NULL, *r = NULL;
  bool null_out = below(30) == 0;
  g_op = "snapshot";
  int rc = c_ref_state_sync_create_snapshot(g->s[0], null_out ? NULL : &c,
                                            (StateChangeType)mask);
  int rr = state_sync_create_snapshot(g->s[1], null_out ? NULL : &r,
                                      (StateChangeType)mask);
  same_u64((unsigned)rc, (unsigned)rr, "snapshot");
  if (rc == 0 && rr == 0) {
    compare_snapshots(c, r, "snapshot made");
    g->snap[0][i] = c;
    g->snap[1][i] = r;
  }
}

/* A kept snapshot pair, or one built here (the same bytes for both). */
static void with_snapshot(Slot *g, void (*use)(Slot *, const StateSnapshot *,
                                               const StateSnapshot *)) {
  int i = (int)below(KEEP + 1);
  if (i < KEEP && g->snap[0][i] && g->snap[1][i]) {
    use(g, g->snap[0][i], g->snap[1][i]);
    return;
  }
  uint32_t n = below(6);
  EntityState *states = calloc(n ? n : 1, sizeof(EntityState));
  for (uint32_t j = 0; j < n; j++)
    random_state(&states[j]);
  StateSnapshot built = {states, n, ((uint64_t)rnd() << 32) | rnd()};
  use(g, &built, &built);
  free(states);
}

static void apply_snapshot(Slot *g, const StateSnapshot *c,
                           const StateSnapshot *r) {
  g_op = "apply snapshot";
  int rc = c_ref_state_sync_apply_snapshot(g->s[0], c);
  int rr = state_sync_apply_snapshot(g->s[1], r);
  same_u64((unsigned)rc, (unsigned)rr, "apply snapshot");
}

static void compress_snapshot(Slot *g, const StateSnapshot *c,
                              const StateSnapshot *r) {
  DeltaCompressed *dc = NULL, *dr = NULL;
  g_op = "compress";
  int rc = c_ref_state_sync_delta_compress_snapshot(g->s[0], c, &dc);
  int rr = state_sync_delta_compress_snapshot(g->s[1], r, &dr);
  same_u64((unsigned)rc, (unsigned)rr, "compress");
  if (rc || rr)
    return;
  same_u64(dc->size, dr->size, "compressed size");
  same_u64(dc->entity_count, dr->entity_count, "compressed count");
  if (dc->size == dr->size)
    same_bytes(dc->data, dr->data, dc->size, "compressed bytes");
  /* Sometimes claim a different count: decompress copies `size` bytes
   * whatever the count says (only a smaller count stays in bounds). */
  if (below(5) == 0 && dc->entity_count) {
    dc->entity_count--;
    dr->entity_count--;
  }
  StateSnapshot *sc = NULL, *sr = NULL;
  g_op = "decompress";
  rc = c_ref_state_sync_delta_decompress(g->s[0], dc, &sc);
  rr = state_sync_delta_decompress(g->s[1], dr, &sr);
  same_u64((unsigned)rc, (unsigned)rr, "decompress");
  if (rc == 0 && rr == 0) {
    same_u64(sc->state_count, sr->state_count, "decompressed count");
    same_u64(sc->snapshot_time, sr->snapshot_time, "decompressed time");
    same_bytes(sc->states, sr->states, dc->size, "decompressed states");
    if (below(2))
      apply_snapshot(g, sc, sr);
  }
  c_ref_state_sync_free_snapshot(sc);
  state_sync_free_snapshot(sr);
  c_ref_state_sync_free_delta_compressed(dc);
  state_sync_free_delta_compressed(dr);
}

static void op_apply(void) {
  int k = pick_slot();
  if (k < 0)
    return;
  Slot *g = &g_slot[k];
  switch (below(4)) {
  case 0:
  case 1: {
    EntityState s;
    random_state(&s);
    bool null_state = below(30) == 0;
    g_op = "apply state";
    int rc = c_ref_state_sync_apply_state(g->s[0], null_state ? NULL : &s);
    int rr = state_sync_apply_state(g->s[1], null_state ? NULL : &s);
    same_u64((unsigned)rc, (unsigned)rr, "apply state");
    break;
  }
  case 2:
    with_snapshot(g, apply_snapshot);
    break;
  default:
    with_snapshot(g, compress_snapshot);
  }
}

static void op_query(void) {
  int k = pick_slot();
  if (k < 0)
    return;
  Slot *g = &g_slot[k];
  EntityID id = rid();
  float t = rt();
  bool null_out = below(30) == 0;
  int rc, rr;
  if (below(2)) {
    InterpolatedState c, r;
    memset(&c, 0x6b, sizeof c);
    memset(&r, 0x6b, sizeof r);
    g_op = "interpolate";
    rc = c_ref_state_sync_get_interpolated_state(g->s[0], id, t,
                                                 null_out ? NULL : &c);
    rr = state_sync_get_interpolated_state(g->s[1], id, t,
                                           null_out ? NULL : &r);
    same_u64((unsigned)rc, (unsigned)rr, "interpolate");
    same_float_bytes(&c, &r, sizeof c, "interpolated state");
  } else {
    Vec3 c, r;
    memset(&c, 0x6b, sizeof c);
    memset(&r, 0x6b, sizeof r);
    g_op = "predict";
    rc = c_ref_state_sync_predict_state(g->s[0], id, t, null_out ? NULL : &c);
    rr = state_sync_predict_state(g->s[1], id, t, null_out ? NULL : &r);
    same_u64((unsigned)rc, (unsigned)rr, "predict");
    same_float_bytes(&c, &r, sizeof c, "predicted position");
  }
}

static void op_settings(void) {
  int k = pick_slot();
  if (k < 0)
    return;
  Slot *g = &g_slot[k];
  bool null_sync = below(20) == 0;
  StateSynchronizer *c = null_sync ? NULL : g->s[0];
  StateSynchronizer *r = null_sync ? NULL : g->s[1];
  int rc, rr;
  switch (below(3)) {
  case 0: {
    uint32_t rate = below(3) == 0 ? 0 : rnd();
    g_op = "update rate";
    rc = c_ref_state_sync_set_update_rate(c, rate);
    rr = state_sync_set_update_rate(r, rate);
    break;
  }
  case 1: {
    bool on = below(2);
    g_op = "interpolation";
    rc = c_ref_state_sync_set_interpolation_enabled(c, on);
    rr = state_sync_set_interpolation_enabled(r, on);
    break;
  }
  default: {
    bool on = below(2);
    g_op = "prediction";
    rc = c_ref_state_sync_set_prediction_enabled(c, on);
    rr = state_sync_set_prediction_enabled(r, on);
  }
  }
  same_u64((unsigned)rc, (unsigned)rr, g_op);
}

static void op_nulls(void) {
  StateSnapshot *s = NULL;
  DeltaCompressed *d = NULL;
  SyncStatistics st;
  InterpolatedState is;
  Vec3 v = {0, 0, 0};
  EntityState es;
  memset(&es, 0, sizeof es);
  g_op = "null synchronizer";
  same_u64((unsigned)c_ref_state_sync_create_snapshot(NULL, &s, 0),
           (unsigned)state_sync_create_snapshot(NULL, &s, 0), "snapshot");
  same_u64((unsigned)c_ref_state_sync_apply_state(NULL, &es),
           (unsigned)state_sync_apply_state(NULL, &es), "apply");
  same_u64((unsigned)c_ref_state_sync_delta_compress_snapshot(NULL, s, &d),
           (unsigned)state_sync_delta_compress_snapshot(NULL, s, &d),
           "compress");
  same_u64((unsigned)c_ref_state_sync_delta_decompress(NULL, d, &s),
           (unsigned)state_sync_delta_decompress(NULL, d, &s), "decompress");
  same_u64((unsigned)c_ref_state_sync_get_statistics(NULL, &st),
           (unsigned)state_sync_get_statistics(NULL, &st), "statistics");
  same_u64((unsigned)c_ref_state_sync_get_interpolated_state(NULL, 1, 0.5f,
                                                             &is),
           (unsigned)state_sync_get_interpolated_state(NULL, 1, 0.5f, &is),
           "interpolate");
  same_u64((unsigned)c_ref_state_sync_predict_state(NULL, 1, 0.5f, &v),
           (unsigned)state_sync_predict_state(NULL, 1, 0.5f, &v), "predict");
  c_ref_state_sync_destroy(NULL);
  state_sync_destroy(NULL);
  c_ref_state_sync_free_snapshot(NULL);
  state_sync_free_snapshot(NULL);
  c_ref_state_sync_free_delta_compressed(NULL);
  state_sync_free_delta_compressed(NULL);
}

static void step(void) {
  advance();
  switch (below(24)) {
  case 0:
    op_create();
    break;
  case 1:
  case 2:
  case 3:
    op_register();
    break;
  case 4:
  case 5:
  case 6:
  case 7:
  case 8:
  case 9:
    op_update();
    break;
  case 10:
  case 11:
  case 12:
    op_snapshot();
    break;
  case 13:
  case 14:
  case 15:
  case 16:
    op_apply();
    break;
  case 17:
  case 18:
  case 19:
  case 20:
    op_query();
    break;
  case 21:
  case 22:
    op_settings();
    break;
  default:
    op_nulls();
  }
  for (int k = 0; k < SLOTS; k++)
    if (g_slot[k].s[0] && g_slot[k].s[1])
      compare_stats(&g_slot[k]);
}

int main(void) {
  const uint32_t seeds = 300, steps = 2000;
  for (g_seed = 1; g_seed <= seeds; g_seed++) {
    g_rng = g_seed * 2654435761u + 7;
    for (g_step = 0; g_step < steps; g_step++)
      step();
    for (int k = 0; k < SLOTS; k++) {
      Slot *g = &g_slot[k];
      for (int i = 0; i < KEEP; i++)
        free_kept(g, i);
      c_ref_state_sync_destroy(g->s[0]);
      state_sync_destroy(g->s[1]);
      g->s[0] = g->s[1] = NULL;
    }
  }
  printf("state sync parity: %u seeds x %u steps, %lu comparisons, "
         "%lu mismatches\n",
         seeds, steps, g_checks, g_fail);
  return g_fail && !PARITY_REPORT_ONLY ? 1 : 0;
}
