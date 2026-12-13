/*
 * net_prediction_parity_test.c
 *
 * Runs the original C client prediction
 * (src/engine/network/prediction/net_prediction_impl.c) and the Rust port
 * (libengine_rs, rust/engine_net_prediction/src/prediction.rs) side by side
 * on the same random operation sequences: plain, input and enhanced frames,
 * position / rotation / full-state prediction (including in place),
 * reconciliation (small and large errors, so both smoothing and rollback
 * run), explicit rollbacks, smoothing, history clearing, component masks and
 * weights, and every query. Inputs include zeros, signed zeros, huge values,
 * infinities and NaN.
 *
 * Per call it compares every return value and out-parameter and every log
 * line (level, category, formatted text). Every 32 steps and at the end it
 * compares the whole ClientPrediction struct: every history frame and every
 * entity, field by field, including the bytes behind input and custom-data
 * pointers. Floats compare by bit pattern (any NaN equals any NaN).
 *
 * The C reference is built with -ffp-contract=off (STRICT).
 *
 * Inputs the driver avoids, because the C code has undefined behaviour on
 * them (the Rust port stops at the array bound instead):
 *   - custom_data_count above MAX_STATE_COMPONENTS (reads past the array);
 *   - a non-NULL input_state with input_size 0, or a non-NULL custom data
 *     pointer with data_size 0, in an enhanced frame (the C code keeps the
 *     caller's pointer and later frees it);
 *   - non-NULL custom data pointers in a server state given to
 *     reconcile_full_state (copied shallowly, later freed by destroy).
 */

#include "network/network_prediction.h"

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

/* The layout the Rust port asserts too (LP64). */
_Static_assert(sizeof(PhysicsState) == 48, "PhysicsState");
_Static_assert(offsetof(PhysicsState, mass) == 36, "PhysicsState.mass");
_Static_assert(sizeof(CustomStateData) == 16, "CustomStateData");
_Static_assert(sizeof(PredictionFrame) == 480, "PredictionFrame");
_Static_assert(offsetof(PredictionFrame, physics_state) == 144, "pf.physics");
_Static_assert(offsetof(PredictionFrame, custom_data) == 192, "pf.custom");
_Static_assert(offsetof(PredictionFrame, input_state) == 456, "pf.input");
_Static_assert(offsetof(PredictionFrame, is_confirmed) == 472, "pf.conf");
_Static_assert(sizeof(EntityPrediction) == 896, "EntityPrediction");
_Static_assert(offsetof(EntityPrediction, server_position) == 448, "ep.sp");
_Static_assert(offsetof(EntityPrediction, server_custom_count) == 864,
               "ep.scc");
_Static_assert(offsetof(EntityPrediction, component_mask) == 892, "ep.mask");
_Static_assert(sizeof(ClientPrediction) == 963792, "ClientPrediction");
_Static_assert(offsetof(ClientPrediction, entities) == 30736, "cp.entities");
_Static_assert(offsetof(ClientPrediction, entity_count) == 948240, "cp.ec");
_Static_assert(offsetof(ClientPrediction, rollback_buffer) == 948336,
               "cp.rb");
_Static_assert(offsetof(ClientPrediction, component_weights) == 963716,
               "cp.w");

/* Implemented in net_prediction_impl.c, not declared in the header. */
void prediction_rollback_and_replay(ClientPrediction *pred, u32 entity_id,
                                    u32 confirmed_frame);
void prediction_rollback_and_replay_full_state(ClientPrediction *pred,
                                               u32 entity_id,
                                               u32 confirmed_frame);
void prediction_get_entity_state(ClientPrediction *pred, u32 entity_id,
                                 PredictionFrame *state);

/* ---- the original C implementation, renamed by the build ---- */
#define DECLARE_BOTH(ret, name, ...)                                           \
  ret c_ref_##name(__VA_ARGS__);
DECLARE_BOTH(ClientPrediction *, prediction_create, void)
DECLARE_BOTH(void, prediction_destroy, ClientPrediction *)
DECLARE_BOTH(void, prediction_add_frame, ClientPrediction *, u32, Vec3, Vec3)
DECLARE_BOTH(void, prediction_add_frame_with_input, ClientPrediction *, u32,
             Vec3, Vec3, void *, u32)
DECLARE_BOTH(void, prediction_add_enhanced_frame, ClientPrediction *,
             const PredictionFrame *)
DECLARE_BOTH(Vec3, prediction_predict_position, ClientPrediction *, u32, Vec3,
             Vec3, Vec3, f32)
DECLARE_BOTH(Quat, prediction_predict_rotation, ClientPrediction *, u32, Quat,
             Vec3, f32)
DECLARE_BOTH(void, prediction_predict_full_state, ClientPrediction *, u32,
             const PredictionFrame *, f32, PredictionFrame *)
DECLARE_BOTH(void, prediction_reconcile, ClientPrediction *, u32, u32, Vec3,
             Vec3)
DECLARE_BOTH(void, prediction_reconcile_full_state, ClientPrediction *, u32,
             u32, const PredictionFrame *)
DECLARE_BOTH(void, prediction_rollback_and_replay, ClientPrediction *, u32,
             u32)
DECLARE_BOTH(void, prediction_rollback_and_replay_full_state,
             ClientPrediction *, u32, u32)
DECLARE_BOTH(void, prediction_enable_components, ClientPrediction *, u32)
DECLARE_BOTH(void, prediction_set_component_weight, ClientPrediction *, u32,
             f32)
DECLARE_BOTH(void, prediction_get_entity_state, ClientPrediction *, u32,
             PredictionFrame *)
DECLARE_BOTH(void, prediction_get_entity_errors, ClientPrediction *, u32,
             f32 *, f32 *, f32 *, f32 *)
DECLARE_BOTH(f32, prediction_get_entity_accuracy, ClientPrediction *, u32)
DECLARE_BOTH(bool, prediction_get_frame, ClientPrediction *, u32,
             PredictionFrame *)
DECLARE_BOTH(Vec3, prediction_get_current_position, ClientPrediction *)
DECLARE_BOTH(Vec3, prediction_get_current_velocity, ClientPrediction *)
DECLARE_BOTH(bool, prediction_was_mispredicted, ClientPrediction *)
DECLARE_BOTH(u32, prediction_get_last_acknowledged_frame, ClientPrediction *)
DECLARE_BOTH(void, prediction_clear_old_frames, ClientPrediction *, u32)
DECLARE_BOTH(u32, prediction_get_frames_to_resimulate, ClientPrediction *,
             PredictionFrame *, u32)
DECLARE_BOTH(void, prediction_clear_history, ClientPrediction *)
DECLARE_BOTH(void, prediction_update_smoothing, ClientPrediction *, f32)
DECLARE_BOTH(Vec3, prediction_get_smoothed_position, ClientPrediction *, u32)
DECLARE_BOTH(void, prediction_set_network_quality, ClientPrediction *, f32,
             f32)
DECLARE_BOTH(void, prediction_get_stats, ClientPrediction *, f32 *, f32 *,
             f32 *, u32 *)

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
  if (g_fail <= 25)
    fprintf(stderr,
            "MISMATCH seed %u step %u (%s) %s: C 0x%llx, Rust 0x%llx\n",
            g_seed, g_step, g_op, what, c, r);
}

static void same_u64(unsigned long long c, unsigned long long r,
                     const char *what) {
  g_checks++;
  if (c != r)
    report(what, c, r);
}

static void same_f32(f32 c, f32 r, const char *what) {
  g_checks++;
  if (isnan(c) && isnan(r))
    return;
  u32 bc, br;
  memcpy(&bc, &c, 4);
  memcpy(&br, &r, 4);
  if (bc != br)
    report(what, bc, br);
}

static void same_vec3(Vec3 c, Vec3 r, const char *what) {
  same_f32(c.x, r.x, what);
  same_f32(c.y, r.y, what);
  same_f32(c.z, r.z, what);
}

static void same_quat(Quat c, Quat r, const char *what) {
  same_f32(c.w, r.w, what);
  same_f32(c.x, r.x, what);
  same_f32(c.y, r.y, what);
  same_f32(c.z, r.z, what);
}

static void same_bytes(const void *c, const void *r, size_t n,
                       const char *what) {
  g_checks++;
  if (n && memcmp(c, r, n) != 0)
    report(what, 0, 1);
}

/* ---- logger stub shared by both sides ---- */
typedef struct {
  unsigned long long hash;
  u32 lines;
  char first[160];
} LogRecord;
static LogRecord g_log[2];
static int g_side;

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
  LogRecord *rec = &g_log[g_side];
  unsigned long long h = rec->hash ? rec->hash : 1469598103934665603ull;
  int fields[2] = {(int)level, (int)category};
  const unsigned char *p = (const unsigned char *)fields;
  for (size_t i = 0; i < sizeof fields; i++)
    h = (h ^ p[i]) * 1099511628211ull;
  for (const char *s = text; *s; s++)
    h = (h ^ (unsigned char)*s) * 1099511628211ull;
  h = (h ^ 0xFF) * 1099511628211ull;
  rec->hash = h;
  if (rec->lines++ == 0)
    snprintf(rec->first, sizeof rec->first, "%s", text);
}

static void compare_logs(void) {
  same_u64(g_log[0].lines, g_log[1].lines, "log lines");
  g_checks++;
  if (g_log[0].hash != g_log[1].hash) {
    report("log text", g_log[0].hash, g_log[1].hash);
    if (g_fail <= 25)
      fprintf(stderr, "  first C log: \"%s\"\n  first Rust log: \"%s\"\n",
              g_log[0].first, g_log[1].first);
  }
}

#define BOTH(CALL_C, CALL_R)                                                   \
  do {                                                                         \
    memset(g_log, 0, sizeof g_log);                                            \
    g_side = 0;                                                                \
    CALL_C;                                                                    \
    g_side = 1;                                                                \
    CALL_R;                                                                    \
    g_side = 0;                                                                \
    compare_logs();                                                            \
  } while (0)

/* ---- random inputs ---- */
static f32 rf(void) {
  u32 r = below(200);
  if (r < 2)
    return NAN;
  if (r < 4)
    return r == 2 ? INFINITY : -INFINITY;
  if (r < 8)
    return r < 6 ? 0.0f : -0.0f;
  if (r < 12)
    return (r & 1 ? 1.0f : -1.0f) * 1.0e30f * (f32)(1 + below(9));
  if (r < 40)
    return ((f32)below(2001) - 1000.0f) / 1000.0f;
  return ((f32)below(100001) - 50000.0f) / 1000.0f;
}

static f32 rdt(void) {
  switch (below(12)) {
  case 0:
    return 0.0f;
  case 1:
    return -0.016f;
  case 2:
    return rf();
  case 3:
  case 4:
    return 0.2f;
  default:
    return (f32)below(500) / 1000.0f;
  }
}

static Vec3 rv(void) {
  Vec3 v;
  memset(&v, 0, sizeof v);
  v.x = rf();
  v.y = rf();
  v.z = rf();
  return v;
}

static Quat rq(void) {
  Quat q;
  memset(&q, 0, sizeof q);
  q.w = rf();
  q.x = rf();
  q.y = rf();
  q.z = rf();
  return q;
}

static u32 g_next_frame;
static u32 rframe(void) {
  switch (below(6)) {
  case 0:
    return rnd();
  case 1:
    return g_next_frame + below(4);
  default:
    return g_next_frame - below(70);
  }
}

static u32 rentity(void) { return below(10) ? below(6) : rnd(); }

static u32 rmask(void) {
  switch (below(5)) {
  case 0:
    return rnd();
  case 1:
  case 2:
    return 0xFFFF;
  default:
    return rnd() & 0x7F;
  }
}

/* Buffers random frames point into; never freed by the code under test. */
static u8 g_blobs[16][24];

/* A random frame. `owned_custom`: custom data entries point at g_blobs with
 * a size (safe to copy); otherwise their pointers are NULL. */
static void rand_frame(PredictionFrame *f, bool owned_custom) {
  memset(f, 0, sizeof *f);
  f->frame_number = rframe();
  f->position = rv();
  f->velocity = rv();
  f->acceleration = rv();
  f->rotation = rq();
  f->angular_velocity = below(3) ? rv() : f->angular_velocity;
  f->scale = rv();
  f->health = rf();
  f->animation_state.clip_id = rnd();
  f->animation_state.playback_time = rf();
  f->animation_state.blend_weight = rf();
  f->animation_state.state_flags = rnd();
  f->physics_state.force = rv();
  f->physics_state.torque = rv();
  f->physics_state.is_grounded = below(2);
  f->physics_state.is_sleeping = below(2);
  f->physics_state.mass = below(4) ? (f32)below(1000) / 100.0f : rf();
  f->custom_data_count = below(4) ? 0 : 1 + below(4);
  for (u32 i = 0; i < f->custom_data_count; i++) {
    f->custom_data[i].data_type = rnd();
    if (owned_custom && below(4)) {
      u32 b = below(16);
      for (u32 k = 0; k < sizeof g_blobs[b]; k++)
        g_blobs[b][k] = (u8)rnd();
      f->custom_data[i].data = g_blobs[b];
      f->custom_data[i].data_size = 1 + below(sizeof g_blobs[b]);
    } else {
      f->custom_data[i].data = NULL;
      f->custom_data[i].data_size = below(3) ? 0 : rnd();
    }
  }
  f->timestamp = rf();
  if (owned_custom && below(3) == 0) {
    u32 b = below(16);
    f->input_state = g_blobs[b];
    f->input_size = 1 + below(sizeof g_blobs[b]);
  }
  f->component_mask = rmask();
  f->is_confirmed = below(5) == 0;
}

/* ---- whole-state comparison ---- */
static void same_anim(const AnimationState *c, const AnimationState *r,
                      const char *what) {
  same_u64(c->clip_id, r->clip_id, what);
  same_f32(c->playback_time, r->playback_time, what);
  same_f32(c->blend_weight, r->blend_weight, what);
  same_u64(c->state_flags, r->state_flags, what);
}

static void same_phys(const PhysicsState *c, const PhysicsState *r,
                      const char *what) {
  same_vec3(c->force, r->force, what);
  same_vec3(c->torque, r->torque, what);
  same_u64(c->is_grounded, r->is_grounded, what);
  same_u64(c->is_sleeping, r->is_sleeping, what);
  same_f32(c->mass, r->mass, what);
}

static void same_custom(const CustomStateData *c, const CustomStateData *r,
                        u32 count, const char *what) {
  if (count > MAX_STATE_COMPONENTS)
    count = MAX_STATE_COMPONENTS;
  for (u32 i = 0; i < count; i++) {
    same_u64(c[i].data_type, r[i].data_type, what);
    same_u64(c[i].data_size, r[i].data_size, what);
    same_u64(c[i].data == NULL, r[i].data == NULL, what);
    /* Copies the code made itself hold data_size bytes; a shallow copy of a
     * caller pointer may not, so only compare when both differ from the
     * blobs (i.e. were allocated by the code). */
    const u8 *lo = (const u8 *)g_blobs, *hi = lo + sizeof g_blobs;
    bool c_owned =
        c[i].data && ((u8 *)c[i].data < lo || (u8 *)c[i].data >= hi);
    bool r_owned =
        r[i].data && ((u8 *)r[i].data < lo || (u8 *)r[i].data >= hi);
    same_u64(c_owned, r_owned, what);
    if (c_owned && r_owned && c[i].data_size == r[i].data_size)
      same_bytes(c[i].data, r[i].data, c[i].data_size, what);
  }
}

static void same_frame(const PredictionFrame *c, const PredictionFrame *r,
                       bool deep, const char *what) {
  same_u64(c->frame_number, r->frame_number, what);
  same_vec3(c->position, r->position, what);
  same_vec3(c->velocity, r->velocity, what);
  same_vec3(c->acceleration, r->acceleration, what);
  same_quat(c->rotation, r->rotation, what);
  same_vec3(c->angular_velocity, r->angular_velocity, what);
  same_vec3(c->scale, r->scale, what);
  same_f32(c->health, r->health, what);
  same_anim(&c->animation_state, &r->animation_state, what);
  same_phys(&c->physics_state, &r->physics_state, what);
  same_u64(c->custom_data_count, r->custom_data_count, what);
  same_f32(c->timestamp, r->timestamp, what);
  same_u64(c->input_state == NULL, r->input_state == NULL, what);
  same_u64(c->input_size, r->input_size, what);
  same_u64(c->component_mask, r->component_mask, what);
  same_u64(c->is_confirmed, r->is_confirmed, what);
  if (deep) {
    same_custom(c->custom_data, r->custom_data, c->custom_data_count, what);
    if (c->input_state && r->input_state && c->input_size == r->input_size)
      same_bytes(c->input_state, r->input_state, c->input_size, what);
  }
}

static void same_entity(const EntityPrediction *c, const EntityPrediction *r) {
  const char *w = "entity";
  same_u64(c->entity_id, r->entity_id, w);
  same_vec3(c->predicted_position, r->predicted_position, "predicted_position");
  same_vec3(c->predicted_velocity, r->predicted_velocity, "predicted_velocity");
  same_quat(c->predicted_rotation, r->predicted_rotation, "predicted_rotation");
  same_vec3(c->predicted_angular_velocity, r->predicted_angular_velocity, w);
  same_vec3(c->predicted_scale, r->predicted_scale, w);
  same_f32(c->predicted_health, r->predicted_health, w);
  same_anim(&c->predicted_animation, &r->predicted_animation, w);
  same_phys(&c->predicted_physics, &r->predicted_physics, w);
  same_u64(c->predicted_custom_count, r->predicted_custom_count, w);
  same_custom(c->predicted_custom, r->predicted_custom,
              c->predicted_custom_count, w);
  same_vec3(c->server_position, r->server_position, w);
  same_vec3(c->server_velocity, r->server_velocity, w);
  same_quat(c->server_rotation, r->server_rotation, w);
  same_vec3(c->server_angular_velocity, r->server_angular_velocity, w);
  same_vec3(c->server_scale, r->server_scale, w);
  same_f32(c->server_health, r->server_health, w);
  same_anim(&c->server_animation, &r->server_animation, w);
  same_phys(&c->server_physics, &r->server_physics, w);
  same_u64(c->server_custom_count, r->server_custom_count, w);
  same_custom(c->server_custom, r->server_custom, c->server_custom_count, w);
  same_f32(c->position_error, r->position_error, "position_error");
  same_f32(c->rotation_error, r->rotation_error, "rotation_error");
  same_f32(c->velocity_error, r->velocity_error, "velocity_error");
  same_f32(c->health_error, r->health_error, "health_error");
  same_u64(c->needs_reconciliation, r->needs_reconciliation, w);
  same_u64(c->last_confirmed_frame, r->last_confirmed_frame, w);
  same_u64(c->component_mask, r->component_mask, w);
}

static void compare_system(const ClientPrediction *c,
                           const ClientPrediction *r) {
  same_u64(c->head, r->head, "head");
  same_u64(c->count, r->count, "count");
  same_u64(c->last_acknowledged_frame, r->last_acknowledged_frame, "ack");
  same_u64(c->mispredicted, r->mispredicted, "mispredicted");
  same_u64(c->entity_count, r->entity_count, "entity_count");
  same_vec3(c->smoothed_position, r->smoothed_position, "smoothed_position");
  same_quat(c->smoothed_rotation, r->smoothed_rotation, "smoothed_rotation");
  same_vec3(c->target_position, r->target_position, "target_position");
  same_quat(c->target_rotation, r->target_rotation, "target_rotation");
  same_f32(c->smoothing_time, r->smoothing_time, "smoothing_time");
  same_u64(c->rollback_head, r->rollback_head, "rollback_head");
  same_f32(c->rtt, r->rtt, "rtt");
  same_f32(c->packet_loss, r->packet_loss, "packet_loss");
  same_f32(c->prediction_accuracy, r->prediction_accuracy, "accuracy");
  same_u64(c->enabled_components, r->enabled_components, "enabled");
  for (int i = 0; i < MAX_STATE_COMPONENTS; i++)
    same_f32(c->component_weights[i], r->component_weights[i], "weights");
  for (int i = 0; i < MAX_PREDICTION_HISTORY; i++)
    same_frame(&c->history[i], &r->history[i], true, "history frame");
  u32 n = c->entity_count < r->entity_count ? c->entity_count : r->entity_count;
  for (u32 i = 0; i < n; i++)
    same_entity(&c->entities[i], &r->entities[i]);
}

/* ---- the driver ---- */
static ClientPrediction *g_c, *g_r;

static void step(void) {
  ClientPrediction *c = g_c, *r = g_r;
  u32 op = below(120);
  u32 id = rentity();

  if (op < 16) {
    g_op = "add_frame";
    Vec3 p = rv(), v = rv();
    u32 f = below(8) ? g_next_frame++ : rframe();
    BOTH(c_ref_prediction_add_frame(c, f, p, v),
         prediction_add_frame(r, f, p, v));
  } else if (op < 22) {
    g_op = "add_frame_with_input";
    Vec3 p = rv(), v = rv();
    u32 f = g_next_frame++;
    u8 input[16];
    for (int i = 0; i < 16; i++)
      input[i] = (u8)rnd();
    u32 size = below(17);
    bool null_input = below(5) == 0;
    BOTH(c_ref_prediction_add_frame_with_input(c, f, p, v,
                                               null_input ? NULL : input, size),
         prediction_add_frame_with_input(r, f, p, v, null_input ? NULL : input,
                                         size));
  } else if (op < 30) {
    g_op = "add_enhanced_frame";
    PredictionFrame f;
    rand_frame(&f, true);
    if (below(3))
      f.frame_number = g_next_frame++;
    bool null_frame = below(30) == 0;
    BOTH(c_ref_prediction_add_enhanced_frame(c, null_frame ? NULL : &f),
         prediction_add_enhanced_frame(r, null_frame ? NULL : &f));
  } else if (op < 40) {
    g_op = "predict_position";
    Vec3 p = rv(), v = rv(), a = rv();
    f32 dt = rdt();
    Vec3 oc, orr;
    BOTH(oc = c_ref_prediction_predict_position(c, id, p, v, a, dt),
         orr = prediction_predict_position(r, id, p, v, a, dt));
    same_vec3(oc, orr, "predict_position result");
  } else if (op < 46) {
    g_op = "predict_rotation";
    Quat q = rq();
    Vec3 w = below(3) ? rv() : (Vec3){{0, 0, 0, 0}};
    f32 dt = rdt();
    Quat oc, orr;
    BOTH(oc = c_ref_prediction_predict_rotation(c, id, q, w, dt),
         orr = prediction_predict_rotation(r, id, q, w, dt));
    same_quat(oc, orr, "predict_rotation result");
  } else if (op < 54) {
    g_op = "predict_full_state";
    PredictionFrame cur;
    rand_frame(&cur, false);
    f32 dt = rdt();
    static PredictionFrame out_c, out_r, in_c, in_r;
    memset(&out_c, 0xAB, sizeof out_c);
    memset(&out_r, 0xAB, sizeof out_r);
    u32 shape = below(12);
    if (shape == 0) {
      /* In place: current and predicted are the same frame. */
      in_c = in_r = cur;
      BOTH(c_ref_prediction_predict_full_state(c, id, &in_c, dt, &in_c),
           prediction_predict_full_state(r, id, &in_r, dt, &in_r));
      same_frame(&in_c, &in_r, false, "full_state in place");
    } else {
      BOTH(c_ref_prediction_predict_full_state(c, id, shape == 1 ? NULL : &cur,
                                               dt, shape == 2 ? NULL : &out_c),
           prediction_predict_full_state(r, id, shape == 1 ? NULL : &cur, dt,
                                         shape == 2 ? NULL : &out_r));
      if (shape > 2)
        same_frame(&out_c, &out_r, false, "full_state out");
    }
  } else if (op < 62) {
    g_op = "reconcile";
    u32 f = rframe();
    Vec3 p = rv(), v = rv();
    if (below(2)) {
      /* Near the current prediction, so the small-error path runs too. */
      Vec3 now = c_ref_prediction_get_current_position(c);
      p = now;
      p.x += (f32)below(100) / 1000.0f;
    }
    BOTH(c_ref_prediction_reconcile(c, id, f, p, v),
         prediction_reconcile(r, id, f, p, v));
  } else if (op < 68) {
    g_op = "reconcile_full_state";
    PredictionFrame s;
    rand_frame(&s, false);
    u32 f = rframe();
    bool null_state = below(25) == 0;
    BOTH(c_ref_prediction_reconcile_full_state(c, id, f,
                                               null_state ? NULL : &s),
         prediction_reconcile_full_state(r, id, f, null_state ? NULL : &s));
  } else if (op < 72) {
    g_op = "rollback";
    u32 f = rframe();
    if (below(2))
      BOTH(c_ref_prediction_rollback_and_replay(c, id, f),
           prediction_rollback_and_replay(r, id, f));
    else
      BOTH(c_ref_prediction_rollback_and_replay_full_state(c, id, f),
           prediction_rollback_and_replay_full_state(r, id, f));
  } else if (op < 78) {
    g_op = "update_smoothing";
    f32 dt = rdt();
    BOTH(c_ref_prediction_update_smoothing(c, dt),
         prediction_update_smoothing(r, dt));
  } else if (op < 82) {
    g_op = "get_smoothed_position";
    Vec3 oc, orr;
    BOTH(oc = c_ref_prediction_get_smoothed_position(c, id),
         orr = prediction_get_smoothed_position(r, id));
    same_vec3(oc, orr, "smoothed position");
  } else if (op < 85) {
    g_op = "set_network_quality";
    f32 rtt = below(3) ? (f32)below(400) / 1000.0f : rf();
    f32 loss = below(3) ? (f32)below(300) / 1000.0f : rf();
    BOTH(c_ref_prediction_set_network_quality(c, rtt, loss),
         prediction_set_network_quality(r, rtt, loss));
  } else if (op < 88) {
    g_op = "get_stats";
    f32 ac = 7, ar = 7, tc = 7, tr = 7, lc = 7, lr = 7;
    u32 mc = 7, mr = 7;
    u32 m = below(16);
    BOTH(c_ref_prediction_get_stats(c, m & 1 ? NULL : &ac, m & 2 ? NULL : &tc,
                                    m & 4 ? NULL : &lc, m & 8 ? NULL : &mc),
         prediction_get_stats(r, m & 1 ? NULL : &ar, m & 2 ? NULL : &tr,
                              m & 4 ? NULL : &lr, m & 8 ? NULL : &mr));
    same_f32(ac, ar, "stats accuracy");
    same_f32(tc, tr, "stats rtt");
    same_f32(lc, lr, "stats loss");
    same_u64(mc, mr, "stats mispredictions");
  } else if (op < 90) {
    g_op = "clear_history";
    BOTH(c_ref_prediction_clear_history(c), prediction_clear_history(r));
  } else if (op < 94) {
    g_op = "clear_old_frames";
    u32 f = rframe();
    BOTH(c_ref_prediction_clear_old_frames(c, f),
         prediction_clear_old_frames(r, f));
  } else if (op < 97) {
    g_op = "components";
    if (below(2)) {
      u32 m = rmask();
      BOTH(c_ref_prediction_enable_components(c, m),
           prediction_enable_components(r, m));
    } else {
      u32 k = below(20);
      f32 w = below(3) ? (f32)below(300) / 100.0f : rf();
      BOTH(c_ref_prediction_set_component_weight(c, k, w),
           prediction_set_component_weight(r, k, w));
    }
  } else if (op < 101) {
    g_op = "get_entity_state";
    static PredictionFrame sc, sr;
    memset(&sc, 0x5A, sizeof sc);
    memset(&sr, 0x5A, sizeof sr);
    BOTH(c_ref_prediction_get_entity_state(c, id, &sc),
         prediction_get_entity_state(r, id, &sr));
    /* Fields get_entity_state does not write keep the 0x5A filler, so
     * compare shallowly; the custom entries it copies are compared here. */
    same_frame(&sc, &sr, false, "entity state");
    if (sc.custom_data_count == sr.custom_data_count &&
        sc.custom_data_count <= MAX_STATE_COMPONENTS)
      same_custom(sc.custom_data, sr.custom_data, sc.custom_data_count,
                  "entity state custom");
  } else if (op < 105) {
    g_op = "entity_errors";
    f32 e[2][4] = {{7, 7, 7, 7}, {7, 7, 7, 7}};
    u32 m = below(16);
    BOTH(c_ref_prediction_get_entity_errors(
             c, id, m & 1 ? NULL : &e[0][0], m & 2 ? NULL : &e[0][1],
             m & 4 ? NULL : &e[0][2], m & 8 ? NULL : &e[0][3]),
         prediction_get_entity_errors(
             r, id, m & 1 ? NULL : &e[1][0], m & 2 ? NULL : &e[1][1],
             m & 4 ? NULL : &e[1][2], m & 8 ? NULL : &e[1][3]));
    for (int i = 0; i < 4; i++)
      same_f32(e[0][i], e[1][i], "entity errors");
    f32 ac, ar;
    BOTH(ac = c_ref_prediction_get_entity_accuracy(c, id),
         ar = prediction_get_entity_accuracy(r, id));
    same_f32(ac, ar, "entity accuracy");
  } else if (op < 110) {
    g_op = "get_frame";
    static PredictionFrame fc, fr;
    memset(&fc, 0x33, sizeof fc);
    memset(&fr, 0x33, sizeof fr);
    u32 f = rframe();
    bool bc, br;
    BOTH(bc = c_ref_prediction_get_frame(c, f, &fc),
         br = prediction_get_frame(r, f, &fr));
    same_u64(bc, br, "get_frame result");
    if (bc && br)
      same_frame(&fc, &fr, true, "get_frame frame");
    Vec3 pc, pr, vc, vr;
    BOTH(pc = c_ref_prediction_get_current_position(c),
         pr = prediction_get_current_position(r));
    BOTH(vc = c_ref_prediction_get_current_velocity(c),
         vr = prediction_get_current_velocity(r));
    same_vec3(pc, pr, "current position");
    same_vec3(vc, vr, "current velocity");
    same_u64(c_ref_prediction_was_mispredicted(c),
             prediction_was_mispredicted(r), "was_mispredicted");
    same_u64(c_ref_prediction_get_last_acknowledged_frame(c),
             prediction_get_last_acknowledged_frame(r), "last ack");
  } else if (op < 114) {
    g_op = "frames_to_resimulate";
    static PredictionFrame bc[70], br[70];
    u32 max = below(71);
    u32 nc, nr;
    BOTH(nc = c_ref_prediction_get_frames_to_resimulate(c, bc, max),
         nr = prediction_get_frames_to_resimulate(r, br, max));
    same_u64(nc, nr, "resimulate count");
    for (u32 i = 0; i < nc && i < nr; i++)
      same_frame(&bc[i], &br[i], true, "resimulate frame");
  } else {
    g_op = "null system";
    Vec3 p = rv();
    Vec3 oc, orr;
    BOTH(oc = c_ref_prediction_predict_position(NULL, id, p, p, p, 0.1f),
         orr = prediction_predict_position(NULL, id, p, p, p, 0.1f));
    same_vec3(oc, orr, "null predict_position");
    Quat q = rq(), qc, qr;
    BOTH(qc = c_ref_prediction_predict_rotation(NULL, id, q, p, 0.1f),
         qr = prediction_predict_rotation(NULL, id, q, p, 0.1f));
    same_quat(qc, qr, "null predict_rotation");
    BOTH(c_ref_prediction_destroy(NULL), prediction_destroy(NULL));
    same_u64(c_ref_prediction_get_entity_accuracy(NULL, id) == 0.0f,
             prediction_get_entity_accuracy(NULL, id) == 0.0f, "null acc");
  }
}

int main(void) {
  const u32 seeds = 120, steps = 2500;
  for (g_seed = 1; g_seed <= seeds; g_seed++) {
    g_rng = g_seed * 2654435761u + 3;
    g_next_frame = g_seed % 3 == 0 ? 0xFFFFFFF0u : below(1000);
    g_op = "create";
    BOTH(g_c = c_ref_prediction_create(), g_r = prediction_create());
    same_u64(g_c == NULL, g_r == NULL, "create");
    if (g_seed % 20 == 0) {
      /* Fill the entity table, so the "table full" paths run. */
      g_op = "fill entities";
      for (u32 i = 0; i < 1030; i++) {
        Vec3 z = {{0, 0, 0, 0}};
        BOTH(c_ref_prediction_predict_position(g_c, 1000 + i, z, z, z, 0.1f),
             prediction_predict_position(g_r, 1000 + i, z, z, z, 0.1f));
      }
    }
    compare_system(g_c, g_r);
    for (g_step = 0; g_step < steps; g_step++) {
      step();
      if (g_step % 32 == 0)
        compare_system(g_c, g_r);
    }
    g_op = "final";
    compare_system(g_c, g_r);
    BOTH(c_ref_prediction_destroy(g_c), prediction_destroy(g_r));
  }

  printf("net prediction parity: %u seeds x %u steps, %lu comparisons, "
         "%lu mismatches\n",
         seeds, steps, g_checks, g_fail);
  if (g_fail && !PARITY_REPORT_ONLY)
    return 1;
  return 0;
}
