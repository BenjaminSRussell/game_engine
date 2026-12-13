/*
 * Golden transcript generator for engine_gameplay_player_combat.
 *
 * Includes the C reference (src/engine/gameplay/combat/player_combat.c) and
 * runs a fixed scenario, printing every observable result. Floats are printed
 * as raw IEEE-754 bit patterns.
 * rust/engine_gameplay_player_combat/src/golden_tests.rs replays the same calls
 * and must match tests/golden/player_combat.golden byte for byte.
 *
 * The ECS calls and combat_create_melee_attack are stubbed with the same small
 * fake world as the Rust unit tests (rust/engine_gameplay_player_combat/src/
 * lib.rs, test_stubs): four entity slots, each with a player flag, a health and
 * a transform component, and switches that hide a slot's health or transform.
 * The melee stub records its arguments.
 *
 * Build (MinGW, from the repository root):
 *   gcc -std=c11 -O0 -Isrc/engine/include -Isrc/engine -Isrc \
 *       tests/golden/player_combat_golden.c -o player_combat_golden.exe -lm
 */
#include "../../src/engine/gameplay/combat/player_combat.c"

#include <stdio.h>
#include <string.h>
#ifdef _WIN32
#include <fcntl.h>
#include <io.h>
#endif

void unified_logger_log(LogLevel level, LogCategory category, const char *file,
                        int line, const char *func, const char *fmt, ...) {
  (void)level; (void)category; (void)file; (void)line; (void)func; (void)fmt;
}

/* ---- the fake world, as in the Rust test stubs ---- */
static bool f_player[4];
static HealthComponent f_health[4];
static TransformComponent f_transform[4];
static bool f_attack_ok = true;
static unsigned f_attacks;
static bool f_no_health[4];
static bool f_no_transform[4];
static Entity f_last_attacker;
static Vec3 f_last_position, f_last_direction;
static f32 f_last_damage, f_last_range;

static int slot(Entity e) { return e.id < 4 ? (int)e.id : -1; }

bool ecs_has_component(World *world, Entity e, ECSComponentID id) {
  (void)world;
  int i = slot(e);
  return i >= 0 && id == PLAYER_COMPONENT_ID && f_player[i];
}

void *ecs_get_component(World *world, Entity e, ECSComponentID id) {
  (void)world;
  int i = slot(e);
  if (i < 0)
    return NULL;
  if (id == HEALTH_COMPONENT_ID)
    return f_no_health[i] ? NULL : &f_health[i];
  if (id == TRANSFORM_COMPONENT_ID)
    return f_no_transform[i] ? NULL : &f_transform[i];
  return NULL;
}

Entity combat_create_melee_attack(World *world, Entity attacker, Vec3 position,
                                  Vec3 direction, f32 damage, f32 range) {
  (void)world;
  f_attacks++;
  f_last_attacker = attacker;
  f_last_position = position;
  f_last_direction = direction;
  f_last_damage = damage;
  f_last_range = range;
  if (f_attack_ok)
    return (Entity){.id = attacker.id + 100, .generation = 0};
  return (Entity){.id = 0, .generation = 0};
}

/* ---- printing ---- */
static void pf(const char *k, float v) {
  uint32_t b;
  memcpy(&b, &v, sizeof b);
  printf("%s %08x\n", k, (unsigned)b);
}
static void pu(const char *k, unsigned v) { printf("%s %u\n", k, v); }
static void pb(const char *k, int v) { printf("%s %d\n", k, v ? 1 : 0); }
static void pv(const char *k, Vec3 v) {
  printf("%s\n", k);
  pf("    x", v.x);
  pf("    y", v.y);
  pf("    z", v.z);
}

static void reset(void) {
  for (int i = 0; i < 4; i++) {
    f_player[i] = false;
    f_health[i] = (HealthComponent){100.0f, 100.0f, 0.0f, 0.0f, true};
    memset(&f_transform[i], 0, sizeof f_transform[i]);
    f_no_health[i] = false;
    f_no_transform[i] = false;
  }
  f_player[1] = true;
  f_attack_ok = true;
  f_attacks = 0;
  f_last_attacker = (Entity){.id = 0, .generation = 0};
  f_last_position = (Vec3){0.0f, 0.0f, 0.0f};
  f_last_direction = (Vec3){0.0f, 0.0f, 0.0f};
  f_last_damage = 0.0f;
  f_last_range = 0.0f;
}

static void place(int i, float x, float y, float z) {
  f_transform[i].position = (Vec3){x, y, z};
}

static World *const world = (World *)&f_attacks; /* any non-null address */

static void attack(const char *k, unsigned player, unsigned target) {
  Entity p = {.id = player, .generation = 1};
  Entity t = {.id = target, .generation = 1};
  pb(k, player_attack_entity(world, p, t));
  pu("  attacks", f_attacks);
  pu("  last_attacker", f_last_attacker.id);
  pv("  last_position", f_last_position);
  pv("  last_direction", f_last_direction);
  pf("  last_damage", f_last_damage);
  pf("  last_range", f_last_range);
}

int main(void) {
  setvbuf(stdout, NULL, _IONBF, 0);
#ifdef _WIN32
  _setmode(_fileno(stdout), _O_BINARY); /* LF only, as the Rust side prints */
#endif
  reset();
  place(1, 1.0f, 2.0f, 3.0f);
  place(2, 2.0f, 2.0f, 3.0f);
  place(3, 1.0f, 2.0f, 3.0f);

  pb("null_world", player_attack_entity(NULL, (Entity){.id = 1, .generation = 1},
                                        (Entity){.id = 2, .generation = 1}));
  attack("player_id_0", 0, 2);
  attack("target_id_0", 1, 0);
  attack("not_a_player", 2, 1);
  attack("in_range", 1, 2);

  f_health[1].is_alive = false;
  attack("player_dead", 1, 2);
  f_health[1].is_alive = true;
  f_health[2].is_alive = false;
  attack("target_dead", 1, 2);
  f_health[2].is_alive = true;

  attack("target_outside_world", 1, 5);
  f_no_health[2] = true;
  attack("target_without_health", 1, 2);
  f_no_health[2] = false;
  f_no_health[1] = true;
  attack("player_without_health", 1, 2);
  f_no_health[1] = false;
  f_no_transform[2] = true;
  attack("target_without_transform", 1, 2);
  f_no_transform[2] = false;
  f_no_transform[1] = true;
  attack("player_without_transform", 1, 2);
  f_no_transform[1] = false;

  attack("same_position", 1, 3);
  place(2, 3.5f, 2.0f, 3.0f);
  attack("exactly_at_range", 1, 2);
  place(2, 3.5001f, 2.0f, 3.0f);
  attack("just_out_of_range", 1, 2);
  place(2, 2.0f, 3.0f, 4.0f);
  attack("diagonal", 1, 2);
  place(2, -0.25f, 0.5f, 3.125f);
  attack("odd_diagonal", 1, 2);
  place(2, 1.0f, 2.0f, 3.0000005f);
  attack("tiny_offset", 1, 2);
  place(2, 100.0f, 2.0f, 3.0f);
  attack("far_away", 1, 2);

  place(2, 2.0f, 2.0f, 3.0f);
  f_attack_ok = false;
  attack("melee_fails", 1, 2);
  f_attack_ok = true;
  attack("self_attack", 1, 1);

  pu("end", 0);
  return 0;
}
