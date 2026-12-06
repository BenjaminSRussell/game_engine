/*
 * player_combat_parity_test.c
 *
 * Runs the original C player attack (src/engine/gameplay/combat/player_combat.c,
 * built with -ffp-contract=off and its exported name renamed to
 * c_ref_player_attack_entity) and the Rust port (libengine_rs,
 * rust/engine_gameplay_player_combat) side by side on one real ECS world.
 *
 * The ECS is the Rust port (engine_ecs), used by both sides. The melee attack
 * constructor is still C; the driver supplies a recorder for it, so the
 * arguments it receives are compared between the two sides.
 *
 * Seeded random steps change the world (add, remove and edit the player,
 * health and transform components, and toggle whether the attack succeeds),
 * then attack with a random player and target, including invalid entities.
 * After each attack the driver compares the return value, the melee attack
 * calls (count and argument hash) and the log lines (count and text).
 */

#include "include/core/memory/unified_memory_allocator.h"
#include "include/core/utils.h"
#include "include/core/logger.h"
#include "include/ecs/ecs.h"
#include "include/ecs/component_ids.h"
#include "include/ecs/components/health.h"
#include "include/ecs/components/transform.h"
#include "include/gameplay/combat/combat_system.h"
#include "include/gameplay/combat/player_combat.h"

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifndef PARITY_REPORT_ONLY
#define PARITY_REPORT_ONLY 0
#endif

/* ---- the original C implementation (exported name renamed by the build) ---- */
bool c_ref_player_attack_entity(World *world, Entity player, Entity target);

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

/* ---- the melee attack constructor (still C): a recorder ---- */

static uint32_t g_attack_calls;
static uint64_t g_attack_hash;
static bool g_attack_ok = true;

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

Entity combat_create_melee_attack(World *world, Entity attacker, Vec3 position,
                                  Vec3 direction, f32 damage, f32 range) {
  (void)world;
  uint32_t attacker_id = attacker.id;
  g_attack_calls++;
  g_attack_hash = fnv(g_attack_hash, &attacker_id, sizeof attacker_id);
  g_attack_hash = fnv(g_attack_hash, &position, sizeof position);
  g_attack_hash = fnv(g_attack_hash, &direction, sizeof direction);
  g_attack_hash = fnv(g_attack_hash, &damage, sizeof damage);
  g_attack_hash = fnv(g_attack_hash, &range, sizeof range);
  Entity result = {0, 0};
  if (g_attack_ok)
    result.id = attacker.id + 100;
  return result;
}

/* ---- the C engine's logger, recorded per side ---- */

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

/* ---- failure reporting ---- */

static unsigned long g_checks, g_fail;
static uint32_t g_seed, g_step;

static void check(bool ok, const char *what) {
  g_checks++;
  if (!ok) {
    g_fail++;
    if (g_fail <= 20)
      fprintf(stderr, "MISMATCH seed %u step %u: %s\n", g_seed, g_step, what);
  }
}

/* ---- the world: six entities, each with optional components ---- */

#define N_ENTITIES 6
static World *g_world;
static Entity g_e[N_ENTITIES];

static const char *const COMPONENT_NAMES[] = {"transform", "rigidbody", "npc",
                                              "health", "player"};

static void setup_world(void) {
  g_world = ecs_world_create(NULL);
  uint32_t sizes[5] = {sizeof(TransformComponent), 1, 1, sizeof(HealthComponent),
                       1};
  for (uint32_t i = 0; i < 5; i++) {
    ECSComponentID id =
        ecs_register_component_simple(g_world, COMPONENT_NAMES[i], sizes[i]);
    check(id == i, "component ids follow the ComponentID enum");
  }
  for (uint32_t k = 0; k < N_ENTITIES; k++)
    g_e[k] = ecs_create_entity(g_world);
}

static void teardown_world(void) {
  ecs_world_destroy(g_world);
  g_world = NULL;
}

static Vec3 gen_pos(void) {
  Vec3 p = {(float)rnd(9) * 0.5f - 2.0f, 0.0f, (float)rnd(3) * 0.5f};
  return p;
}

/* A world edit, applied once before both sides run the attack. */
static void edit_world(void) {
  uint32_t i = rnd(N_ENTITIES);
  uint32_t kind = rnd(10);
  uint8_t flag = 1;
  switch (kind) {
  case 0:
    ecs_add_component(g_world, g_e[i], PLAYER_COMPONENT_ID, &flag);
    break;
  case 1:
    ecs_remove_component(g_world, g_e[i], PLAYER_COMPONENT_ID);
    break;
  case 2: {
    HealthComponent h = {20.0f, 20.0f, 0.0f, 0.0f, rnd(4) != 0};
    ecs_add_component(g_world, g_e[i], HEALTH_COMPONENT_ID, &h);
    break;
  }
  case 3:
    ecs_remove_component(g_world, g_e[i], HEALTH_COMPONENT_ID);
    break;
  case 4: {
    HealthComponent *h = ecs_get_component(g_world, g_e[i], HEALTH_COMPONENT_ID);
    if (h)
      h->is_alive = rnd(3) != 0;
    break;
  }
  case 5: {
    TransformComponent t;
    memset(&t, 0, sizeof t);
    t.position = gen_pos();
    ecs_add_component(g_world, g_e[i], TRANSFORM_COMPONENT_ID, &t);
    break;
  }
  case 6:
    ecs_remove_component(g_world, g_e[i], TRANSFORM_COMPONENT_ID);
    break;
  case 7: {
    TransformComponent *t =
        ecs_get_component(g_world, g_e[i], TRANSFORM_COMPONENT_ID);
    if (t)
      t->position = gen_pos();
    break;
  }
  case 8:
    g_attack_ok = rnd(4) != 0;
    break;
  default:
    break;
  }
}

/* Picks an entity, or an invalid one now and then. */
static Entity pick(void) {
  if (rnd(12) == 0) {
    Entity invalid = {0, 0};
    return invalid;
  }
  return g_e[rnd(N_ENTITIES)];
}

typedef struct {
  bool ret;
  uint32_t calls;
  uint64_t hash;
  uint64_t logs;
  uint64_t log_hash;
} Result;

static Result attack(int side, Entity player, Entity target) {
  Result r;
  memset(&r, 0, sizeof r);
  g_attack_calls = 0;
  g_attack_hash = 0;
  g_logs = 0;
  g_log_hash = 0;
  if (side == 0)
    r.ret = c_ref_player_attack_entity(g_world, player, target);
  else
    r.ret = player_attack_entity(g_world, player, target);
  r.calls = g_attack_calls;
  r.hash = g_attack_hash;
  r.logs = g_logs;
  r.log_hash = g_log_hash;
  return r;
}

static void run_seed(uint32_t seed, uint32_t steps) {
  g_seed = seed;
  g_rng = (uint64_t)seed * 2654435761u + 1;
  g_attack_ok = true;
  setup_world();

  for (g_step = 0; g_step < steps; g_step++) {
    edit_world();
    Entity player = pick();
    Entity target = pick();
    Result c = attack(0, player, target);
    Result r = attack(1, player, target);
    check(c.ret == r.ret, "return value");
    check(c.calls == r.calls, "melee attack call count");
    check(c.hash == r.hash, "melee attack arguments");
    check(c.logs == r.logs, "log line count");
    check(c.log_hash == r.log_hash, "log text");
  }

  teardown_world();
}

int main(void) {
  const uint32_t seeds = 60;
  const uint32_t steps = 1500;
  for (uint32_t seed = 1; seed <= seeds; seed++)
    run_seed(seed, steps);

  printf("player combat parity: %lu checks, %lu mismatches (%u seeds x %u steps)\n",
         g_checks, g_fail, seeds, steps);
  if (PARITY_REPORT_ONLY)
    return 0;
  return g_fail == 0 ? 0 : 1;
}
