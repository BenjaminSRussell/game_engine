/*
 * combat_system_parity_test.c
 *
 * Runs the original C combat glue (src/engine/gameplay/combat_system_impl.c,
 * built with -ffp-contract=off and its exported names renamed to c_ref_*)
 * and the Rust port (libengine_rs, rust/engine_gameplay_combat_system).
 *
 * The subsystems (hitbox, projectile, damage, status) and the ECS are Rust
 * on both sides, and they hold process-wide state. Each seed therefore runs
 * in two phases: the C side runs every step on a fresh world and records what
 * it saw; the subsystems are shut down, and the Rust side runs the same steps
 * on a fresh world. Both phases see the same generated operations.
 *
 * After every step the driver records the returned entity or flag, and a hash
 * of the tracked entities' state (existence, combo, area effect and transform
 * fields), and the log lines (count and text). The phases are compared step by
 * step.
 */

#include "include/core/memory/unified_memory_allocator.h"
#include "include/core/utils.h"
#include "include/core/logger.h"
#include "include/ecs/ecs.h"
#include "include/ecs/component_ids.h"
#include "include/ecs/components/health.h"
#include "include/ecs/components/transform.h"
#include "include/gameplay/combat/combat_system.h"
#include "include/gameplay/combat/combat_components.h"
#include "include/gameplay/combat/damage.h"
#include "include/gameplay/combat/hitbox.h"
#include "include/gameplay/combat/projectile.h"

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define NCOMP 18

#ifndef PARITY_REPORT_ONLY
#define PARITY_REPORT_ONLY 0
#endif

/* ---- the original C implementation (exported names renamed by the build) ---- */
bool c_ref_combat_system_init(World *world);
void c_ref_combat_system_shutdown(void);
void c_ref_combat_system_update(World *world, f32 delta_time);
void c_ref_combat_system_update_hitboxes(World *world, f32 delta_time);
Entity c_ref_combat_create_melee_attack(World *world, Entity attacker, Vec3 position,
                                        Vec3 direction, f32 damage, f32 range);
Entity c_ref_combat_fire_projectile(World *world, Entity source, Vec3 position,
                                    Vec3 direction, f32 speed, f32 damage);
Entity c_ref_combat_create_ability_attack(World *world, Entity caster, Vec3 position,
                                          Vec3 direction, uint32_t ability_id, f32 damage);
bool c_ref_combat_apply_status_effect(World *world, Entity target, Entity source,
                                      uint32_t status_id, f32 duration);
void c_ref_combat_create_area_effect(World *world, Vec3 center, f32 radius,
                                     Entity source, f32 damage, uint32_t damage_type);
bool c_ref_combat_start_combo(World *world, Entity attacker, uint32_t combo_id);
bool c_ref_combat_advance_combo(World *world, Entity attacker, uint32_t attack_id);
void c_ref_combat_process_combos(World *world, f32 delta_time);
void c_ref_combat_process_area_effects(World *world, f32 delta_time);

/* ---- engine services the C files call ---- */

u64 get_current_time_ms(void) { return 0; }

void *unified_memory_alloc(size_t size, MemoryStrategy strategy,
                           MemoryFlags flags, const char *file, int line,
                           const char *function) {
  (void)strategy;
  (void)flags;
  (void)file;
  (void)line;
  (void)function;
  return calloc(1, size ? size : 1);
}

void unified_memory_free(void *ptr, const char *file, int line,
                         const char *function) {
  (void)file;
  (void)line;
  (void)function;
  free(ptr);
}

/* ---- the C engine's logger, recorded per side ---- */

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

static uint64_t g_logs, g_log_hash;

void unified_logger_log(LogLevel level, LogCategory category, const char *file,
                        int line, const char *function, const char *format,
                        ...) {
  (void)file;
  (void)line;
  (void)function;
  int fields[2] = {(int)level, (int)category};
  g_log_hash = fnv(g_log_hash, fields, sizeof fields);
  g_log_hash = fnv(g_log_hash, format, strlen(format) + 1);
  g_logs++;
}

/* ---- random numbers (deterministic per seed) ---- */

static uint64_t g_rng;

static uint32_t rnd(uint32_t n) {
  g_rng ^= g_rng << 13;
  g_rng ^= g_rng >> 7;
  g_rng ^= g_rng << 17;
  return n ? (uint32_t)(g_rng % n) : 0;
}

static float rnd_f(float lo, float hi) {
  return lo + (hi - lo) * (float)rnd(1000) / 1000.0f;
}

/* ---- failure reporting ---- */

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

/* ---- the world ---- */

#define MAX_TRACKED 64
static World *g_world;
static Entity g_tracked[MAX_TRACKED];
static uint32_t g_ntracked;

static const char *const COMPONENT_NAMES[] = {
    "transform", "rigidbody", "npc",       "health",    "player",    "shield",
    "enemy_ai",  "hunger",    "equipment", "dialogue",  "hitbox",    "damage",
    "resistance", "projectile", "status",  "ability",   "combo",     "area_effect"};

static uint32_t g_cell_size[NCOMP];

static void setup_world(void) {
  g_world = ecs_world_create(NULL);
  uint32_t sizes[18] = {
      sizeof(TransformComponent), 1,
      1,                          sizeof(HealthComponent),
      1,                          1,
      1,                          1,
      1,                          1,
      sizeof(HitboxComponent),    sizeof(DamageComponent),
      1,                          sizeof(ProjectileComponent),
      sizeof(StatusComponent),    sizeof(AbilityComponent),
      sizeof(ComboComponent),     sizeof(AreaEffectComponent)};
  for (uint32_t i = 0; i < 18; i++) {
    ECSComponentID id =
        ecs_register_component_simple(g_world, COMPONENT_NAMES[i], sizes[i]);
    g_cell_size[i] = sizes[i];
    check(id == i, "component ids follow the ComponentID enum");
  }
  g_ntracked = 0;
}

static void teardown_world(void) {
  ecs_world_destroy(g_world);
  g_world = NULL;
}

static void track(Entity e) {
  if (e.id != 0 && g_ntracked < MAX_TRACKED)
    g_tracked[g_ntracked++] = e;
}

/* ---- operations ---- */

typedef enum {
  OP_MELEE,
  OP_PROJECTILE,
  OP_ABILITY,
  OP_STATUS,
  OP_AREA,
  OP_START_COMBO,
  OP_ADVANCE_COMBO,
  OP_PROCESS_COMBOS,
  OP_PROCESS_AREA,
  OP_UPDATE,
  OP_UPDATE_HITBOXES,
  OP_MOVE,
  OP_KIND_COUNT
} OpKind;

static const char *op_name(OpKind k) {
  static const char *names[] = {
      "melee",   "projectile", "ability",  "status",         "area",
      "start_combo", "advance_combo", "process_combos", "process_area",
      "update",  "update_hitboxes", "move"};
  return names[k];
}

typedef struct {
  OpKind kind;
  uint32_t a, b, c;
  float f, g, h;
  Vec3 p, d;
} Op;

/* Per-step record: the return value, a hash of the whole tracked state, and,
 * per tracked entity, one hash per component plus an alive flag, so a
 * divergence can be named by entity and component. */
typedef struct {
  uint32_t id;
  bool ret;
  uint64_t state;
  uint64_t logs, log_hash;
  uint32_t ntracked;
  uint64_t cells[MAX_TRACKED][NCOMP + 1];
} StepRecord;

static Op gen_op(void) {
  Op o;
  memset(&o, 0, sizeof o);
  uint32_t r = rnd(100);
  if (r < 14)
    o.kind = OP_MELEE;
  else if (r < 24)
    o.kind = OP_PROJECTILE;
  else if (r < 30)
    o.kind = OP_ABILITY;
  else if (r < 36)
    o.kind = OP_STATUS;
  else if (r < 42)
    o.kind = OP_AREA;
  else if (r < 50)
    o.kind = OP_START_COMBO;
  else if (r < 60)
    o.kind = OP_ADVANCE_COMBO;
  else if (r < 66)
    o.kind = OP_PROCESS_COMBOS;
  else if (r < 72)
    o.kind = OP_PROCESS_AREA;
  else if (r < 80)
    o.kind = OP_UPDATE;
  else if (r < 86)
    o.kind = OP_UPDATE_HITBOXES;
  else
    o.kind = OP_MOVE;
  o.a = rnd(MAX_TRACKED + 2);
  o.b = rnd(MAX_TRACKED + 2);
  o.c = rnd(11);
  o.f = rnd_f(0.0f, 4.0f);
  o.g = rnd_f(0.0f, 0.2f);
  o.h = rnd_f(0.0f, 3.0f);
  o.p.x = rnd_f(-4.0f, 4.0f);
  o.p.y = 0.0f;
  o.p.z = rnd_f(-4.0f, 4.0f);
  o.d.x = rnd_f(-1.0f, 1.0f);
  o.d.y = 0.0f;
  o.d.z = rnd_f(-1.0f, 1.0f);
  return o;
}

/* Picks a tracked entity, or an invalid one. */
static Entity pick(uint32_t index) {
  if (g_ntracked == 0 || index >= g_ntracked) {
    Entity invalid = {0, 0};
    return invalid;
  }
  return g_tracked[index];
}

/* Hashes the tracked entities' observable state. */
static uint64_t snapshot(void) {
  uint64_t h = 0;
  for (uint32_t i = 0; i < g_ntracked; i++) {
    Entity e = g_tracked[i];
    bool alive = ecs_entity_exists(g_world, e);
    h = fnv(h, &alive, sizeof alive);
    if (!alive)
      continue;
    ComboComponent *c = ecs_get_component(g_world, e, COMBO_COMPONENT_ID);
    if (c) {
      h = fnv(h, &c->current_combo, sizeof c->current_combo);
      h = fnv(h, &c->combo_timer, sizeof c->combo_timer);
      h = fnv(h, &c->combo_count, sizeof c->combo_count);
      h = fnv(h, &c->is_active, sizeof c->is_active);
    }
    AreaEffectComponent *a = ecs_get_component(g_world, e, AREA_EFFECT_COMPONENT_ID);
    if (a) {
      h = fnv(h, &a->duration, sizeof a->duration);
      h = fnv(h, &a->radius, sizeof a->radius);
    }
    TransformComponent *t = ecs_get_component(g_world, e, TRANSFORM_COMPONENT_ID);
    if (t)
      h = fnv(h, &t->position, sizeof t->position);
  }
  return h;
}

/* Hashes one component of an entity: transform by position, combo and area
 * by their fields, and the other components by their bytes. */
static uint64_t hash_cell(uint32_t k, const void *p) {
  uint64_t h = 0;
  if (k == TRANSFORM_COMPONENT_ID)
    return fnv(h, &((const TransformComponent *)p)->position,
               sizeof(((const TransformComponent *)p)->position));
  if (k == COMBO_COMPONENT_ID) {
    const ComboComponent *c = p;
    h = fnv(h, &c->current_combo, sizeof c->current_combo);
    h = fnv(h, &c->combo_timer, sizeof c->combo_timer);
    h = fnv(h, &c->combo_count, sizeof c->combo_count);
    return fnv(h, &c->is_active, sizeof c->is_active);
  }
  if (k == AREA_EFFECT_COMPONENT_ID) {
    const AreaEffectComponent *a = p;
    h = fnv(h, &a->duration, sizeof a->duration);
    return fnv(h, &a->radius, sizeof a->radius);
  }
  if (k == DAMAGE_COMPONENT_ID) {
    /* Hashed by field: the struct has padding after its bool fields. */
    const DamageComponent *d = p;
    uint32_t src = d->source_entity.id; /* a bit-field: copy it out first */
    h = fnv(h, &d->base_damage, sizeof d->base_damage);
    h = fnv(h, &d->damage_type, sizeof d->damage_type);
    h = fnv(h, &d->damage_flags, sizeof d->damage_flags);
    h = fnv(h, &src, sizeof src);
    h = fnv(h, &d->critical_chance, sizeof d->critical_chance);
    h = fnv(h, &d->critical_multiplier, sizeof d->critical_multiplier);
    h = fnv(h, &d->armor_penetration, sizeof d->armor_penetration);
    h = fnv(h, &d->knockback_force, sizeof d->knockback_force);
    h = fnv(h, &d->is_dot, sizeof d->is_dot);
    h = fnv(h, &d->dot_duration, sizeof d->dot_duration);
    return fnv(h, &d->dot_interval, sizeof d->dot_interval);
  }
  if (k == ABILITY_COMPONENT_ID) {
    const AbilityComponent *a = p;
    uint32_t caster = a->caster_entity.id; /* a bit-field: copy it out first */
    h = fnv(h, &a->ability_id, sizeof a->ability_id);
    h = fnv(h, &caster, sizeof caster);
    h = fnv(h, &a->current_cooldown, sizeof a->current_cooldown);
    h = fnv(h, &a->is_channeling, sizeof a->is_channeling);
    return fnv(h, &a->channel_time, sizeof a->channel_time);
  }
  if (k == PROJECTILE_COMPONENT_ID)
    return 0; /* not hashed yet: its padding makes raw bytes unreliable */
  return fnv(h, p, g_cell_size[k]);
}

static void record_cells(StepRecord *r) {
  r->ntracked = g_ntracked;
  for (uint32_t i = 0; i < g_ntracked; i++) {
    Entity e = g_tracked[i];
    bool alive = ecs_entity_exists(g_world, e);
    r->cells[i][NCOMP] = alive;
    for (uint32_t k = 0; k < NCOMP; k++) {
      void *p = alive ? ecs_get_component(g_world, e, k) : NULL;
      r->cells[i][k] = p ? hash_cell(k, p) : 0;
    }
  }
}

/* Applies one operation on one side: 0 is the C reference, 1 the Rust port. */
static bool apply(int side, const Op *o) {
  Entity a = pick(o->a);
  Entity b = pick(o->b);
  switch (o->kind) {
  case OP_MELEE: {
    Entity e = side == 0 ? c_ref_combat_create_melee_attack(g_world, a, o->p, o->d,
                                                            o->f, 2.5f)
                         : combat_create_melee_attack(g_world, a, o->p, o->d, o->f,
                                                      2.5f);
    track(e);
    return e.id != 0;
  }
  case OP_PROJECTILE: {
    Entity e = side == 0 ? c_ref_combat_fire_projectile(g_world, a, o->p, o->d,
                                                        o->f + 1.0f, o->h)
                         : combat_fire_projectile(g_world, a, o->p, o->d, o->f + 1.0f,
                                                  o->h);
    track(e);
    return e.id != 0;
  }
  case OP_ABILITY: {
    Entity e = side == 0 ? c_ref_combat_create_ability_attack(g_world, a, o->p, o->d,
                                                              o->c, o->h)
                         : combat_create_ability_attack(g_world, a, o->p, o->d, o->c,
                                                        o->h);
    track(e);
    return e.id != 0;
  }
  case OP_STATUS:
    return side == 0 ? c_ref_combat_apply_status_effect(g_world, a, b, o->c % 4, o->f)
                     : combat_apply_status_effect(g_world, a, b, o->c % 4, o->f);
  case OP_AREA: {
    if (side == 0)
      c_ref_combat_create_area_effect(g_world, o->p, o->h, a, o->f, o->c);
    else
      combat_create_area_effect(g_world, o->p, o->h, a, o->f, o->c);
    return true;
  }
  case OP_START_COMBO:
    return side == 0 ? c_ref_combat_start_combo(g_world, a, o->c)
                     : combat_start_combo(g_world, a, o->c);
  case OP_ADVANCE_COMBO:
    return side == 0 ? c_ref_combat_advance_combo(g_world, a, o->c)
                     : combat_advance_combo(g_world, a, o->c);
  case OP_PROCESS_COMBOS:
    if (side == 0)
      c_ref_combat_process_combos(g_world, o->g);
    else
      combat_process_combos(g_world, o->g);
    return true;
  case OP_PROCESS_AREA:
    if (side == 0)
      c_ref_combat_process_area_effects(g_world, o->g);
    else
      combat_process_area_effects(g_world, o->g);
    return true;
  case OP_UPDATE:
    if (side == 0)
      c_ref_combat_system_update(g_world, o->g);
    else
      combat_system_update(g_world, o->g);
    return true;
  case OP_UPDATE_HITBOXES:
    if (side == 0)
      c_ref_combat_system_update_hitboxes(g_world, o->g);
    else
      combat_system_update_hitboxes(g_world, o->g);
    return true;
  case OP_MOVE: {
    /* Edits a tracked transform, identically for both sides. */
    TransformComponent *t = ecs_get_component(g_world, a, TRANSFORM_COMPONENT_ID);
    if (t)
      t->position = o->p;
    return t != NULL;
  }
  case OP_KIND_COUNT:
    break;
  }
  return false;
}

#define MAX_STEPS 800
static Op g_ops[MAX_STEPS];
static StepRecord g_c[MAX_STEPS], g_r[MAX_STEPS];

static void run_phase(int side, uint32_t steps, StepRecord *rec) {
  setup_world();
  if (side == 0)
    c_ref_combat_system_init(g_world);
  else
    combat_system_init(g_world);
  for (g_step = 0; g_step < steps; g_step++) {
    g_logs = 0;
    g_log_hash = 0;
    bool ok = apply(side, &g_ops[g_step]);
    rec[g_step].ret = ok;
    rec[g_step].id = g_ntracked ? g_tracked[g_ntracked - 1].id : 0;
    rec[g_step].state = snapshot();
    rec[g_step].state = fnv(rec[g_step].state, &g_logs, sizeof g_logs);
    rec[g_step].state = fnv(rec[g_step].state, &g_log_hash, sizeof g_log_hash);
    rec[g_step].logs = g_logs;
    rec[g_step].log_hash = g_log_hash;
    record_cells(&rec[g_step]);
  }
  /* Expire the temporary hitboxes first. Expiry clears each hitbox's hit
   * tracker, but shutdown does not, and the trackers survive shutdown (as in
   * C). Entity ids repeat across worlds, so without this the second phase
   * inherits the first phase's hit history and suppresses hits. */
  if (side == 0)
    c_ref_combat_system_update_hitboxes(g_world, 1.0e9f);
  else
    combat_system_update_hitboxes(g_world, 1.0e9f);
  if (side == 0)
    c_ref_combat_system_shutdown();
  else
    combat_system_shutdown();
  teardown_world();
}

/* Reports the first differing entity and component of a diverged step. */
static void report_divergence(uint32_t step) {
  const StepRecord *c = &g_c[step], *r = &g_r[step];
  const Op *o = &g_ops[step];
  fprintf(stderr,
          "DIVERGE seed %u step %u op %s a=%u b=%u c=%u f=%g g=%g h=%g "
          "tracked C %u Rust %u\n",
          g_seed, step, op_name(o->kind), o->a, o->b, o->c, o->f, o->g, o->h,
          c->ntracked, r->ntracked);
  int shown = 0;
  for (uint32_t i = 0; i < c->ntracked && i < r->ntracked && shown < 8; i++)
    for (uint32_t k = 0; k <= NCOMP && shown < 8; k++)
      if (c->cells[i][k] != r->cells[i][k]) {
        fprintf(stderr, "  entity %u cell %u (%s): C %016llx Rust %016llx\n", i, k,
                k == NCOMP ? "alive" : COMPONENT_NAMES[k],
                (unsigned long long)c->cells[i][k],
                (unsigned long long)r->cells[i][k]);
        shown++;
      }
  if (c->logs != r->logs || c->log_hash != r->log_hash)
    fprintf(stderr, "  logs C %llu Rust %llu\n", (unsigned long long)c->logs,
            (unsigned long long)r->logs);
}

static void run_seed(uint32_t seed, uint32_t steps) {
  g_seed = seed;
  g_rng = (uint64_t)seed * 2654435761u + 1;
  for (uint32_t s = 0; s < steps; s++)
    g_ops[s] = gen_op();

  run_phase(0, steps, g_c);
  run_phase(1, steps, g_r);

  bool reported = false;
  for (g_step = 0; g_step < steps; g_step++) {
    g_op = op_name(g_ops[g_step].kind);
    check(g_c[g_step].ret == g_r[g_step].ret, "return value");
    check(g_c[g_step].id == g_r[g_step].id, "returned entity id");
    bool same = g_c[g_step].state == g_r[g_step].state;
    check(same, "entity state and log output");
    if (!same && !reported && g_fail <= 3) {
      report_divergence(g_step);
      reported = true;
    }
  }
}

int main(void) {
  const uint32_t seeds = 40;
  const uint32_t steps = 800;
  for (uint32_t seed = 1; seed <= seeds; seed++)
    run_seed(seed, steps);

  printf("combat system parity: %lu checks, %lu mismatches (%u seeds x %u steps)\n",
         g_checks, g_fail, seeds, steps);
  if (PARITY_REPORT_ONLY)
    return 0;
  return g_fail == 0 ? 0 : 1;
}
