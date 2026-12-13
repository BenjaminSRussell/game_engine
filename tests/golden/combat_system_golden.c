/*
 * Golden transcript generator for engine_gameplay_combat_system.
 *
 * Includes the C reference (src/engine/gameplay/combat_system_impl.c) together
 * with the C sources it drives (the ECS, hitbox, damage, projectile and status
 * systems) and runs a fixed scenario, printing every observable result. Floats
 * are printed as raw IEEE-754 bit patterns.
 * rust/engine_gameplay_combat_system/src/golden_tests.rs replays the same calls
 * on the Rust ports and must match tests/golden/combat_system.golden byte for
 * byte.
 *
 * Damage events that the area effects queue are observed through the queue
 * itself: a marker event opens each measured step and a probe event closes it,
 * and the events between them are printed (the queue is contiguous on both
 * sides).
 *
 * Build (MinGW, from the repository root):
 *   gcc -std=c11 -O0 -Isrc/engine/include -Isrc/engine -Isrc \
 *       tests/golden/combat_system_golden.c -o combat_system_golden.exe -lm
 */
#include "../../src/engine/gameplay/combat_system_impl.c"
#include "../../src/engine/ecs/ecs.c"
#include "../../src/engine/gameplay/combat/hitbox.c"
#include "../../src/engine/gameplay/combat/damage_system.c"
#include "../../src/engine/gameplay/combat/projectile.c"
#include "../../src/engine/gameplay/combat/status_effects.c"
#include "../../src/engine/math/linear_algebra/vectors/vec3/vec3_geometry.c"
#include "include/ecs/components/health.h"

#include <stdio.h>
#ifdef _WIN32
#include <fcntl.h>
#include <io.h>
#endif

void unified_logger_log(LogLevel level, LogCategory category, const char *file,
                        int line, const char *func, const char *fmt, ...) {
  (void)level; (void)category; (void)file; (void)line; (void)func; (void)fmt;
}

static void pf(const char *k, float v) {
  uint32_t b;
  memcpy(&b, &v, sizeof b);
  printf("%s %08x\n", k, (unsigned)b);
}
static void pu(const char *k, unsigned v) { printf("%s %u\n", k, v); }
static void pb(const char *k, int v) { printf("%s %d\n", k, v ? 1 : 0); }
static void pe(const char *k, Entity e) {
  printf("%s %u %u\n", k, (unsigned)e.id, (unsigned)e.generation);
}
static void pv(const char *k, Vec3 v) {
  printf("%s\n", k);
  pf("    x", v.x);
  pf("    y", v.y);
  pf("    z", v.z);
}

static World *w;

/* Every live entity with id 1..=MAX_ID, and the combat components it holds. */
#define MAX_ID 16
static void dump_world(const char *k) {
  printf("%s\n", k);
  for (unsigned id = 1; id <= MAX_ID; id++) {
    Entity e = ecs_get_entity_by_id(w, id);
    if (!ecs_entity_exists(w, e))
      continue;
    pe("  entity", e);
    TransformComponent *t = ecs_get_component(w, e, TRANSFORM_COMPONENT_ID);
    if (t) {
      pv("   position", t->position);
      pf("   rotation.x", t->rotation.x);
      pf("   rotation.y", t->rotation.y);
      pf("   rotation.z", t->rotation.z);
      pf("   rotation.w", t->rotation.w);
      pv("   scale", t->scale);
    }
    pb("   hitbox", ecs_get_component(w, e, HITBOX_COMPONENT_ID) != NULL);
    pb("   projectile", ecs_get_component(w, e, PROJECTILE_COMPONENT_ID) != NULL);
    DamageComponent *d = ecs_get_component(w, e, DAMAGE_COMPONENT_ID);
    if (d) {
      pf("   damage.base", d->base_damage);
      pu("   damage.type", d->damage_type);
      pu("   damage.flags", d->damage_flags);
      pe("   damage.source", d->source_entity);
      pf("   damage.crit_chance", d->critical_chance);
      pf("   damage.crit_mult", d->critical_multiplier);
      pf("   damage.armor_pen", d->armor_penetration);
      pf("   damage.knockback", d->knockback_force);
      pb("   damage.is_dot", d->is_dot);
      pf("   damage.dot_duration", d->dot_duration);
      pf("   damage.dot_interval", d->dot_interval);
    }
    AbilityComponent *a = ecs_get_component(w, e, ABILITY_COMPONENT_ID);
    if (a) {
      pu("   ability.id", a->ability_id);
      pe("   ability.caster", a->caster_entity);
      pf("   ability.cooldown", a->current_cooldown);
      pb("   ability.channeling", a->is_channeling);
      pf("   ability.channel_time", a->channel_time);
    }
    ComboComponent *c = ecs_get_component(w, e, COMBO_COMPONENT_ID);
    if (c) {
      pu("   combo.current", c->current_combo);
      pf("   combo.timer", c->combo_timer);
      pu("   combo.count", c->combo_count);
      pb("   combo.active", c->is_active);
    }
    AreaEffectComponent *ar = ecs_get_component(w, e, AREA_EFFECT_COMPONENT_ID);
    if (ar) {
      pf("   area.radius", ar->radius);
      pf("   area.duration", ar->duration);
      pf("   area.dps", ar->damage_per_second);
      pu("   area.type", ar->damage_type);
      pe("   area.source", ar->source_entity);
      pb("   area.allies", ar->affects_allies);
      pb("   area.enemies", ar->affects_enemies);
    }
  }
}

/* A marker event opens each measured step; the events the step queues sit
   between it and a probe event created afterwards. */
static DamageEvent *g_mark;
static void mark(void) {
  damage_system_clear_events();
  g_mark = damage_event_create(INVALID_ENTITY, INVALID_ENTITY, -1.0f, 0);
}

/* Prints the events queued since the last mark, then marks again. */
static void dump_events(const char *k) {
  DamageEvent *probe = damage_event_create(INVALID_ENTITY, INVALID_ENTITY, 0.0f, 0);
  printf("%s\n", k);
  unsigned n = (unsigned)(probe - g_mark - 1);
  pu("  count", n);
  for (unsigned i = 0; i < n; i++) {
    const DamageEvent *ev = g_mark + 1 + i;
    pe("  source", ev->source);
    pe("   target", ev->target);
    pf("   base", ev->base_amount);
    pf("   final", ev->final_amount);
    pu("   type", ev->type);
    pu("   flags", ev->flags);
  }
  mark();
}

static Entity with_transform(Vec3 p) {
  Entity e = ecs_create_entity(w);
  TransformComponent t = {.position = p, .rotation = quat_identity(),
                          .scale = (Vec3){1.0f, 1.0f, 1.0f}};
  ecs_add_component(w, e, TRANSFORM_COMPONENT_ID, &t);
  return e;
}

int main(void) {
  setvbuf(stdout, NULL, _IONBF, 0);
#ifdef _WIN32
  _setmode(_fileno(stdout), _O_BINARY); /* LF only, as the Rust side prints */
#endif
  static const char *const names[18] = {
      "transform", "rigidbody", "npc",       "health",    "player",    "shield",
      "enemy_ai",  "hunger",    "equipment", "dialogue",  "hitbox",    "damage",
      "resistance", "projectile", "status",  "ability",   "combo",     "area_effect"};
  const unsigned sizes[18] = {
      sizeof(TransformComponent), 1, 1, sizeof(HealthComponent), 1, 1, 1, 1, 1, 1,
      sizeof(HitboxComponent), sizeof(DamageComponent), 1,
      sizeof(ProjectileComponent), sizeof(StatusComponent), sizeof(AbilityComponent),
      sizeof(ComboComponent), sizeof(AreaEffectComponent)};
  w = ecs_world_create(NULL);
  for (unsigned i = 0; i < 18; i++) {
    printf("register %s %u %u\n", names[i], sizes[i],
           (unsigned)ecs_register_component_simple(w, names[i], sizes[i]));
  }

  Vec3 zero = {0.0f, 0.0f, 0.0f};
  Vec3 fwd = {0.0f, 0.0f, 1.0f};
  pb("init_null", combat_system_init(NULL));
  pb("init", combat_system_init(w));

  Entity attacker = with_transform((Vec3){0.0f, 0.0f, 0.0f});
  Entity near = with_transform((Vec3){1.0f, 0.0f, 0.0f});
  Entity edge = with_transform((Vec3){0.0f, 3.0f, 0.0f});
  Entity far = with_transform((Vec3){10.0f, 0.0f, 0.0f});
  Entity bare = ecs_create_entity(w);
  pe("attacker", attacker);
  pe("near", near);
  pe("edge", edge);
  pe("far", far);
  pe("bare", bare);

  pe("melee", combat_create_melee_attack(w, attacker, (Vec3){0.0f, 0.0f, 2.0f}, fwd, 12.5f, 1.5f));
  pe("melee_null", combat_create_melee_attack(NULL, attacker, zero, fwd, 1.0f, 1.0f));
  pe("projectile", combat_fire_projectile(w, attacker, (Vec3){0.0f, 1.0f, 0.0f}, fwd, 20.0f, 7.0f));
  pe("projectile_null", combat_fire_projectile(NULL, attacker, zero, fwd, 1.0f, 1.0f));
  pe("ability", combat_create_ability_attack(w, attacker, (Vec3){5.0f, 0.0f, 0.0f}, fwd, 42, 30.0f));
  pe("ability_null", combat_create_ability_attack(NULL, attacker, zero, fwd, 1, 1.0f));
  pb("status", combat_apply_status_effect(w, near, attacker, 1, 2.0f));
  pb("status_null", combat_apply_status_effect(NULL, near, attacker, 1, 2.0f));
  dump_world("after_attacks");

  pb("start_combo", combat_start_combo(w, attacker, 7));
  pb("advance_combo", combat_advance_combo(w, attacker, 1));
  pb("advance_combo_2", combat_advance_combo(w, attacker, 2));
  pb("advance_no_combo", combat_advance_combo(w, bare, 1));
  pb("start_combo_null", combat_start_combo(NULL, attacker, 1));
  pb("advance_combo_null", combat_advance_combo(NULL, attacker, 1));
  dump_world("after_combo");
  combat_process_combos(w, 0.5f);
  dump_world("after_combos_0_5");
  combat_process_combos(w, 2.0f);
  dump_world("after_combos_2_0");
  pb("advance_expired", combat_advance_combo(w, attacker, 3));
  pb("restart_combo", combat_start_combo(w, attacker, 9));
  pb("advance_restarted", combat_advance_combo(w, attacker, 1));
  combat_process_combos(NULL, 1.0f);
  dump_world("after_restart");

  mark();
  combat_create_area_effect(w, zero, 3.0f, attacker, 10.0f, 2);
  combat_create_area_effect(NULL, zero, 3.0f, attacker, 10.0f, 2);
  dump_world("after_area");
  combat_process_area_effects(w, 0.25f);
  dump_world("after_area_0_25");
  dump_events("events_0_25");
  combat_process_area_effects(w, 0.5f);
  dump_events("events_0_5");
  combat_process_area_effects(w, 0.5f);
  dump_world("after_area_expired");
  dump_events("events_expired");
  combat_process_area_effects(NULL, 0.5f);

  combat_system_update_hitboxes(w, 0.25f);
  dump_world("after_hitboxes_0_25");
  combat_system_update_hitboxes(w, 0.5f);
  dump_world("after_hitboxes_0_5");
  combat_update_status_effects(w, 1.0f);

  /* The ECS fixes a query's archetypes when the query is created, and init
     created them on an empty world, so the combo and area passes above saw
     nothing. Re-init now that the archetypes exist, and run them again. */
  combat_system_shutdown();
  pb("reinit", combat_system_init(w));
  pb("restart_combo_2", combat_start_combo(w, attacker, 11));
  pb("advance_combo_3", combat_advance_combo(w, attacker, 1));
  combat_process_combos(w, 0.5f);
  dump_world("phase2_combos_0_5");
  combat_process_combos(w, 2.0f);
  dump_world("phase2_combos_2_0");
  pb("advance_expired_2", combat_advance_combo(w, attacker, 2));
  mark();
  combat_process_area_effects(w, 0.25f);
  dump_world("phase2_area_0_25");
  dump_events("phase2_events_0_25");
  combat_create_area_effect(w, (Vec3){1.0f, 0.0f, 0.0f}, 1.5f, near, 4.0f, 3);
  combat_process_area_effects(w, 0.5f);
  dump_world("phase2_area_0_5");
  dump_events("phase2_events_0_5");
  combat_process_area_effects(w, 0.5f);
  dump_world("phase2_area_expired");
  dump_events("phase2_events_expired");
  combat_system_update_hitboxes(w, 1.0f);
  dump_world("phase2_hitboxes");

  combat_system_shutdown();
  combat_system_update(w, 1.0f);
  ecs_world_destroy(w);
  pu("end", 0);
  return 0;
}
