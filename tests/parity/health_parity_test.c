/*
 * health_parity_test.c
 *
 * Runs the original C health components (src/engine/gameplay/combat/
 * health.c, built with -ffp-contract=off and its exported names renamed to
 * c_ref_*) and the Rust port (libengine_rs, rust/engine_gameplay_health)
 * side by side. Seeded random operation sequences run on both sides with
 * identical arguments. Each side keeps its own components in slots, and a
 * slot can be NULL, so the NULL paths are exercised too.
 *
 * After every op the driver compares every return value, every float output
 * (bit for bit, NaN equals NaN), the component fields, and the log lines
 * (level, category and text).
 */

#include "ecs/components/health.h"
#include "ecs/ecs.h"
#include "include/core/logger.h"

#include <math.h>
#include <stdarg.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifndef PARITY_REPORT_ONLY
#define PARITY_REPORT_ONLY 0
#endif

/* ---- the original C implementation (exported names renamed by the build) ---- */
bool c_ref_health_system_init(World *);
void c_ref_health_system_shutdown(void);
HealthComponent *c_ref_health_create_component(f32);
void c_ref_health_destroy_component(HealthComponent *);
bool c_ref_health_apply_damage(HealthComponent *, f32);
bool c_ref_health_apply_healing(HealthComponent *, f32);
void c_ref_health_update(HealthComponent *, f32);
f32 c_ref_health_get_percentage(const HealthComponent *);
bool c_ref_health_is_alive(const HealthComponent *);
bool c_ref_health_is_at_full_health(const HealthComponent *);
void c_ref_health_revive(HealthComponent *);

/* ---- the Rust port (libengine_rs) ---- */
bool health_system_init(World *);
void health_system_shutdown(void);
HealthComponent *health_create_component(f32);
void health_destroy_component(HealthComponent *);
bool health_apply_damage(HealthComponent *, f32);
bool health_apply_healing(HealthComponent *, f32);
void health_update(HealthComponent *, f32);
f32 health_get_percentage(const HealthComponent *);
bool health_is_alive(const HealthComponent *);
bool health_is_at_full_health(const HealthComponent *);
void health_revive(HealthComponent *);

/* ---- the C engine's logger, recorded per side ---- */

typedef struct {
  uint64_t logs;
  uint64_t log_hash;
} Record;

static Record g_rec[2];
static int g_side = 0;

static uint64_t fnv(uint64_t h, const void *p, size_t n) {
  const unsigned char *b = (const unsigned char *)p;
  if (h == 0)
    h = 1469598103934665603ull;
  for (size_t i = 0; i < n; i++) {
    h ^= b[i];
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
  Record *rec = &g_rec[g_side];
  int fields[2] = {(int)level, (int)category};
  rec->log_hash = fnv(rec->log_hash, fields, sizeof fields);
  rec->log_hash = fnv(rec->log_hash, format, strlen(format) + 1);
  rec->logs++;
}

/* ---- failure reporting and comparisons ---- */

static unsigned long g_checks, g_fail;
static uint32_t g_seed, g_step;
static const char *g_op = "";

static void check(bool ok, const char *what) {
  g_checks++;
  if (!ok) {
    g_fail++;
    if (g_fail <= 20)
      fprintf(stderr, "MISMATCH seed %u step %u op %s: %s\n", g_seed, g_step,
              g_op, what);
  }
}

static bool same_f(float a, float b) {
  if (isnan(a) && isnan(b))
    return true;
  return memcmp(&a, &b, sizeof a) == 0;
}

static bool same_hc(const HealthComponent *a, const HealthComponent *b) {
  return same_f(a->health, b->health) && same_f(a->max_health, b->max_health) &&
         same_f(a->regeneration_rate, b->regeneration_rate) &&
         same_f(a->last_damage_time, b->last_damage_time) &&
         a->is_alive == b->is_alive;
}

/* ---- the two sides ---- */

#define MAX_SLOTS 16

typedef struct {
  HealthComponent *slot[MAX_SLOTS];
} Side;

typedef struct {
  bool (*init)(World *);
  void (*shutdown)(void);
  HealthComponent *(*create)(f32);
  void (*destroy)(HealthComponent *);
  bool (*damage)(HealthComponent *, f32);
  bool (*heal)(HealthComponent *, f32);
  void (*update)(HealthComponent *, f32);
  f32 (*pct)(const HealthComponent *);
  bool (*alive)(const HealthComponent *);
  bool (*full)(const HealthComponent *);
  void (*revive)(HealthComponent *);
} Api;

static const Api c_api = {
    c_ref_health_system_init,
    c_ref_health_system_shutdown,
    c_ref_health_create_component,
    c_ref_health_destroy_component,
    c_ref_health_apply_damage,
    c_ref_health_apply_healing,
    c_ref_health_update,
    c_ref_health_get_percentage,
    c_ref_health_is_alive,
    c_ref_health_is_at_full_health,
    c_ref_health_revive,
};

static const Api r_api = {
    health_system_init,
    health_system_shutdown,
    health_create_component,
    health_destroy_component,
    health_apply_damage,
    health_apply_healing,
    health_update,
    health_get_percentage,
    health_is_alive,
    health_is_at_full_health,
    health_revive,
};

static const Api *g_api[2] = {&c_api, &r_api};
static Side g_st[2];
static World *g_world_token;
static uint32_t g_rng = 1;

static uint32_t rnd(void) {
  g_rng ^= g_rng << 13;
  g_rng ^= g_rng >> 17;
  g_rng ^= g_rng << 5;
  return g_rng;
}

static uint32_t below(uint32_t n) { return n ? rnd() % n : 0; }

static float rnd_float(float lo, float hi) {
  return lo + (hi - lo) * ((float)(rnd() % 100000) / 100000.0f);
}

/* Amounts: mostly ordinary, sometimes zero, negative, NaN or huge. */
static float rnd_amount(void) {
  switch (below(12)) {
  case 0:
    return 0.0f;
  case 1:
    return -3.5f;
  case 2:
    return NAN;
  case 3:
    return 1.0e9f;
  default:
    return rnd_float(0.0f, 25.0f);
  }
}

/* Time steps: mostly ordinary, sometimes zero, negative or NaN. */
static float rnd_dt(void) {
  switch (below(10)) {
  case 0:
    return 0.0f;
  case 1:
    return -0.5f;
  case 2:
    return NAN;
  default:
    return rnd_float(0.0f, 2.0f);
  }
}

typedef enum {
  OP_INIT,
  OP_CREATE,
  OP_DESTROY,
  OP_DAMAGE,
  OP_HEAL,
  OP_UPDATE,
  OP_QUERY,
  OP_REVIVE,
  OP_SET_FIELDS,
  OP_SHUTDOWN
} OpKind;

typedef struct {
  OpKind kind;
  uint32_t slot;
  uint32_t sub;
  bool flag;
  f32 a;     /* amount, max health, time step or field value */
  f32 b;     /* second field value */
} Op;

typedef struct {
  bool b;
  f32 f;
  bool has_hc;
  HealthComponent hc;
} Out;

static Op gen_op(void) {
  Op o;
  memset(&o, 0, sizeof o);
  switch (below(40)) {
  case 0:
    o.kind = OP_INIT;
    o.sub = below(3); /* 0: a world, 1: NULL, 2: a world again */
    break;
  case 1:
  case 2:
  case 3:
  case 4:
    o.kind = OP_CREATE;
    o.slot = below(MAX_SLOTS);
    o.a = rnd_float(-5.0f, 40.0f);
    break;
  case 5:
    o.kind = OP_DESTROY;
    o.slot = below(MAX_SLOTS);
    break;
  case 6:
  case 7:
  case 8:
  case 9:
  case 10:
    o.kind = OP_DAMAGE;
    o.slot = below(MAX_SLOTS);
    o.a = rnd_amount();
    break;
  case 11:
  case 12:
  case 13:
  case 14:
    o.kind = OP_HEAL;
    o.slot = below(MAX_SLOTS);
    o.a = rnd_amount();
    break;
  case 15:
  case 16:
  case 17:
  case 18:
  case 19:
    o.kind = OP_UPDATE;
    o.slot = below(MAX_SLOTS);
    o.a = rnd_dt();
    break;
  case 20:
  case 21:
  case 22:
  case 23:
  case 24:
  case 25:
    o.kind = OP_QUERY;
    o.slot = below(MAX_SLOTS);
    o.sub = below(3); /* 0: percentage, 1: alive, 2: full */
    break;
  case 26:
  case 27:
    o.kind = OP_REVIVE;
    o.slot = below(MAX_SLOTS);
    break;
  case 28:
  case 29:
  case 30:
  case 31:
    /* Writes the fields directly, to reach boundary states. */
    o.kind = OP_SET_FIELDS;
    o.slot = below(MAX_SLOTS);
    o.sub = below(4); /* 0: health, 1: regeneration, 2: alive, 3: max */
    o.a = rnd_float(-2.0f, 30.0f);
    o.b = rnd_float(0.0f, 5.0f);
    o.flag = below(2) != 0;
    break;
  default:
    o.kind = OP_SHUTDOWN;
    break;
  }
  return o;
}

static const char *op_name(OpKind k) {
  switch (k) {
  case OP_INIT:
    return "system init";
  case OP_CREATE:
    return "create";
  case OP_DESTROY:
    return "destroy";
  case OP_DAMAGE:
    return "apply damage";
  case OP_HEAL:
    return "apply healing";
  case OP_UPDATE:
    return "update";
  case OP_QUERY:
    return "query";
  case OP_REVIVE:
    return "revive";
  case OP_SET_FIELDS:
    return "set fields";
  case OP_SHUTDOWN:
    return "system shutdown";
  }
  return "?";
}

/* Runs `o` on side `s`, filling `out` with everything it produced. */
static void do_op(int s, const Op *o, Out *out) {
  const Api *A = g_api[s];
  Side *S = &g_st[s];
  memset(out, 0, sizeof *out);

  switch (o->kind) {
  case OP_INIT:
    out->b = A->init(o->sub == 1 ? NULL : g_world_token);
    break;
  case OP_CREATE:
    if (S->slot[o->slot])
      A->destroy(S->slot[o->slot]);
    S->slot[o->slot] = A->create(o->a);
    if (S->slot[o->slot]) {
      out->has_hc = true;
      out->hc = *S->slot[o->slot];
    }
    break;
  case OP_DESTROY:
    A->destroy(S->slot[o->slot]);
    S->slot[o->slot] = NULL;
    break;
  case OP_DAMAGE:
    out->b = A->damage(S->slot[o->slot], o->a);
    break;
  case OP_HEAL:
    out->b = A->heal(S->slot[o->slot], o->a);
    break;
  case OP_UPDATE:
    A->update(S->slot[o->slot], o->a);
    break;
  case OP_QUERY:
    if (o->sub == 0)
      out->f = A->pct(S->slot[o->slot]);
    else if (o->sub == 1)
      out->b = A->alive(S->slot[o->slot]);
    else
      out->b = A->full(S->slot[o->slot]);
    break;
  case OP_REVIVE:
    A->revive(S->slot[o->slot]);
    break;
  case OP_SET_FIELDS: {
    HealthComponent *h = S->slot[o->slot];
    if (h) {
      if (o->sub == 0)
        h->health = o->a;
      else if (o->sub == 1)
        h->regeneration_rate = o->b;
      else if (o->sub == 2)
        h->is_alive = o->flag;
      else
        h->max_health = o->a;
    }
    break;
  }
  case OP_SHUTDOWN:
    A->shutdown();
    break;
  }

  /* The component state after the op, when there is one. */
  if (S->slot[o->slot < MAX_SLOTS ? o->slot : 0] && !out->has_hc) {
    out->has_hc = true;
    out->hc = *S->slot[o->slot];
  }
}

static void compare_out(const Out *a, const Out *b) {
  check(a->b == b->b, "bool result");
  check(same_f(a->f, b->f), "float result");
  check(a->has_hc == b->has_hc, "component presence");
  check(!a->has_hc || same_hc(&a->hc, &b->hc), "component fields");
}

static void compare_log(void) {
  check(g_rec[0].logs == g_rec[1].logs, "log line count");
  check(g_rec[0].log_hash == g_rec[1].log_hash, "log text");
}

static void run_seed(uint32_t seed, uint32_t steps) {
  g_seed = seed;
  g_rng = seed * 2654435761u + 1;
  memset(g_rec, 0, sizeof g_rec);
  memset(g_st, 0, sizeof g_st);

  for (g_step = 0; g_step < steps; g_step++) {
    Op o = gen_op();
    g_op = op_name(o.kind);
    Out out[2];
    for (int s = 0; s < 2; s++) {
      g_side = s;
      do_op(s, &o, &out[s]);
    }
    g_side = 0;
    compare_out(&out[0], &out[1]);
    compare_log();
  }

  for (int s = 0; s < 2; s++) {
    for (int i = 0; i < MAX_SLOTS; i++) {
      if (g_st[s].slot[i])
        g_api[s]->destroy(g_st[s].slot[i]);
      g_st[s].slot[i] = NULL;
    }
    g_api[s]->shutdown();
  }
}

int main(void) {
  static char world_storage[64];
  g_world_token = (World *)world_storage;
  const uint32_t seeds = 60;
  const uint32_t steps = 1500;
  for (uint32_t seed = 1; seed <= seeds; seed++)
    run_seed(seed, steps);

  printf("health parity: %lu checks, %lu mismatches (%u seeds x %u steps)\n",
         g_checks, g_fail, seeds, steps);
  if (PARITY_REPORT_ONLY)
    return 0;
  return g_fail == 0 ? 0 : 1;
}
