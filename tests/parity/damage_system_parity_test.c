/*
 * damage_system_parity_test.c
 *
 * Runs the original C damage queue (src/engine/gameplay/combat/
 * damage_system.c, built with -ffp-contract=off and its exported names renamed
 * to c_ref_*) and the Rust port (libengine_rs, rust/engine_gameplay_damage)
 * side by side. Each side has its own ECS world, built from the same
 * components and entities, and seeded random operation sequences run on both
 * sides with identical arguments.
 *
 * After every op the driver compares every return value, every float output
 * (bit for bit, NaN equals NaN), the damage event fields, the health
 * components of every entity, entity validity, and the log lines (level,
 * category and text).
 */

#include "ecs/components/health.h"
#include "ecs/components/transform.h"
#include "ecs/ecs.h"
#include "gameplay/combat/damage.h"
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

/* Component ids the C source uses (see ecs/component_ids.h). The source's
 * RESISTANCE_COMPONENT_ID is 50 (its #ifndef fallback), so the world registers
 * components 0..50 in order and the resistance lives at id 50. */
#define TRANSFORM_ID 0u
#define HEALTH_ID 3u
#define RESISTANCE_ID 50u
#define COMPONENT_COUNT 51u
#define HEAL_FLAG (1u << 8)

/* ---- the original C implementation (exported names renamed by the build) ---- */
void c_ref_damage_system_init(u32 max_events_per_frame);
void c_ref_damage_system_shutdown(void);
DamageEvent *c_ref_damage_event_create(Entity source, Entity target, f32 amount,
                                       DamageType type);
void c_ref_damage_event_emit_simple(Entity source, Entity target, f32 amount);
void c_ref_damage_system_process_events(World *world, f64 delta_time);
void c_ref_damage_system_clear_events(void);
f32 c_ref_damage_calculate_final(const DamageEvent *event,
                                 const ResistanceComponent *resistance,
                                 f32 *out_blocked_amount);
const char *c_ref_damage_type_to_string(DamageType type);
bool c_ref_damage_can_crit(DamageType type);

/* The Rust port (libengine_rs) exports these names; damage.h declares them. */

/* ---- the C engine's logger, recorded per side ---- */

typedef struct {
  uint64_t logs;
  uint64_t log_hash;
} Record;

static Record g_rec[2];
static int g_cur = 0;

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
  Record *rec = &g_rec[g_cur];
  int fields[2] = {(int)level, (int)category};
  rec->log_hash = fnv(rec->log_hash, fields, sizeof fields);
  rec->log_hash = fnv(rec->log_hash, format, strlen(format) + 1);
  rec->logs++;
}

/* ---- random numbers (deterministic per seed) ---- */

static uint64_t g_rng;

static uint32_t rnd(uint32_t n) {
  g_rng ^= g_rng << 13;
  g_rng ^= g_rng >> 7;
  g_rng ^= g_rng << 17;
  return n ? (uint32_t)(g_rng % n) : 0;
}

static f32 rand_f(void) {
  static const f32 specials[] = {0.0f, -0.0f, 1.0f,  -1.0f, 2.5f,
                                 1e30f, NAN,   INFINITY, 0.25f, 3.0f};
  if (rnd(4) == 0)
    return specials[rnd(10)];
  return (f32)rnd(20000) / 100.0f - 50.0f;
}

static f64 rand_delta(void) {
  if (rnd(8) == 0)
    return NAN;
  return (f64)rnd(1000) / 10.0;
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

static bool same_d(double a, double b) {
  if (isnan(a) && isnan(b))
    return true;
  return memcmp(&a, &b, sizeof a) == 0;
}

static bool same_entity(Entity a, Entity b) {
  return memcmp(&a, &b, sizeof a) == 0;
}

static bool same_vec(Vec3 a, Vec3 b) {
  return same_f(a.x, b.x) && same_f(a.y, b.y) && same_f(a.z, b.z);
}

static bool same_event(const DamageEvent *a, const DamageEvent *b) {
  return same_entity(a->source, b->source) && same_entity(a->target, b->target) &&
         same_f(a->base_amount, b->base_amount) &&
         same_f(a->final_amount, b->final_amount) &&
         a->type == b->type && a->flags == b->flags &&
         same_vec(a->contact_point, b->contact_point) &&
         same_vec(a->direction, b->direction) &&
         same_f(a->knockback_force, b->knockback_force) &&
         same_d(a->timestamp, b->timestamp) && a->user_data == b->user_data;
}

static bool same_hc(const HealthComponent *a, const HealthComponent *b) {
  return same_f(a->health, b->health) && same_f(a->max_health, b->max_health) &&
         same_f(a->regeneration_rate, b->regeneration_rate) &&
         same_f(a->last_damage_time, b->last_damage_time) &&
         a->is_alive == b->is_alive;
}

/* ---- the two sides ---- */

#define MAX_ENTS 12

typedef struct {
  World *world;
  Entity ent[MAX_ENTS];
  bool made[MAX_ENTS];
} Side;

static Side g_side[2];

typedef struct {
  void (*init)(u32);
  void (*shutdown)(void);
  DamageEvent *(*create)(Entity, Entity, f32, DamageType);
  void (*emit_simple)(Entity, Entity, f32);
  void (*process)(World *, f64);
  void (*clear)(void);
  f32 (*calc)(const DamageEvent *, const ResistanceComponent *, f32 *);
  const char *(*type_name)(DamageType);
  bool (*crit)(DamageType);
} Api;

static const Api C_API = {
    c_ref_damage_system_init,       c_ref_damage_system_shutdown,
    c_ref_damage_event_create,      c_ref_damage_event_emit_simple,
    c_ref_damage_system_process_events, c_ref_damage_system_clear_events,
    c_ref_damage_calculate_final,   c_ref_damage_type_to_string,
    c_ref_damage_can_crit,
};

static const Api R_API = {
    damage_system_init,       damage_system_shutdown,
    damage_event_create,      damage_event_emit_simple,
    damage_system_process_events, damage_system_clear_events,
    damage_calculate_final,   damage_type_to_string,
    damage_can_crit,
};

static const Api *g_api[2] = {&C_API, &R_API};

typedef enum {
  OP_INIT,
  OP_SHUTDOWN,
  OP_SPAWN,
  OP_CREATE,
  OP_EMIT_SIMPLE,
  OP_PROCESS,
  OP_CLEAR,
  OP_CALC,
  OP_TYPE_NAME,
  OP_CRIT,
  OP_COUNT
} OpKind;

static const char *op_name(OpKind k) {
  static const char *names[] = {"init",    "shutdown", "spawn",  "create",
                                "emit",    "process",  "clear",  "calc",
                                "typename", "crit"};
  return names[k];
}

typedef struct {
  OpKind kind;
  u32 max;
  u32 spawn_index;
  bool spawn_res, spawn_transform;
  HealthComponent hc;
  ResistanceComponent rc;
  TransformComponent tc;
  u32 src, tgt;
  bool tgt_gen0;
  f32 amount;
  DamageType type;
  bool heal;
  f64 delta;
  DamageEvent calc_ev;
  bool calc_res;
} Op;

typedef struct {
  bool null_ret;
  f32 fval, blocked;
  bool bval;
  char str[32];
  DamageEvent ev;
} Out;

static Op gen_op(void) {
  Op o;
  memset(&o, 0, sizeof o);
  uint32_t r = rnd(100);
  if (r < 8)
    o.kind = OP_INIT;
  else if (r < 10)
    o.kind = OP_SHUTDOWN;
  else if (r < 20)
    o.kind = OP_SPAWN;
  else if (r < 45)
    o.kind = OP_CREATE;
  else if (r < 52)
    o.kind = OP_EMIT_SIMPLE;
  else if (r < 72)
    o.kind = OP_PROCESS;
  else if (r < 76)
    o.kind = OP_CLEAR;
  else if (r < 86)
    o.kind = OP_CALC;
  else if (r < 93)
    o.kind = OP_TYPE_NAME;
  else
    o.kind = OP_CRIT;

  o.max = rnd(6); /* 0 selects the default capacity */
  o.spawn_index = rnd(MAX_ENTS);
  o.spawn_res = rnd(2) == 0;
  o.spawn_transform = rnd(2) == 0;
  o.hc.health = rand_f();
  o.hc.max_health = rand_f();
  o.hc.regeneration_rate = rand_f();
  o.hc.last_damage_time = rand_f();
  o.hc.is_alive = rnd(5) != 0;
  for (int i = 0; i < DAMAGE_TYPE_COUNT; i++) {
    o.rc.resistances[i] = rnd(3) == 0 ? rand_f() : (f32)rnd(100) / 100.0f;
    o.rc.immune_types[i] = rnd(6) == 0;
  }
  o.rc.armor = rand_f();
  o.rc.magic_resistance = rand_f();
  o.tc.position.x = rand_f();
  o.tc.position.y = rand_f();
  o.tc.position.z = rand_f();

  o.src = rnd(MAX_ENTS);
  o.tgt = rnd(MAX_ENTS);
  o.tgt_gen0 = rnd(4) == 0;
  o.amount = rand_f();
  o.type = (DamageType)rnd(13); /* includes out-of-range types */
  o.heal = rnd(5) == 0;
  o.delta = rand_delta();

  o.calc_ev.source = (Entity){0};
  o.calc_ev.base_amount = rand_f();
  o.calc_ev.final_amount = rand_f();
  o.calc_ev.type = (DamageType)rnd(13);
  o.calc_ev.flags = rnd(2) ? HEAL_FLAG : 0;
  o.calc_res = rnd(3) != 0;
  return o;
}

static void register_components(World *w) {
  for (u32 i = 0; i < COMPONENT_COUNT; i++) {
    char name[16];
    u32 size = 4;
    if (i == TRANSFORM_ID) {
      snprintf(name, sizeof name, "Transform");
      size = sizeof(TransformComponent);
    } else if (i == HEALTH_ID) {
      snprintf(name, sizeof name, "Health");
      size = sizeof(HealthComponent);
    } else if (i == RESISTANCE_ID) {
      snprintf(name, sizeof name, "Resistance");
      size = sizeof(ResistanceComponent);
    } else {
      snprintf(name, sizeof name, "Pad%u", i);
    }
    ECSComponentID id = ecs_register_component_simple(w, name, size);
    check(id == i, "component id");
  }
}

/* Makes the entity in slot `idx` on one side, with the same components on
 * each side. */
static void spawn(int side, const Op *o) {
  Side *s = &g_side[side];
  u32 idx = o->spawn_index;
  if (s->made[idx])
    return;
  Entity e = ecs_create_entity(s->world);
  HealthComponent hc = o->hc;
  ecs_add_component(s->world, e, HEALTH_ID, &hc);
  if (o->spawn_res) {
    ResistanceComponent rc = o->rc;
    ecs_add_component(s->world, e, RESISTANCE_ID, &rc);
  }
  if (o->spawn_transform) {
    TransformComponent tc = o->tc;
    ecs_add_component(s->world, e, TRANSFORM_ID, &tc);
  }
  s->ent[idx] = e;
  s->made[idx] = true;
}

static Entity pick(int side, u32 idx, bool gen0) {
  Entity e = g_side[side].ent[idx];
  if (gen0)
    e.generation = 0;
  return e;
}

static void apply(int side, const Op *o, Out *out) {
  const Api *api = g_api[side];
  memset(out, 0, sizeof *out);
  switch (o->kind) {
  case OP_INIT:
    api->init(o->max);
    break;
  case OP_SHUTDOWN:
    api->shutdown();
    break;
  case OP_SPAWN:
    spawn(side, o);
    break;
  case OP_CREATE: {
    DamageEvent *ev = api->create(pick(side, o->src, false),
                                  pick(side, o->tgt, o->tgt_gen0), o->amount,
                                  o->type);
    out->null_ret = ev == NULL;
    if (ev) {
      if (o->heal)
        ev->flags |= HEAL_FLAG;
      out->ev = *ev;
    }
    break;
  }
  case OP_EMIT_SIMPLE:
    api->emit_simple(pick(side, o->src, false), pick(side, o->tgt, o->tgt_gen0),
                     o->amount);
    break;
  case OP_PROCESS:
    api->process(g_side[side].world, o->delta);
    break;
  case OP_CLEAR:
    api->clear();
    break;
  case OP_CALC: {
    DamageEvent ev = o->calc_ev;
    ResistanceComponent rc = o->rc;
    out->blocked = 7.5f;
    out->fval = api->calc(&ev, o->calc_res ? &rc : NULL, &out->blocked);
    break;
  }
  case OP_TYPE_NAME:
    snprintf(out->str, sizeof out->str, "%s", api->type_name(o->type));
    break;
  case OP_CRIT:
    out->bval = api->crit(o->type);
    break;
  case OP_COUNT:
    break;
  }
}

static void compare_out(const Out *a, const Out *b, OpKind kind) {
  switch (kind) {
  case OP_CREATE:
    check(a->null_ret == b->null_ret, "create returns NULL in the same case");
    if (!a->null_ret && !b->null_ret)
      check(same_event(&a->ev, &b->ev), "created event fields");
    break;
  case OP_CALC:
    check(same_f(a->fval, b->fval), "calculate_final result");
    check(same_f(a->blocked, b->blocked), "calculate_final blocked");
    break;
  case OP_TYPE_NAME:
    check(strcmp(a->str, b->str) == 0, "damage_type_to_string text");
    break;
  case OP_CRIT:
    check(a->bval == b->bval, "damage_can_crit");
    break;
  default:
    break;
  }
}

/* Compares every slot's validity and health component on both sides. */
static void compare_entities(void) {
  for (u32 i = 0; i < MAX_ENTS; i++) {
    if (!g_side[0].made[i] || !g_side[1].made[i])
      continue;
    bool va = ecs_is_valid(g_side[0].world, g_side[0].ent[i]);
    bool vb = ecs_is_valid(g_side[1].world, g_side[1].ent[i]);
    check(va == vb, "entity validity");
    if (!va || !vb)
      continue;
    const HealthComponent *ha = (const HealthComponent *)ecs_get_component(
        g_side[0].world, g_side[0].ent[i], HEALTH_ID);
    const HealthComponent *hb = (const HealthComponent *)ecs_get_component(
        g_side[1].world, g_side[1].ent[i], HEALTH_ID);
    check((ha == NULL) == (hb == NULL), "health component presence");
    if (ha && hb)
      check(same_hc(ha, hb), "health component fields");
  }
}

static void compare_log(void) {
  check(g_rec[0].logs == g_rec[1].logs, "log line count");
  check(g_rec[0].log_hash == g_rec[1].log_hash, "log text");
}

static const char *op_label(OpKind k) { return op_name(k); }

static void run_seed(uint32_t seed, uint32_t steps) {
  g_seed = seed;
  g_rng = (uint64_t)seed * 2654435761u + 1;
  memset(g_rec, 0, sizeof g_rec);
  memset(g_side, 0, sizeof g_side);

  for (int s = 0; s < 2; s++) {
    g_cur = s;
    g_side[s].world = ecs_world_create(NULL);
    register_components(g_side[s].world);
    g_api[s]->shutdown();
  }
  g_cur = 0;

  for (g_step = 0; g_step < steps; g_step++) {
    Op o = gen_op();
    g_op = op_label(o.kind);
    Out out[2];
    for (int s = 0; s < 2; s++) {
      g_cur = s;
      memset(&g_rec[s], 0, sizeof g_rec[s]);
      apply(s, &o, &out[s]);
    }
    g_cur = 0;
    compare_out(&out[0], &out[1], o.kind);
    compare_entities();
    compare_log();
  }

  for (int s = 0; s < 2; s++) {
    g_cur = s;
    g_api[s]->shutdown();
    ecs_world_destroy(g_side[s].world);
    g_side[s].world = NULL;
  }
  g_cur = 0;
}

int main(void) {
  const uint32_t seeds = 60;
  const uint32_t steps = 1500;
  for (uint32_t seed = 1; seed <= seeds; seed++)
    run_seed(seed, steps);

  printf("damage system parity: %lu checks, %lu mismatches (%u seeds x %u steps)\n",
         g_checks, g_fail, seeds, steps);
  if (PARITY_REPORT_ONLY)
    return 0;
  return g_fail == 0 ? 0 : 1;
}
