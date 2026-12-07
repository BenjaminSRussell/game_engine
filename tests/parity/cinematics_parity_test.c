/*
 * cinematics_parity_test.c
 *
 * Runs the original C cinematics system (src/engine/gameplay/cinematics.c,
 * built with -ffp-contract=off and its exported names renamed to c_ref_*) and
 * the Rust port (libengine_rs, rust/engine_gameplay_cinematics) on the same
 * seeded sequence of operations.
 *
 * The sequence table and the playing sequence are process-wide state, so the
 * driver runs the two sides in two phases per seed: the C phase, then the Rust
 * phase, each from a shut-down state. After every operation it compares the
 * return values, the float results (by bit pattern), the output buffers and the
 * log lines (count and a hash of each format string).
 *
 * The operations include invalid ids, full tables, truncated names, zero
 * durations, unknown shot, trigger and action kinds, and buffers too small for
 * the description.
 *
 * The Vec3 and the structs below mirror the C layouts in cinematics.c. Vec3 is
 * a 16-byte union with a SIMD member, so its mirror is 16-byte aligned.
 */

#include "include/core/logger.h"

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifndef PARITY_REPORT_ONLY
#define PARITY_REPORT_ONLY 0
#endif

#define SEEDS 40
#define OPS 600
#define FNV_BASIS 1469598103934665603ull

/* ---- layout mirrors of cinematics.c ---- */
typedef struct __attribute__((aligned(16))) {
  float x, y, z, w;
} DVec3;

typedef struct {
  DVec3 position;
  DVec3 rotation;
  float fov;
  float duration;
  int kind;
  DVec3 target_position;
  DVec3 control_point;
  float speed;
  bool look_at_target;
} DShot;

typedef struct {
  uint32_t entity_id;
  DVec3 start_position;
  DVec3 end_position;
  DVec3 start_rotation;
  DVec3 end_rotation;
  char animation[64];
  float start_time;
  float duration;
  bool is_active;
} DActor;

typedef struct {
  int kind;
  float trigger_time;
  DVec3 trigger_position;
  uint32_t trigger_event;
  char condition[128];
  bool triggered;
} DTrigger;

typedef struct {
  int kind;
  float execution_time;
  uint32_t target_id;
  DVec3 vector_data;
  float float_data;
  char string_data[256];
  bool executed;
} DAction;

/* ---- the original C implementation (exported names renamed by the build) ---- */
bool c_ref_cinematic_init(void);
void c_ref_cinematic_shutdown(void);
uint32_t c_ref_cinematic_create_sequence(const char *name);
bool c_ref_cinematic_add_shot(uint32_t sequence_id, const DShot *shot);
bool c_ref_cinematic_add_actor(uint32_t sequence_id, uint32_t entity_id,
                               const DVec3 *start_pos, const DVec3 *end_pos,
                               const char *animation, float duration);
bool c_ref_cinematic_add_trigger(uint32_t sequence_id, int type, float trigger_time,
                                 const DVec3 *position);
bool c_ref_cinematic_add_action(uint32_t sequence_id, int type, float execution_time,
                                uint32_t target_id);
bool c_ref_cinematic_play_sequence(uint32_t sequence_id);
void c_ref_cinematic_stop_sequence(void);
bool c_ref_cinematic_is_playing(void);
void c_ref_cinematic_update(float delta_time);
void c_ref_cinematic_update_actor(DActor *actor, float delta_time);
void c_ref_cinematic_check_trigger(DTrigger *trigger);
void c_ref_cinematic_execute_action(DAction *action);
bool c_ref_cinematic_skip_sequence(void);
void c_ref_cinematic_set_skippable(uint32_t sequence_id, bool skippable);
uint32_t c_ref_cinematic_find_sequence(const char *name);
void c_ref_cinematic_get_current_camera(DVec3 *out_position, DVec3 *out_rotation,
                                        float *out_fov);
float c_ref_cinematic_get_progress(void);
void c_ref_cinematic_get_info(char *out_info, uint32_t max_length);

/* ---- the Rust port (rust/engine_gameplay_cinematics) ---- */
bool cinematic_init(void);
void cinematic_shutdown(void);
uint32_t cinematic_create_sequence(const char *name);
bool cinematic_add_shot(uint32_t sequence_id, const DShot *shot);
bool cinematic_add_actor(uint32_t sequence_id, uint32_t entity_id, const DVec3 *start_pos,
                         const DVec3 *end_pos, const char *animation, float duration);
bool cinematic_add_trigger(uint32_t sequence_id, int type, float trigger_time,
                           const DVec3 *position);
bool cinematic_add_action(uint32_t sequence_id, int type, float execution_time,
                          uint32_t target_id);
bool cinematic_play_sequence(uint32_t sequence_id);
void cinematic_stop_sequence(void);
bool cinematic_is_playing(void);
void cinematic_update(float delta_time);
void cinematic_update_actor(DActor *actor, float delta_time);
void cinematic_check_trigger(DTrigger *trigger);
void cinematic_execute_action(DAction *action);
bool cinematic_skip_sequence(void);
void cinematic_set_skippable(uint32_t sequence_id, bool skippable);
uint32_t cinematic_find_sequence(const char *name);
void cinematic_get_current_camera(DVec3 *out_position, DVec3 *out_rotation, float *out_fov);
float cinematic_get_progress(void);
void cinematic_get_info(char *out_info, uint32_t max_length);

/* One side of the comparison, so both run the same driver code. */
typedef struct {
  bool (*init)(void);
  void (*shutdown)(void);
  uint32_t (*create)(const char *);
  bool (*add_shot)(uint32_t, const DShot *);
  bool (*add_actor)(uint32_t, uint32_t, const DVec3 *, const DVec3 *, const char *, float);
  bool (*add_trigger)(uint32_t, int, float, const DVec3 *);
  bool (*add_action)(uint32_t, int, float, uint32_t);
  bool (*play)(uint32_t);
  void (*stop)(void);
  bool (*is_playing)(void);
  void (*update)(float);
  void (*update_actor)(DActor *, float);
  void (*check_trigger)(DTrigger *);
  void (*execute_action)(DAction *);
  bool (*skip)(void);
  void (*set_skippable)(uint32_t, bool);
  uint32_t (*find)(const char *);
  void (*camera)(DVec3 *, DVec3 *, float *);
  float (*progress)(void);
  void (*info)(char *, uint32_t);
} CineApi;

static const CineApi C_API = {
    c_ref_cinematic_init,
    c_ref_cinematic_shutdown,
    c_ref_cinematic_create_sequence,
    c_ref_cinematic_add_shot,
    c_ref_cinematic_add_actor,
    c_ref_cinematic_add_trigger,
    c_ref_cinematic_add_action,
    c_ref_cinematic_play_sequence,
    c_ref_cinematic_stop_sequence,
    c_ref_cinematic_is_playing,
    c_ref_cinematic_update,
    c_ref_cinematic_update_actor,
    c_ref_cinematic_check_trigger,
    c_ref_cinematic_execute_action,
    c_ref_cinematic_skip_sequence,
    c_ref_cinematic_set_skippable,
    c_ref_cinematic_find_sequence,
    c_ref_cinematic_get_current_camera,
    c_ref_cinematic_get_progress,
    c_ref_cinematic_get_info,
};

static const CineApi RUST_API = {
    cinematic_init,
    cinematic_shutdown,
    cinematic_create_sequence,
    cinematic_add_shot,
    cinematic_add_actor,
    cinematic_add_trigger,
    cinematic_add_action,
    cinematic_play_sequence,
    cinematic_stop_sequence,
    cinematic_is_playing,
    cinematic_update,
    cinematic_update_actor,
    cinematic_check_trigger,
    cinematic_execute_action,
    cinematic_skip_sequence,
    cinematic_set_skippable,
    cinematic_find_sequence,
    cinematic_get_current_camera,
    cinematic_get_progress,
    cinematic_get_info,
};

/* ---- logging: the count and a hash of each line's level and format ---- */
static uint32_t g_log_count;
static uint64_t g_log_hash;

static uint64_t fnv(uint64_t h, const void *data, size_t n) {
  const unsigned char *p = data;
  for (size_t i = 0; i < n; i++) {
    h ^= p[i];
    h *= 1099511628211ull;
  }
  return h;
}

void unified_logger_log(LogLevel level, LogCategory category, const char *file,
                        int line, const char *function, const char *format,
                        ...) {
  (void)file;
  (void)line;
  (void)function;
  int fields[2] = {(int)level, (int)category};
  g_log_hash = fnv(g_log_hash, fields, sizeof fields);
  g_log_hash = fnv(g_log_hash, format, strlen(format) + 1);
  g_log_count++;
}

/* ---- per-operation result hash ---- */
static uint64_t g_res;
static uint64_t g_last;

static void mix(uint64_t v) {
  g_last = v;
  g_res = fnv(g_res, &v, sizeof v);
}

static void mix_bytes(const void *p, size_t n) {
  mix((uint64_t)n);
  g_res = fnv(g_res, p, n);
}

static void mix_f(float f) {
  uint32_t bits;
  memcpy(&bits, &f, sizeof bits);
  mix(bits);
}

static void mix_vec(const DVec3 *v) {
  mix_f(v->x);
  mix_f(v->y);
  mix_f(v->z);
}

/* ---- seeded operation stream: draws never depend on results ---- */
static uint64_t g_rng;

static uint32_t rnd(void) {
  g_rng ^= g_rng << 13;
  g_rng ^= g_rng >> 7;
  g_rng ^= g_rng << 17;
  return (uint32_t)(g_rng >> 16);
}

/* A value in [0, span) with two decimals, from one draw. */
static float rnd_f(float span) { return (float)(rnd() % 10000) / 10000.0f * span; }

static void rnd_vec(DVec3 *v) {
  v->x = rnd_f(20.0f) - 10.0f;
  v->y = rnd_f(20.0f) - 10.0f;
  v->z = rnd_f(20.0f) - 10.0f;
  v->w = 0.0f;
}

/* ---- name pools: short, empty, NULL, long (truncated) ---- */
static const char *const SEQ_NAMES[] = {"intro", "chase", "finale", NULL};
static const char *const LONG_NAME =
    "cinematic_sequence_name_that_is_far_longer_than_sixty_three_bytes_xxxxxxxxxxxxx";
static const char *const ANIMS[] = {"idle", "walk", "run_fast", NULL};
static const char *const LONG_ANIM =
    "animation_clip_name_that_exceeds_the_sixty_four_byte_field_for_actors_xxxxxxxxxxxx";

/* ---- buffers ---- */
static char g_buf[256];

/* ---- one phase: a whole seed on one side ---- */
typedef struct {
  uint64_t result;
  uint64_t logs;
  uint64_t log_hash;
  uint32_t kind;
  uint64_t last;
} Rec;

static Rec g_recs[2][OPS];

static void run_phase(const CineApi *api, uint32_t seed, Rec *recs) {
  api->shutdown();
  api->init();
  g_rng = (uint64_t)seed * 0x9E3779B97F4A7C15ull + 7;

  for (int op = 0; op < OPS; op++) {
    g_res = FNV_BASIS;
    g_log_count = 0;
    g_log_hash = FNV_BASIS;
    g_last = 0;

    uint32_t kind = rnd() % 100;
    if (kind < 5) { /* create */
      uint32_t r = rnd();
      const char *name = (r % 9 == 0) ? LONG_NAME : SEQ_NAMES[r % 4];
      mix(api->create(name));
    } else if (kind < 14) { /* add shot */
      DShot shot;
      memset(&shot, 0, sizeof shot);
      rnd_vec(&shot.position);
      rnd_vec(&shot.rotation);
      rnd_vec(&shot.target_position);
      rnd_vec(&shot.control_point);
      shot.fov = 30.0f + rnd_f(60.0f);
      shot.duration = (rnd() % 6 == 0) ? 0.0f : 0.25f + rnd_f(2.5f);
      shot.kind = (int)(rnd() % 8);
      shot.speed = rnd_f(4.0f);
      shot.look_at_target = (rnd() & 1) != 0;
      uint32_t id = rnd() % 5;
      mix(api->add_shot(id, &shot));
    } else if (kind < 20) { /* add actor */
      uint32_t id = rnd() % 5;
      uint32_t entity = rnd() % 40;
      DVec3 start, end;
      rnd_vec(&start);
      rnd_vec(&end);
      uint32_t r = rnd();
      const DVec3 *sp = (r % 6 == 0) ? NULL : &start;
      const DVec3 *ep = (r % 7 == 0) ? NULL : &end;
      const char *anim = (r % 8 == 0) ? LONG_ANIM : ANIMS[r % 4];
      float duration = (rnd() % 5 == 0) ? 0.0f : 0.5f + rnd_f(3.0f);
      mix(api->add_actor(id, entity, sp, ep, anim, duration));
    } else if (kind < 25) { /* add trigger */
      uint32_t id = rnd() % 5;
      int type = (int)(rnd() % 6);
      float when = rnd_f(4.0f);
      DVec3 pos;
      rnd_vec(&pos);
      const DVec3 *pp = (rnd() % 3 == 0) ? NULL : &pos;
      mix(api->add_trigger(id, type, when, pp));
    } else if (kind < 30) { /* add action */
      uint32_t id = rnd() % 5;
      int type = (int)(rnd() % 9);
      float when = rnd_f(4.0f);
      uint32_t target = rnd() % 40;
      mix(api->add_action(id, type, when, target));
    } else if (kind < 42) { /* play */
      mix(api->play(rnd() % 5));
    } else if (kind < 46) { /* stop */
      api->stop();
      mix(1);
    } else if (kind < 48) { /* is playing */
      mix(api->is_playing());
    } else if (kind < 60) { /* update */
      float delta = (rnd() % 8 == 0) ? 0.0f : rnd_f(1.5f);
      api->update(delta);
      mix(1);
    } else if (kind < 62) { /* update one actor, when a sequence plays */
      if (api->is_playing()) {
        DActor actor;
        memset(&actor, 0, sizeof actor);
        rnd_vec(&actor.start_position);
        rnd_vec(&actor.end_position);
        actor.start_time = rnd_f(2.0f);
        actor.duration = 0.25f + rnd_f(2.0f);
        actor.is_active = (rnd() & 1) != 0;
        api->update_actor(&actor, rnd_f(0.5f));
        mix(actor.is_active);
        mix_f(actor.start_time);
      } else {
        mix(0xFFFF);
      }
    } else if (kind < 64) { /* check one trigger, when a sequence plays */
      if (api->is_playing()) {
        DTrigger trig;
        memset(&trig, 0, sizeof trig);
        trig.kind = (int)(rnd() % 6);
        trig.trigger_time = rnd_f(3.0f);
        api->check_trigger(&trig);
        mix(trig.triggered);
      } else {
        mix(0xFFFF);
      }
    } else if (kind < 66) { /* execute one action, when a sequence plays */
      if (api->is_playing()) {
        DAction act;
        memset(&act, 0, sizeof act);
        act.kind = (int)(rnd() % 9);
        act.execution_time = rnd_f(3.0f);
        act.float_data = rnd_f(1.0f);
        rnd_vec(&act.vector_data);
        api->execute_action(&act);
        mix(act.executed);
      } else {
        mix(0xFFFF);
      }
    } else if (kind < 68) { /* skip */
      mix(api->skip());
    } else if (kind < 70) { /* set skippable */
      uint32_t id = rnd() % 5;
      mix(1);
      api->set_skippable(id, (rnd() & 1) != 0);
    } else if (kind < 72) { /* find */
      uint32_t r = rnd();
      const char *name = (r % 9 == 0) ? LONG_NAME : SEQ_NAMES[r % 4];
      mix(api->find(name));
    } else if (kind < 76) { /* camera */
      DVec3 pos = {-7.0f, -7.0f, -7.0f, 0.0f};
      DVec3 rot = {-7.0f, -7.0f, -7.0f, 0.0f};
      float fov = -7.0f;
      api->camera(&pos, &rot, &fov);
      mix_vec(&pos);
      mix_vec(&rot);
      mix_f(fov);
    } else if (kind < 80) { /* progress */
      mix_f(api->progress());
    } else if (kind < 88) { /* description into a buffer of varying size */
      uint32_t len = rnd() % 130;
      memset(g_buf, 0xAA, sizeof g_buf);
      api->info(g_buf, len);
      mix_bytes(g_buf, sizeof g_buf);
    } else if (kind < 92) { /* shut down and start again */
      api->shutdown();
      api->init();
      mix(1);
    } else { /* create again, in case the table was cleared */
      uint32_t r = rnd();
      mix(api->create(SEQ_NAMES[r % 4]));
    }

    recs[op].result = g_res;
    recs[op].logs = g_log_count;
    recs[op].log_hash = g_log_hash;
    recs[op].kind = kind;
    recs[op].last = g_last;
  }
}

static uint64_t g_checks;
static uint64_t g_fail;

static void check(bool ok, uint32_t seed, int op, const char *what, uint64_t c,
                  uint64_t r) {
  g_checks++;
  if (ok)
    return;
  g_fail++;
  if (g_fail <= 20)
    printf("DIVERGE seed %u op %d: %s (c=%llx rust=%llx)\n", seed, op, what,
           (unsigned long long)c, (unsigned long long)r);
}

int main(void) {
  for (uint32_t seed = 1; seed <= SEEDS; seed++) {
    run_phase(&C_API, seed, g_recs[0]);
    run_phase(&RUST_API, seed, g_recs[1]);
    for (int op = 0; op < OPS; op++) {
      Rec *c = &g_recs[0][op];
      Rec *r = &g_recs[1][op];
      if (c->result != r->result && g_fail < 20)
        printf("  kind %u: C last=%llx, Rust last=%llx\n", c->kind,
               (unsigned long long)c->last, (unsigned long long)r->last);
      check(c->result == r->result, seed, op, "results", c->result, r->result);
      check(c->logs == r->logs, seed, op, "log line count", c->logs, r->logs);
      check(c->log_hash == r->log_hash, seed, op, "log text", c->log_hash, r->log_hash);
    }
  }

  printf("cinematics parity: %llu checks, %llu mismatches (%d seeds x %d ops)\n",
         (unsigned long long)g_checks, (unsigned long long)g_fail, SEEDS, OPS);
  if (PARITY_REPORT_ONLY)
    return 0;
  return g_fail == 0 ? 0 : 1;
}
