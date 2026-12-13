/*
 * Golden transcript generator for engine_gameplay_damage.
 *
 * Includes the C reference (src/engine/gameplay/combat/damage_system.c) and runs
 * a fixed scenario over the event queue, damage_calculate_final, the type-name
 * table and the crit table. Floats are printed as raw IEEE-754 bit patterns.
 * damage_system_process_events needs an ECS world and is not covered here.
 * rust/engine_gameplay_damage/src/golden_tests.rs replays the same calls and must
 * match tests/golden/damage.golden byte for byte.
 *
 * Build (MinGW, from the repository root):
 *   gcc -std=c11 -O0 -Isrc/engine/include -Isrc/engine -Isrc \
 *       tests/golden/damage_golden.c -o damage_golden.exe -lm
 */
#include "../../src/engine/gameplay/combat/damage_system.c"

#include <stdio.h>
#ifdef _WIN32
#include <fcntl.h>
#include <io.h>
#endif

void unified_logger_log(LogLevel level, LogCategory category, const char *file,
                        int line, const char *func, const char *fmt, ...) {
  (void)level; (void)category; (void)file; (void)line; (void)func; (void)fmt;
}

/* process_events is not exercised; these satisfy the link. */
Entity ecs_get_entity_by_id(World *w, u32 id) { (void)w; (void)id; return (Entity){0}; }
void *ecs_get_component(World *w, Entity e, u32 id) { (void)w; (void)e; (void)id; return NULL; }
void ecs_destroy_entity(World *w, Entity e) { (void)w; (void)e; }

static void pf(const char *k, float v) {
  uint32_t b;
  memcpy(&b, &v, sizeof b);
  printf("%s %08x\n", k, (unsigned)b);
}
static void pu(const char *k, unsigned v) { printf("%s %u\n", k, v); }
static void pb(const char *k, int v) { printf("%s %d\n", k, v ? 1 : 0); }

static void dump_event(const char *k, const DamageEvent *e) {
  printf("%s\n", k);
  if (!e) { printf("  null\n"); return; }
  printf("  source %u %u\n", e->source.id, e->source.generation);
  printf("  target %u %u\n", e->target.id, e->target.generation);
  pf("  base_amount", e->base_amount);
  pf("  final_amount", e->final_amount);
  pu("  type", (unsigned)e->type);
  pu("  flags", e->flags);
}

static void calc(const char *k, const DamageEvent *e, const ResistanceComponent *r) {
  f32 blocked = 99.0f; /* sentinel: C only writes it on a non-NULL event */
  f32 final = damage_calculate_final(e, r, &blocked);
  printf("%s\n", k);
  pf("  final", final);
  pf("  blocked", blocked);
}

int main(void) {
  setvbuf(stdout, NULL, _IONBF, 0);
#ifdef _WIN32
  _setmode(_fileno(stdout), _O_BINARY); /* LF only, as the Rust side prints */
#endif
  Entity e1 = {1, 1}, e2 = {2, 1};

  damage_system_init(3);
  DamageEvent *ev0 = damage_event_create(e1, e2, 25.0f, DAMAGE_TYPE_PHYSICAL);
  dump_event("create_physical", ev0);
  DamageEvent *ev1 = damage_event_create(e1, e2, 12.5f, DAMAGE_TYPE_FIRE);
  dump_event("create_fire", ev1);
  DamageEvent *ev2 = damage_event_create(e2, e1, 7.0f, DAMAGE_TYPE_MAGIC);
  dump_event("create_magic", ev2);
  DamageEvent *ev3 = damage_event_create(e2, e1, 1.0f, DAMAGE_TYPE_ICE);
  pb("create_when_full_null", ev3 == NULL);
  damage_event_emit_simple(e1, e2, 5.0f); /* queue is full: dropped */
  damage_event_emit(NULL);

  ResistanceComponent r;
  memset(&r, 0, sizeof r);
  r.resistances[DAMAGE_TYPE_PHYSICAL] = 0.5f;
  r.resistances[DAMAGE_TYPE_FIRE] = 0.25f;
  r.resistances[DAMAGE_TYPE_MAGIC] = 0.1f;
  r.armor = 4.0f;
  calc("calc_physical_resisted", ev0, &r);
  calc("calc_fire_resisted", ev1, &r);
  calc("calc_magic_resisted", ev2, &r);
  calc("calc_no_resistance", ev0, NULL);

  DamageEvent local;
  memset(&local, 0, sizeof local);
  local.base_amount = 2.0f; local.type = DAMAGE_TYPE_PHYSICAL;
  calc("calc_armor_capped", &local, &r);

  memset(&local, 0, sizeof local);
  local.base_amount = 40.0f; local.type = DAMAGE_TYPE_TRUE;
  r.resistances[DAMAGE_TYPE_TRUE] = 0.9f;
  calc("calc_true_resisted", &local, &r);
  r.resistances[DAMAGE_TYPE_TRUE] = 0.0f;

  memset(&local, 0, sizeof local);
  local.base_amount = 30.0f; local.type = (DamageType)DAMAGE_TYPE_COUNT;
  r.resistances[0] = 0.5f;
  calc("calc_out_of_range_type", &local, &r);

  memset(&local, 0, sizeof local);
  local.base_amount = -5.0f; local.type = DAMAGE_TYPE_PHYSICAL;
  calc("calc_negative_base", &local, &r);

  f32 untouched = 99.0f;
  f32 none = damage_calculate_final(NULL, &r, &untouched);
  pf("calc_null_event", none);
  pf("calc_null_event_blocked_untouched", untouched);

  for (unsigned t = 0; t <= DAMAGE_TYPE_COUNT; t++) {
    printf("type_name %u %s\n", t, damage_type_to_string((DamageType)t));
  }
  for (unsigned t = 0; t <= DAMAGE_TYPE_COUNT; t++) {
    printf("can_crit %u ", t);
    pb("", damage_can_crit((DamageType)t));
  }

  damage_system_clear_events();
  pb("create_after_clear", damage_event_create(e1, e2, 3.0f, DAMAGE_TYPE_HOLY) != NULL);
  pb("create_after_clear_2", damage_event_create(e1, e2, 3.0f, DAMAGE_TYPE_DARK) != NULL);
  pb("create_after_clear_3", damage_event_create(e1, e2, 3.0f, DAMAGE_TYPE_TRUE) != NULL);
  pb("create_after_clear_full", damage_event_create(e1, e2, 3.0f, DAMAGE_TYPE_TRUE) != NULL);

  damage_system_shutdown();
  pu("end", 0);
  return 0;
}
