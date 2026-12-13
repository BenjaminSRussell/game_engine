/*
 * Golden transcript generator for engine_gameplay_combat (hitboxes and
 * projectiles).
 *
 * Includes the C reference (src/engine/gameplay/combat/hitbox.c and
 * projectile.c) with the C ECS and status systems, and runs a fixed scenario,
 * printing every observable result. Floats are printed as raw IEEE-754 bit
 * patterns. rust/engine_gameplay_combat/src/golden_tests.rs replays the same
 * calls on the Rust ports and must match tests/golden/projectile_hitbox.golden
 * byte for byte.
 *
 * damage_event_create is stubbed as in the Rust unit tests (lib.rs,
 * test_stubs): it records source id, target id, amount and type, and returns
 * NULL. The driver prints and clears the record after each step.
 *
 * Build (MinGW, from the repository root):
 *   gcc -std=c11 -O0 -Isrc/engine/include -Isrc/engine -Isrc \
 *       tests/golden/projectile_hitbox_golden.c -o projectile_hitbox_golden.exe -lm
 */
#include "../../src/engine/gameplay/combat/hitbox.c"
#include "../../src/engine/gameplay/combat/projectile.c"
#include "../../src/engine/ecs/ecs.c"
#include "../../src/engine/gameplay/combat/status_effects.c"
#include "../../src/engine/math/linear_algebra/vectors/vec3/vec3_geometry.c"
#include "include/ecs/components/health.h"
#include "include/gameplay/combat/combat_components.h"

#include <stdio.h>
#ifdef _WIN32
#include <fcntl.h>
#include <io.h>
#endif

void unified_logger_log(LogLevel level, LogCategory category, const char *file,
                        int line, const char *func, const char *fmt, ...) {
  (void)level; (void)category; (void)file; (void)line; (void)func; (void)fmt;
}

/* ---- the damage stub, as in the Rust unit tests ---- */
typedef struct {
  unsigned source, target;
  float amount;
  unsigned type;
} DamageCall;
static DamageCall g_calls[256];
static unsigned g_ncalls;

DamageEvent *damage_event_create(Entity source, Entity target, f32 amount,
                                 DamageType type) {
  if (g_ncalls < 256)
    g_calls[g_ncalls++] = (DamageCall){source.id, target.id, amount, type};
  return NULL;
}

/* ---- printing ---- */
static void pf(const char *k, float v) {
  uint32_t b;
  memcpy(&b, &v, sizeof b);
  printf("%s %08x\n", k, (unsigned)b);
}
static void pd(const char *k, double v) {
  uint64_t b;
  memcpy(&b, &v, sizeof b);
  printf("%s %016llx\n", k, (unsigned long long)b);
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

static void dump_damage(const char *k) {
  printf("%s\n", k);
  pu("  calls", g_ncalls);
  for (unsigned i = 0; i < g_ncalls; i++) {
    pu("  source", g_calls[i].source);
    pu("   target", g_calls[i].target);
    pf("   amount", g_calls[i].amount);
    pu("   type", g_calls[i].type);
  }
  g_ncalls = 0;
}

static void dump_timer(const char *k, const TimerComponent *t) {
  printf("%s\n", k);
  pf("  duration", t->duration);
  pf("  time_remaining", t->time_remaining);
  pb("  is_active", t->is_active);
  pb("  loops", t->loops);
  pf("  elapsed", t->elapsed_time);
  pf("  progress", timer_get_progress(t));
  pb("  expired", timer_is_expired(t));
}

static void dump_hitbox(const char *k, const HitboxComponent *h) {
  printf("%s\n", k);
  pu("  shape", h->shape);
  pv("  offset", h->offset);
  if (h->shape == HITBOX_SHAPE_SPHERE) {
    pf("  radius", h->data.sphere.radius);
  } else if (h->shape == HITBOX_SHAPE_BOX) {
    pv("  half_extents", h->data.box.half_extents);
  } else {
    pf("  radius", h->data.capsule.radius);
    pf("  height", h->data.capsule.height);
  }
  pu("  team", h->team_id);
  pb("  active", h->active);
  pb("  trigger", h->is_trigger);
  pf("  multiplier", h->damage_multiplier);
  pv("  world_position", h->world_position);
  pd("  last_update_time", h->last_update_time);
}

static void dump_projectile(const char *k, const ProjectileComponent *p) {
  printf("%s\n", k);
  pv("  velocity", p->velocity);
  pf("  speed", p->speed);
  pf("  max_speed", p->max_speed);
  pf("  gravity_scale", p->gravity_scale);
  pf("  drag", p->drag);
  pb("  is_homing", p->is_homing);
  pe("  homing_target", p->homing_target);
  pf("  homing_strength", p->homing_strength);
  pf("  homing_delay", p->homing_delay);
  pf("  lifetime", p->lifetime);
  pf("  age", p->age);
  pu("  behavior", p->behavior);
  pu("  penetration_count", p->penetration_count);
  pu("  current_penetrations", p->current_penetrations);
  pf("  collision_radius", p->collision_radius);
  pb("  check_terrain", p->check_terrain);
  pe("  source", p->source);
  pf("  damage", p->damage);
  pu("  damage_type", p->damage_type);
  pf("  knockback", p->knockback);
  pf("  trail_length", p->trail_length);
  pb("  emit_light", p->emit_light);
  pv("  light_color", p->light_color);
  pf("  explosion_radius", p->explosion_radius);
  pf("  explosion_damage", p->explosion_damage);
  pb("  explosion_falloff", p->explosion_falloff);
  pv("  last_position", p->last_position);
  pb("  has_collided", p->has_collided);
  pe("  last_hit_entity", p->last_hit_entity);
}

static World *w;

static void dump_flight(const char *k, Entity e) {
  printf("%s\n", k);
  pe("  entity", e);
  pb("  exists", ecs_entity_exists(w, e));
  pb("  active", projectile_get_active(e));
  pv("  position", projectile_get_position(e));
  pv("  velocity", projectile_get_velocity(e));
  pf("  age", projectile_get_age(e));
}

static void dump_stats(const char *k) {
  unsigned active = 7, spawned = 7;
  float speed = 7.0f;
  projectile_get_statistics(&active, &spawned, &speed);
  printf("%s\n", k);
  pu("  active", active);
  pu("  spawned", spawned);
  pf("  average_speed", speed);
}

static void give_transform(Entity e, Vec3 p) {
  TransformComponent t;
  memset(&t, 0, sizeof t);
  t.position = p;
  ecs_add_component(w, e, TRANSFORM_COMPONENT_ID, &t);
}

static void give_damage(Entity e, float base, unsigned type) {
  DamageComponent d;
  memset(&d, 0, sizeof d);
  d.base_damage = base;
  d.damage_type = type;
  ecs_add_component(w, e, DAMAGE_COMPONENT_ID, &d);
}

static Vec3 V(float x, float y, float z) { return vec3(x, y, z); }

int main(void) {
  setvbuf(stdout, NULL, _IONBF, 0);
#ifdef _WIN32
  _setmode(_fileno(stdout), _O_BINARY); /* LF only, as the Rust side prints */
#endif
  /* ---- timers ---- */
  TimerComponent *t = hitbox_timer_create(2.0f, false);
  dump_timer("timer_created", t);
  timer_update(t, 0.5f);
  dump_timer("timer_0_5", t);
  timer_set_duration(t, 1.0f);
  dump_timer("timer_set_1_0", t);
  timer_update(t, 1.25f);
  dump_timer("timer_expired", t);
  timer_update(t, 1.0f);
  dump_timer("timer_after_expiry", t);
  timer_reset(t);
  dump_timer("timer_reset", t);
  timer_destroy(t);
  TimerComponent *l = hitbox_timer_create(1.0f, true);
  timer_update(l, 0.75f);
  timer_update(l, 0.5f);
  dump_timer("looping", l);
  timer_set_duration(l, 0.0f);
  dump_timer("looping_zero_duration", l);
  timer_destroy(l);
  timer_update(NULL, 1.0f);
  timer_reset(NULL);
  timer_set_duration(NULL, 1.0f);
  pf("progress_null", timer_get_progress(NULL));
  pb("expired_null", timer_is_expired(NULL));
  timer_destroy(NULL);

  /* ---- hitbox constructors ---- */
  HitboxComponent hs = hitbox_create_sphere(1.5f, 2);
  dump_hitbox("sphere", &hs);
  HitboxComponent hb = hitbox_create_box(V(1.0f, 2.0f, 0.5f), 3);
  dump_hitbox("box", &hb);
  HitboxComponent hc = hitbox_create_capsule(0.5f, 2.0f, 4);
  dump_hitbox("capsule", &hc);
  hitbox_deactivate(&hs);
  pb("deactivated", hs.active);
  hitbox_activate(&hs);
  pb("activated", hs.active);
  hitbox_set_active(&hs, false);
  pb("set_inactive", hs.active);
  hitbox_activate(NULL);
  hitbox_deactivate(NULL);
  hitbox_set_active(NULL, true);

  /* ---- projectile constructors and setters ---- */
  ProjectileComponent p = projectile_create(V(0.0f, 0.0f, 10.0f), 3.0f);
  dump_projectile("projectile", &p);
  ProjectileComponent pa = projectile_create_arrow(V(3.0f, 4.0f, 0.0f), 12.0f);
  dump_projectile("arrow", &pa);
  ProjectileComponent pfb = projectile_create_fireball(V(0.0f, 0.0f, 8.0f), 20.0f, 3.0f);
  dump_projectile("fireball", &pfb);
  Entity tgt = {.id = 9, .generation = 2};
  ProjectileComponent ph = projectile_create_homing(V(1.0f, 0.0f, 0.0f), tgt, 5.0f);
  dump_projectile("homing", &ph);
  projectile_set_homing(&p, tgt, 1.5f);
  projectile_set_gravity(&p, -2.0f);
  projectile_set_drag(&p, 0.25f);
  projectile_set_behavior(&p, PROJECTILE_BEHAVIOR_BOUNCE);
  projectile_set_penetration(&p, 3);
  projectile_set_explosion(&p, -1.0f, 40.0f);
  projectile_set_light(&p, true, V(1.0f, 0.5f, 0.25f));
  dump_projectile("after_setters", &p);
  projectile_set_gravity(&p, 0.5f);
  projectile_set_drag(&p, 2.0f);
  projectile_set_homing(&p, tgt, 0.25f);
  dump_projectile("after_setters_2", &p);
  projectile_set_homing(NULL, tgt, 1.0f);
  projectile_set_gravity(NULL, 1.0f);
  projectile_set_drag(NULL, 1.0f);
  projectile_set_behavior(NULL, PROJECTILE_BEHAVIOR_STICK);
  projectile_set_penetration(NULL, 1);
  projectile_set_explosion(NULL, 1.0f, 1.0f);
  projectile_set_light(NULL, true, V(1.0f, 1.0f, 1.0f));

  /* ---- a world ---- */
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

  pe("temporary_before_init", hitbox_create_temporary(NULL, V(0, 0, 0), V(0, 0, 1), 1.0f, 1.0f));
  pb("hitbox_init", hitbox_system_init(w));
  pb("hitbox_init_again", hitbox_system_init(w));
  pb("projectile_init", projectile_system_init(w));
  pb("projectile_init_again", projectile_system_init(w));
  status_sys_init();

  Entity shooter = ecs_create_entity(w);
  pe("shooter", shooter);
  Entity t1 = hitbox_create_temporary(w, V(0.0f, 0.0f, 10.0f), V(0.0f, 0.0f, 1.0f), 1.0f, 100.0f);
  Entity t2 = hitbox_create_temporary(w, V(0.0f, 0.0f, 20.0f), V(0.0f, 0.0f, 1.0f), 1.5f, 100.0f);
  Entity t3 = hitbox_create_temporary(w, V(5.0f, 1.0f, 10.0f), V(0.0f, 0.0f, 1.0f), 0.5f, 100.0f);
  Entity m1 = hitbox_create_temporary(w, V(0.0f, 0.0f, 10.5f), V(0.0f, 0.0f, 1.0f), 0.5f, 0.25f);
  give_transform(t3, V(5.0f, 1.0f, 10.0f));
  give_damage(m1, 25.0f, DAMAGE_TYPE_FIRE);
  pe("t1", t1);
  pe("t2", t2);
  pe("t3", t3);
  pe("m1", m1);
  pe("temporary_null_world", hitbox_create_temporary(NULL, V(0, 0, 0), V(0, 0, 1), 1.0f, 1.0f));
  HitboxComponent *hm = ecs_get_component(w, m1, HITBOX_COMPONENT_ID);
  if (hm)
    dump_hitbox("m1_component", hm);

  /* ---- trigger collisions ---- */
  hitbox_system_update(w, 0.1f);
  dump_damage("hits_0_1");
  hitbox_system_update(w, 0.1f);
  dump_damage("hits_0_2");
  hitbox_system_update(w, 0.1f);
  dump_damage("hits_0_3");
  pb("m1_exists", ecs_entity_exists(w, m1));
  pb("t1_exists", ecs_entity_exists(w, t1));

  /* ---- raycast and sphere query ---- */
  Vec3 hp = V(7, 7, 7), hn = V(7, 7, 7);
  Entity he = {.id = 7, .generation = 7};
  Vec3 a = V(0.0f, 0.0f, 0.0f), b = V(0.0f, 0.0f, 30.0f);
  pb("ray", hitbox_system_raycast(&a, &b, shooter, &hp, &hn, &he));
  pv("  point", hp);
  pv("  normal", hn);
  pe("  entity", he);
  pb("ray_skip_t1", hitbox_system_raycast(&a, &b, t1, &hp, &hn, &he));
  pv("  point", hp);
  pv("  normal", hn);
  pe("  entity", he);
  Vec3 c = V(0.0f, 5.0f, 0.0f), d = V(0.0f, 5.0f, 30.0f);
  pb("ray_miss", hitbox_system_raycast(&c, &d, shooter, &hp, &hn, &he));
  pb("ray_null", hitbox_system_raycast(NULL, &d, shooter, &hp, &hn, &he));
  Vec3 qc = V(0.0f, 0.0f, 10.0f);
  Entity found[8];
  memset(found, 0, sizeof found);
  unsigned nf = hitbox_system_query_sphere(&qc, 6.0f, shooter, found, 8);
  pu("query", nf);
  for (unsigned i = 0; i < nf; i++)
    pe("  found", found[i]);
  pu("query_capped", hitbox_system_query_sphere(&qc, 6.0f, shooter, found, 1));
  pu("query_skip_t1", hitbox_system_query_sphere(&qc, 1.0f, t1, found, 8));
  pu("query_null", hitbox_system_query_sphere(NULL, 1.0f, shooter, found, 8));

  /* ---- projectiles ---- */
  Entity p1 = projectile_spawn(w, V(0.0f, 1.0f, 0.0f), V(0.0f, 0.0f, 2.0f), 20.0f, shooter, 7.0f);
  Entity p2 = projectile_spawn(w, V(3.0f, 1.0f, 0.0f), V(0.0f, 0.0f, 1.0f), 10.0f, shooter, 3.0f);
  Entity p3 = projectile_spawn(w, V(0.0f, 2.0f, 0.0f), V(0.0f, -1.0f, 1.0f), 8.0f, shooter, 2.0f);
  Entity p4 = projectile_spawn(w, V(0.0f, 0.0f, 18.0f), V(0.0f, 0.0f, 1.0f), 4.0f, t2, 9.0f);
  pe("p1", p1);
  pe("p2", p2);
  pe("p3", p3);
  pe("p4", p4);
  pe("spawn_null_world", projectile_spawn(NULL, V(0, 0, 0), V(0, 0, 1), 1.0f, shooter, 1.0f));
  ProjectileComponent *pc2 = ecs_get_component(w, p2, PROJECTILE_COMPONENT_ID);
  if (pc2) {
    projectile_set_homing(pc2, t3, 0.5f);
    dump_projectile("p2_component", pc2);
  }
  ProjectileComponent *pc1 = ecs_get_component(w, p1, PROJECTILE_COMPONENT_ID);
  if (pc1)
    dump_projectile("p1_component", pc1);
  dump_stats("stats_spawned");

  static const char *const steps[8] = {"step_1", "step_2", "step_3", "step_4",
                                       "step_5", "step_6", "step_7", "step_8"};
  for (unsigned s = 0; s < 8; s++) {
    projectile_system_update(w, 0.1f);
    printf("%s\n", steps[s]);
    dump_flight(" p1", p1);
    dump_flight(" p2", p2);
    dump_flight(" p3", p3);
    dump_flight(" p4", p4);
    dump_damage(" damage");
    dump_stats(" stats");
  }
  projectile_system_update(w, 6.0f);
  dump_flight("p4_expired", p4);
  projectile_system_update(w, 0.1f);
  dump_flight("p4_removed", p4);
  dump_damage("damage_final");
  dump_stats("stats_final");
  pb("burning_t1", status_sys_has_effect(t1.id, EFFECT_BURNING));
  projectile_system_update(NULL, 0.1f);

  hitbox_system_shutdown();
  projectile_system_shutdown();
  status_sys_shutdown();
  dump_stats("stats_shutdown");
  projectile_system_update(w, 0.1f);
  hitbox_system_update(w, 0.1f);
  pb("projectile_initialized", projectile_is_initialized());
  ecs_world_destroy(w);
  pu("end", 0);
  return 0;
}
