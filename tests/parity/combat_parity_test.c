/*
 * combat_parity_test.c
 *
 * Runs the original C hitboxes and projectiles (src/engine/gameplay/combat/
 * hitbox.c and projectile.c, built with -ffp-contract=off, with their exported
 * names renamed to c_ref_*) and the Rust port (libengine_rs,
 * rust/engine_gameplay_combat) side by side. Each side has its own ECS world.
 *
 * Seeded random operation sequences are generated once, then each operation
 * runs on both sides with identical arguments. After every operation the
 * driver compares:
 *   - every return value and every output (hitboxes, projectile components,
 *     timers, raycast and query results, statistics, entities),
 *   - the log lines (level, category and formatted text),
 *   - the damage events (source, target, amount, type).
 * Floats are compared bit for bit (NaN equals NaN).
 */

#include "ecs/ecs.h"
#include "gameplay/combat/damage.h"
#include "gameplay/combat/hitbox.h"
#include "gameplay/combat/projectile.h"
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

/* The lifetime timer of hitbox.c (TimerComponent there, not in a header).
 * Same field order. */
typedef struct {
  f32 duration;
  f32 time_remaining;
  bool is_active;
  bool loops;
  f32 elapsed_time;
} TimerRef;

/* ---- the original C implementation (exported names renamed by the build) ---- */
bool c_ref_hitbox_system_init(World *);
void c_ref_hitbox_system_shutdown(void);
void c_ref_hitbox_system_update(World *, f32);
Entity c_ref_hitbox_create_temporary(World *, Vec3, Vec3, f32, f32);
HitboxComponent c_ref_hitbox_create_sphere(f32, u32);
HitboxComponent c_ref_hitbox_create_box(Vec3, u32);
HitboxComponent c_ref_hitbox_create_capsule(f32, f32, u32);
void c_ref_hitbox_activate(HitboxComponent *);
void c_ref_hitbox_deactivate(HitboxComponent *);
void c_ref_hitbox_set_active(HitboxComponent *, bool);
bool c_ref_hitbox_system_raycast(const Vec3 *, const Vec3 *, Entity, Vec3 *,
                                 Vec3 *, Entity *);
u32 c_ref_hitbox_system_query_sphere(const Vec3 *, f32, Entity, Entity *, u32);
TimerRef *c_ref_hitbox_timer_create(f32, bool);
void c_ref_timer_update(TimerRef *, f32);
void c_ref_timer_reset(TimerRef *);
void c_ref_timer_set_duration(TimerRef *, f32);
f32 c_ref_timer_get_progress(const TimerRef *);
bool c_ref_timer_is_expired(const TimerRef *);
void c_ref_timer_destroy(TimerRef *);

bool c_ref_projectile_system_init(World *);
void c_ref_projectile_system_shutdown(void);
void c_ref_projectile_system_update(World *, f32);
Entity c_ref_projectile_spawn(World *, Vec3, Vec3, f32, Entity, f32);
ProjectileComponent c_ref_projectile_create(Vec3, f32);
ProjectileComponent c_ref_projectile_create_arrow(Vec3, f32);
ProjectileComponent c_ref_projectile_create_fireball(Vec3, f32, f32);
ProjectileComponent c_ref_projectile_create_homing(Vec3, Entity, f32);
void c_ref_projectile_set_homing(ProjectileComponent *, Entity, f32);
void c_ref_projectile_set_gravity(ProjectileComponent *, f32);
void c_ref_projectile_set_drag(ProjectileComponent *, f32);
void c_ref_projectile_set_behavior(ProjectileComponent *, ProjectileBehavior);
void c_ref_projectile_set_penetration(ProjectileComponent *, u32);
void c_ref_projectile_set_explosion(ProjectileComponent *, f32, f32);
void c_ref_projectile_set_light(ProjectileComponent *, bool, Vec3);
bool c_ref_projectile_get_active(Entity);
Vec3 c_ref_projectile_get_position(Entity);
Vec3 c_ref_projectile_get_velocity(Entity);
f32 c_ref_projectile_get_age(Entity);
void c_ref_projectile_get_statistics(u32 *, u32 *, f32 *);
void c_ref_projectile_debug_render(World *);
bool c_ref_projectile_is_initialized(void);

/* ---- the Rust port (libengine_rs) ---- */
bool hitbox_system_init(World *);
void hitbox_system_shutdown(void);
void hitbox_system_update(World *, f32);
Entity hitbox_create_temporary(World *, Vec3, Vec3, f32, f32);
HitboxComponent hitbox_create_sphere(f32, u32);
HitboxComponent hitbox_create_box(Vec3, u32);
HitboxComponent hitbox_create_capsule(f32, f32, u32);
void hitbox_activate(HitboxComponent *);
void hitbox_deactivate(HitboxComponent *);
void hitbox_set_active(HitboxComponent *, bool);
bool hitbox_system_raycast(const Vec3 *, const Vec3 *, Entity, Vec3 *, Vec3 *,
                           Entity *);
u32 hitbox_system_query_sphere(const Vec3 *, f32, Entity, Entity *, u32);
TimerRef *hitbox_timer_create(f32, bool);
void timer_update(TimerRef *, f32);
void timer_reset(TimerRef *);
void timer_set_duration(TimerRef *, f32);
f32 timer_get_progress(const TimerRef *);
bool timer_is_expired(const TimerRef *);
void timer_destroy(TimerRef *);

bool projectile_system_init(World *);
void projectile_system_shutdown(void);
void projectile_system_update(World *, f32);
Entity projectile_spawn(World *, Vec3, Vec3, f32, Entity, f32);
ProjectileComponent projectile_create(Vec3, f32);
ProjectileComponent projectile_create_arrow(Vec3, f32);
ProjectileComponent projectile_create_fireball(Vec3, f32, f32);
ProjectileComponent projectile_create_homing(Vec3, Entity, f32);
void projectile_set_homing(ProjectileComponent *, Entity, f32);
void projectile_set_gravity(ProjectileComponent *, f32);
void projectile_set_drag(ProjectileComponent *, f32);
void projectile_set_behavior(ProjectileComponent *, ProjectileBehavior);
void projectile_set_penetration(ProjectileComponent *, u32);
void projectile_set_explosion(ProjectileComponent *, f32, f32);
void projectile_set_light(ProjectileComponent *, bool, Vec3);
bool projectile_get_active(Entity);
Vec3 projectile_get_position(Entity);
Vec3 projectile_get_velocity(Entity);
f32 projectile_get_age(Entity);
void projectile_get_statistics(u32 *, u32 *, f32 *);
void projectile_debug_render(World *);
bool projectile_is_initialized(void);

/* ---- the C engine's logger and damage system, recorded per side ---- */

typedef struct {
  uint64_t logs;
  uint64_t log_hash;
  uint64_t damage_calls;
  uint64_t damage_hash;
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
  char text[512];
  va_list ap;
  va_start(ap, format);
  vsnprintf(text, sizeof text, format, ap);
  va_end(ap);
  Record *rec = &g_rec[g_side];
  int fields[2] = {(int)level, (int)category};
  rec->log_hash = fnv(rec->log_hash, fields, sizeof fields);
  rec->log_hash = fnv(rec->log_hash, text, strlen(text) + 1);
  rec->logs++;
}

DamageEvent *damage_event_create(Entity source, Entity target, f32 amount,
                                 DamageType type) {
  Record *rec = &g_rec[g_side];
  rec->damage_calls++;
  rec->damage_hash = fnv(rec->damage_hash, &source, sizeof source);
  rec->damage_hash = fnv(rec->damage_hash, &target, sizeof target);
  rec->damage_hash = fnv(rec->damage_hash, &amount, sizeof amount);
  int t = (int)type;
  rec->damage_hash = fnv(rec->damage_hash, &t, sizeof t);
  return NULL; /* the combat code ignores the returned event */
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

static bool same_v(Vec3 a, Vec3 b) {
  return same_f(a.x, b.x) && same_f(a.y, b.y) && same_f(a.z, b.z);
}

static bool same_e(Entity a, Entity b) {
  return memcmp(&a, &b, sizeof a) == 0;
}

static Entity ent_zero(void) {
  Entity e;
  memset(&e, 0, sizeof e);
  return e;
}

static bool same_hitbox(const HitboxComponent *a, const HitboxComponent *b) {
  if (a->shape != b->shape || !same_v(a->offset, b->offset) ||
      a->team_id != b->team_id || a->active != b->active ||
      a->is_trigger != b->is_trigger ||
      !same_f(a->damage_multiplier, b->damage_multiplier) ||
      !same_v(a->world_position, b->world_position) ||
      memcmp(&a->last_update_time, &b->last_update_time, 8) != 0)
    return false;
  switch (a->shape) {
  case HITBOX_SHAPE_SPHERE:
    return same_f(a->data.sphere.radius, b->data.sphere.radius);
  case HITBOX_SHAPE_BOX:
    return same_v(a->data.box.half_extents, b->data.box.half_extents);
  case HITBOX_SHAPE_CAPSULE:
    return same_f(a->data.capsule.radius, b->data.capsule.radius) &&
           same_f(a->data.capsule.height, b->data.capsule.height);
  default:
    return true;
  }
}

static bool same_proj(const ProjectileComponent *a,
                      const ProjectileComponent *b) {
  return same_v(a->velocity, b->velocity) && same_f(a->speed, b->speed) &&
         same_f(a->max_speed, b->max_speed) &&
         same_f(a->gravity_scale, b->gravity_scale) &&
         same_f(a->drag, b->drag) && a->is_homing == b->is_homing &&
         same_e(a->homing_target, b->homing_target) &&
         same_f(a->homing_strength, b->homing_strength) &&
         same_f(a->homing_delay, b->homing_delay) &&
         same_f(a->lifetime, b->lifetime) && same_f(a->age, b->age) &&
         a->behavior == b->behavior &&
         a->penetration_count == b->penetration_count &&
         a->current_penetrations == b->current_penetrations &&
         same_f(a->collision_radius, b->collision_radius) &&
         a->check_terrain == b->check_terrain && same_e(a->source, b->source) &&
         same_f(a->damage, b->damage) && a->damage_type == b->damage_type &&
         same_f(a->knockback, b->knockback) &&
         same_f(a->trail_length, b->trail_length) &&
         a->emit_light == b->emit_light &&
         same_v(a->light_color, b->light_color) &&
         same_f(a->explosion_radius, b->explosion_radius) &&
         same_f(a->explosion_damage, b->explosion_damage) &&
         a->explosion_falloff == b->explosion_falloff &&
         same_v(a->last_position, b->last_position) &&
         a->has_collided == b->has_collided &&
         same_e(a->last_hit_entity, b->last_hit_entity);
}

static bool same_timer(const TimerRef *a, const TimerRef *b) {
  return same_f(a->duration, b->duration) &&
         same_f(a->time_remaining, b->time_remaining) &&
         a->is_active == b->is_active && a->loops == b->loops &&
         same_f(a->elapsed_time, b->elapsed_time);
}

/* ---- operations and their captured outputs ---- */

#define MAX_HB 8
#define MAX_PC 10
#define MAX_TE 16
#define MAX_TIMERS 4
#define MAX_OUT_ENTS 16

typedef struct {
  HitboxComponent hb[MAX_HB];
  ProjectileComponent pc[MAX_PC];
  Entity pe[MAX_PC]; /* spawned projectile entities */
  Entity te[MAX_TE]; /* temporary hitbox entities */
  TimerRef *tm[MAX_TIMERS];
} Side;

typedef enum {
  OP_HB_CREATE,
  OP_HB_TEMP,
  OP_HB_UPDATE,
  OP_HB_ACTIVE,
  OP_RAY,
  OP_QUERY,
  OP_SPAWN,
  OP_PUPDATE,
  OP_FACTORY,
  OP_SETTER,
  OP_PQUERY,
  OP_STATS,
  OP_DEBUG,
  OP_TIMER,
  OP_RESTART
} OpKind;

typedef struct {
  OpKind kind;
  u32 idx; /* slot in the per-side arrays */
  u32 sub; /* variant of the operation */
  u32 n;   /* count, enum value or slot of a stored projectile entity */
  bool flag;
  f32 f[2];
  Vec3 v[2];
} Op;

typedef struct {
  bool b;
  u32 n;
  u32 u1, u2;
  f32 f1;
  Vec3 v1, v2;
  Entity e;
  Entity es[MAX_OUT_ENTS];
  HitboxComponent hb;
  ProjectileComponent pc;
  bool has_tm;
  TimerRef tm;
} Out;

/* The Rust port and the C reference, through one table each. */
typedef struct {
  bool (*h_init)(World *);
  void (*h_shutdown)(void);
  void (*h_update)(World *, f32);
  Entity (*h_temp)(World *, Vec3, Vec3, f32, f32);
  HitboxComponent (*h_sphere)(f32, u32);
  HitboxComponent (*h_box)(Vec3, u32);
  HitboxComponent (*h_capsule)(f32, f32, u32);
  void (*h_activate)(HitboxComponent *);
  void (*h_deactivate)(HitboxComponent *);
  void (*h_set_active)(HitboxComponent *, bool);
  bool (*h_raycast)(const Vec3 *, const Vec3 *, Entity, Vec3 *, Vec3 *,
                    Entity *);
  u32 (*h_query)(const Vec3 *, f32, Entity, Entity *, u32);
  TimerRef *(*t_create)(f32, bool);
  void (*t_update)(TimerRef *, f32);
  void (*t_reset)(TimerRef *);
  void (*t_set_duration)(TimerRef *, f32);
  f32 (*t_progress)(const TimerRef *);
  bool (*t_expired)(const TimerRef *);
  void (*t_destroy)(TimerRef *);
  bool (*p_init)(World *);
  void (*p_shutdown)(void);
  void (*p_update)(World *, f32);
  Entity (*p_spawn)(World *, Vec3, Vec3, f32, Entity, f32);
  ProjectileComponent (*p_create)(Vec3, f32);
  ProjectileComponent (*p_arrow)(Vec3, f32);
  ProjectileComponent (*p_fireball)(Vec3, f32, f32);
  ProjectileComponent (*p_homing)(Vec3, Entity, f32);
  void (*p_set_homing)(ProjectileComponent *, Entity, f32);
  void (*p_set_gravity)(ProjectileComponent *, f32);
  void (*p_set_drag)(ProjectileComponent *, f32);
  void (*p_set_behavior)(ProjectileComponent *, ProjectileBehavior);
  void (*p_set_penetration)(ProjectileComponent *, u32);
  void (*p_set_explosion)(ProjectileComponent *, f32, f32);
  void (*p_set_light)(ProjectileComponent *, bool, Vec3);
  bool (*p_get_active)(Entity);
  Vec3 (*p_get_position)(Entity);
  Vec3 (*p_get_velocity)(Entity);
  f32 (*p_get_age)(Entity);
  void (*p_stats)(u32 *, u32 *, f32 *);
  void (*p_debug)(World *);
  bool (*p_is_init)(void);
} Api;

static const Api c_api = {
    c_ref_hitbox_system_init,
    c_ref_hitbox_system_shutdown,
    c_ref_hitbox_system_update,
    c_ref_hitbox_create_temporary,
    c_ref_hitbox_create_sphere,
    c_ref_hitbox_create_box,
    c_ref_hitbox_create_capsule,
    c_ref_hitbox_activate,
    c_ref_hitbox_deactivate,
    c_ref_hitbox_set_active,
    c_ref_hitbox_system_raycast,
    c_ref_hitbox_system_query_sphere,
    c_ref_hitbox_timer_create,
    c_ref_timer_update,
    c_ref_timer_reset,
    c_ref_timer_set_duration,
    c_ref_timer_get_progress,
    c_ref_timer_is_expired,
    c_ref_timer_destroy,
    c_ref_projectile_system_init,
    c_ref_projectile_system_shutdown,
    c_ref_projectile_system_update,
    c_ref_projectile_spawn,
    c_ref_projectile_create,
    c_ref_projectile_create_arrow,
    c_ref_projectile_create_fireball,
    c_ref_projectile_create_homing,
    c_ref_projectile_set_homing,
    c_ref_projectile_set_gravity,
    c_ref_projectile_set_drag,
    c_ref_projectile_set_behavior,
    c_ref_projectile_set_penetration,
    c_ref_projectile_set_explosion,
    c_ref_projectile_set_light,
    c_ref_projectile_get_active,
    c_ref_projectile_get_position,
    c_ref_projectile_get_velocity,
    c_ref_projectile_get_age,
    c_ref_projectile_get_statistics,
    c_ref_projectile_debug_render,
    c_ref_projectile_is_initialized,
};

static const Api r_api = {
    hitbox_system_init,
    hitbox_system_shutdown,
    hitbox_system_update,
    hitbox_create_temporary,
    hitbox_create_sphere,
    hitbox_create_box,
    hitbox_create_capsule,
    hitbox_activate,
    hitbox_deactivate,
    hitbox_set_active,
    hitbox_system_raycast,
    hitbox_system_query_sphere,
    hitbox_timer_create,
    timer_update,
    timer_reset,
    timer_set_duration,
    timer_get_progress,
    timer_is_expired,
    timer_destroy,
    projectile_system_init,
    projectile_system_shutdown,
    projectile_system_update,
    projectile_spawn,
    projectile_create,
    projectile_create_arrow,
    projectile_create_fireball,
    projectile_create_homing,
    projectile_set_homing,
    projectile_set_gravity,
    projectile_set_drag,
    projectile_set_behavior,
    projectile_set_penetration,
    projectile_set_explosion,
    projectile_set_light,
    projectile_get_active,
    projectile_get_position,
    projectile_get_velocity,
    projectile_get_age,
    projectile_get_statistics,
    projectile_debug_render,
    projectile_is_initialized,
};

static const Api *g_api[2] = {&c_api, &r_api};

/* Per-side state: the worlds, the stored components and the timers. */
static World *g_world[2];
static Side g_st[2];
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

static Vec3 rnd_vec(float lo, float hi) {
  Vec3 v = {rnd_float(lo, hi), rnd_float(lo, hi), rnd_float(lo, hi)};
  return v;
}

/* Time steps: mostly ordinary, sometimes zero, negative, NaN or huge. */
static float rnd_dt(void) {
  switch (below(12)) {
  case 0:
    return 0.0f;
  case 1:
    return -0.25f;
  case 2:
    return NAN;
  case 3:
    return 1.0e6f;
  case 4:
    return 0.5f;
  default:
    return rnd_float(0.0f, 0.2f);
  }
}

static void set_ecs_components(World *w) {
  ecs_register_component_simple(w, "TransformComponent", 40);
  ecs_register_component_simple(w, "HitboxComponent", sizeof(HitboxComponent));
  ecs_register_component_simple(w, "DamageComponent", sizeof(DamageComponent));
  ecs_register_component_simple(w, "ProjectileComponent",
                                sizeof(ProjectileComponent));
}

static Op gen_op(void) {
  Op o;
  memset(&o, 0, sizeof o);
  switch (below(30)) {
  case 0:
  case 1:
    o.kind = OP_HB_CREATE;
    o.idx = below(MAX_HB);
    o.sub = below(3);
    o.n = below(3);
    o.f[0] = rnd_float(-1.0f, 4.0f);
    o.f[1] = rnd_float(-1.0f, 3.0f);
    o.v[0] = rnd_vec(-1.0f, 3.0f);
    break;
  case 2:
    o.kind = OP_HB_TEMP;
    o.idx = below(MAX_TE);
    o.v[0] = rnd_vec(-5.0f, 5.0f);
    o.v[1] = rnd_vec(-1.0f, 1.0f);
    o.f[0] = rnd_float(0.0f, 3.0f);
    o.f[1] = rnd_float(0.0f, 1.0f);
    break;
  case 3:
  case 4:
    o.kind = OP_HB_UPDATE;
    o.f[0] = rnd_dt();
    break;
  case 5:
    o.kind = OP_HB_ACTIVE;
    o.idx = below(MAX_HB);
    o.sub = below(3);
    o.flag = below(2) != 0;
    break;
  case 6:
    o.kind = OP_RAY;
    o.v[0] = rnd_vec(-6.0f, 6.0f);
    o.v[1] = rnd_vec(-6.0f, 6.0f);
    break;
  case 7:
    o.kind = OP_QUERY;
    o.v[0] = rnd_vec(-4.0f, 4.0f);
    o.f[0] = rnd_float(0.0f, 4.0f);
    break;
  case 8:
  case 9:
    o.kind = OP_SPAWN;
    o.idx = below(MAX_PC);
    o.v[0] = rnd_vec(-2.0f, 5.0f);
    o.v[1] = rnd_vec(-1.0f, 1.0f);
    o.f[0] = rnd_float(0.0f, 30.0f);
    o.f[1] = rnd_float(0.0f, 50.0f);
    break;
  case 10:
  case 11:
    o.kind = OP_PUPDATE;
    o.f[0] = rnd_dt();
    break;
  case 12:
    o.kind = OP_FACTORY;
    o.idx = below(MAX_PC);
    o.sub = below(4);
    o.n = below(MAX_PC);
    o.v[0] = rnd_vec(-20.0f, 20.0f);
    o.f[0] = rnd_float(0.0f, 40.0f);
    o.f[1] = rnd_float(0.0f, 5.0f);
    break;
  case 13:
  case 14:
  case 15:
    o.kind = OP_SETTER;
    o.idx = below(MAX_PC);
    o.sub = below(7);
    o.n = below(MAX_PC);
    o.flag = below(2) != 0;
    o.f[0] = rnd_float(-1.0f, 2.0f);
    o.f[1] = rnd_float(-1.0f, 2.0f);
    o.v[0] = rnd_vec(-1.0f, 2.0f);
    break;
  case 16:
    o.kind = OP_PQUERY;
    o.idx = below(MAX_PC);
    break;
  case 17:
    o.kind = OP_STATS;
    break;
  case 18:
    o.kind = OP_DEBUG;
    break;
  case 19:
  case 20:
    o.kind = OP_TIMER;
    o.idx = below(MAX_TIMERS);
    o.sub = below(6);
    o.flag = below(2) != 0;
    o.f[0] = rnd_float(0.0f, 1.0f);
    o.f[1] = rnd_dt();
    break;
  case 21:
    o.kind = OP_RESTART;
    o.sub = below(4);
    break;
  default:
    o.kind = OP_HB_UPDATE;
    o.f[0] = 0.1f;
    break;
  }
  return o;
}

static const char *op_name(OpKind k) {
  switch (k) {
  case OP_HB_CREATE:
    return "hitbox create";
  case OP_HB_TEMP:
    return "temporary hitbox";
  case OP_HB_UPDATE:
    return "hitbox update";
  case OP_HB_ACTIVE:
    return "hitbox activation";
  case OP_RAY:
    return "hitbox raycast";
  case OP_QUERY:
    return "hitbox sphere query";
  case OP_SPAWN:
    return "projectile spawn";
  case OP_PUPDATE:
    return "projectile update";
  case OP_FACTORY:
    return "projectile factory";
  case OP_SETTER:
    return "projectile setter";
  case OP_PQUERY:
    return "projectile query";
  case OP_STATS:
    return "projectile statistics";
  case OP_DEBUG:
    return "projectile debug render";
  case OP_TIMER:
    return "timer";
  case OP_RESTART:
    return "system init/shutdown";
  }
  return "?";
}

/* Runs `o` on side `s`, filling `out` with everything it produced. */
static void do_op(int s, const Op *o, Out *out) {
  const Api *A = g_api[s];
  Side *S = &g_st[s];
  World *W = g_world[s];
  memset(out, 0, sizeof *out);

  switch (o->kind) {
  case OP_HB_CREATE: {
    HitboxComponent h;
    if (o->sub == 0)
      h = A->h_sphere(o->f[0], o->n);
    else if (o->sub == 1)
      h = A->h_box(o->v[0], o->n);
    else
      h = A->h_capsule(o->f[0], o->f[1], o->n);
    S->hb[o->idx] = h;
    out->hb = h;
    break;
  }
  case OP_HB_TEMP:
    out->e = A->h_temp(W, o->v[0], o->v[1], o->f[0], o->f[1]);
    S->te[o->idx] = out->e;
    break;
  case OP_HB_UPDATE:
    A->h_update(W, o->f[0]);
    break;
  case OP_HB_ACTIVE: {
    HitboxComponent *h = &S->hb[o->idx];
    if (o->sub == 0)
      A->h_activate(h);
    else if (o->sub == 1)
      A->h_deactivate(h);
    else
      A->h_set_active(h, o->flag);
    out->hb = *h;
    break;
  }
  case OP_RAY: {
    Vec3 hp = {0.0f, 0.0f, 0.0f};
    Vec3 hn = {0.0f, 0.0f, 0.0f};
    Entity he = ent_zero();
    out->b = A->h_raycast(&o->v[0], &o->v[1], ent_zero(), &hp, &hn, &he);
    out->v1 = hp;
    out->v2 = hn;
    out->e = he;
    break;
  }
  case OP_QUERY: {
    Entity buf[MAX_OUT_ENTS];
    memset(buf, 0, sizeof buf);
    Vec3 c = o->v[0];
    u32 n = A->h_query(&c, o->f[0], ent_zero(), buf, MAX_OUT_ENTS);
    if (n > MAX_OUT_ENTS)
      n = MAX_OUT_ENTS;
    out->n = n;
    memcpy(out->es, buf, sizeof buf);
    break;
  }
  case OP_SPAWN:
    out->e = A->p_spawn(W, o->v[0], o->v[1], o->f[0], ent_zero(), o->f[1]);
    S->pe[o->idx] = out->e;
    break;
  case OP_PUPDATE:
    A->p_update(W, o->f[0]);
    break;
  case OP_FACTORY: {
    ProjectileComponent pc;
    if (o->sub == 0)
      pc = A->p_create(o->v[0], o->f[0]);
    else if (o->sub == 1)
      pc = A->p_arrow(o->v[0], o->f[0]);
    else if (o->sub == 2)
      pc = A->p_fireball(o->v[0], o->f[0], o->f[1]);
    else
      pc = A->p_homing(o->v[0], S->pe[o->n], o->f[0]);
    S->pc[o->idx] = pc;
    out->pc = pc;
    break;
  }
  case OP_SETTER: {
    ProjectileComponent *p = &S->pc[o->idx];
    switch (o->sub) {
    case 0:
      A->p_set_homing(p, S->pe[o->n], o->f[0]);
      break;
    case 1:
      A->p_set_gravity(p, o->f[0]);
      break;
    case 2:
      A->p_set_drag(p, o->f[0]);
      break;
    case 3:
      A->p_set_behavior(p, (ProjectileBehavior)(o->n % 5));
      break;
    case 4:
      A->p_set_penetration(p, o->n);
      break;
    case 5:
      A->p_set_explosion(p, o->f[0], o->f[1]);
      break;
    default:
      A->p_set_light(p, o->flag, o->v[0]);
      break;
    }
    out->pc = *p;
    break;
  }
  case OP_PQUERY: {
    Entity e = S->pe[o->idx];
    out->b = A->p_get_active(e);
    out->v1 = A->p_get_position(e);
    out->v2 = A->p_get_velocity(e);
    out->f1 = A->p_get_age(e);
    break;
  }
  case OP_STATS: {
    u32 active = 0, total = 0;
    f32 avg = 0.0f;
    A->p_stats(&active, &total, &avg);
    out->u1 = active;
    out->u2 = total;
    out->f1 = avg;
    break;
  }
  case OP_DEBUG:
    A->p_debug(W);
    out->b = A->p_is_init();
    break;
  case OP_TIMER: {
    TimerRef **t = &S->tm[o->idx];
    switch (o->sub) {
    case 0:
      if (*t)
        A->t_destroy(*t);
      *t = A->t_create(o->f[0], o->flag);
      break;
    case 1:
      if (*t)
        A->t_update(*t, o->f[1]);
      break;
    case 2:
      if (*t)
        A->t_reset(*t);
      break;
    case 3:
      if (*t)
        A->t_set_duration(*t, o->f[0]);
      break;
    case 4:
      if (*t)
        out->f1 = A->t_progress(*t);
      break;
    default:
      if (*t)
        out->b = A->t_expired(*t);
      break;
    }
    out->has_tm = (*t != NULL);
    if (*t)
      out->tm = **t;
    break;
  }
  case OP_RESTART:
    switch (o->sub) {
    case 0:
      A->h_shutdown();
      break;
    case 1:
      A->p_shutdown();
      break;
    case 2:
      out->b = A->h_init(W);
      break;
    default:
      out->b = A->p_init(W);
      break;
    }
    break;
  }
}

/* Prints every field of a component, for diagnosing a mismatch. */
static void dump_hex(const char *tag, const void *p, size_t n) {
  fprintf(stderr, "%s", tag);
  for (size_t i = 0; i < n; i++)
    fprintf(stderr, "%02x", ((const unsigned char *)p)[i]);
  fprintf(stderr, "\n");
}

static void dump_proj(const char *tag, const ProjectileComponent *p) {
  fprintf(stderr,
          "%s vel=(%a,%a,%a) speed=%a max=%a life=%a age=%a gravity=%a drag=%a "
          "beh=%d pen=%u cur=%u radius=%a terrain=%d dmg=%a dtype=%d kb=%a "
          "trail=%a light=%d lcol=(%a,%a,%a) expl=(%a,%a,%d) last=(%a,%a,%a) "
          "collided=%d homing=%d hstr=%a hdelay=%a\n",
          tag, (double)p->velocity.x, (double)p->velocity.y,
          (double)p->velocity.z, (double)p->speed, (double)p->max_speed,
          (double)p->lifetime, (double)p->age, (double)p->gravity_scale,
          (double)p->drag, (int)p->behavior, p->penetration_count,
          p->current_penetrations, (double)p->collision_radius,
          (int)p->check_terrain, (double)p->damage, (int)p->damage_type,
          (double)p->knockback, (double)p->trail_length, (int)p->emit_light,
          (double)p->light_color.x, (double)p->light_color.y,
          (double)p->light_color.z, (double)p->explosion_radius,
          (double)p->explosion_damage, (int)p->explosion_falloff,
          (double)p->last_position.x, (double)p->last_position.y,
          (double)p->last_position.z, (int)p->has_collided,
          (int)p->is_homing, (double)p->homing_strength,
          (double)p->homing_delay);
  dump_hex(" last_hit_entity=", &p->last_hit_entity, sizeof p->last_hit_entity);
  dump_hex(" homing_target=", &p->homing_target, sizeof p->homing_target);
  dump_hex(" source=", &p->source, sizeof p->source);
}

static void dump_hb(const char *tag, const HitboxComponent *h) {
  fprintf(stderr, "%s shape=%d off=(%a,%a,%a) team=%u active=%d trig=%d dmul=%a "
                  "wpos=(%a,%a,%a) last=%a\n",
          tag, (int)h->shape, (double)h->offset.x, (double)h->offset.y,
          (double)h->offset.z, h->team_id, (int)h->active, (int)h->is_trigger,
          (double)h->damage_multiplier, (double)h->world_position.x,
          (double)h->world_position.y, (double)h->world_position.z,
          (double)h->last_update_time);
  dump_hex(" data=", &h->data, sizeof h->data);
}

static void compare_out(const Out *a, const Out *b) {
  if (g_fail < 6 && !same_proj(&a->pc, &b->pc)) {
    dump_proj("C  pc:", &a->pc);
    dump_proj("R  pc:", &b->pc);
  }
  if (g_fail < 6 && !same_hitbox(&a->hb, &b->hb)) {
    dump_hb("C  hb:", &a->hb);
    dump_hb("R  hb:", &b->hb);
  }
  check(a->b == b->b, "bool result");
  check(a->n == b->n, "count result");
  check(a->u1 == b->u1 && a->u2 == b->u2, "integer outputs");
  check(same_f(a->f1, b->f1), "float output");
  check(same_v(a->v1, b->v1) && same_v(a->v2, b->v2), "vector outputs");
  check(same_e(a->e, b->e), "entity result");
  bool ents_ok = true;
  for (u32 i = 0; i < a->n && i < MAX_OUT_ENTS; i++)
    ents_ok = ents_ok && same_e(a->es[i], b->es[i]);
  check(ents_ok, "query entities");
  check(same_hitbox(&a->hb, &b->hb), "hitbox component");
  check(same_proj(&a->pc, &b->pc), "projectile component");
  check(a->has_tm == b->has_tm && (!a->has_tm || same_timer(&a->tm, &b->tm)),
        "timer");
}

/* Log lines and damage events must agree after every op. */
static void compare_records(void) {
  check(g_rec[0].logs == g_rec[1].logs, "log line count");
  check(g_rec[0].log_hash == g_rec[1].log_hash, "log text");
  check(g_rec[0].damage_calls == g_rec[1].damage_calls, "damage event count");
  check(g_rec[0].damage_hash == g_rec[1].damage_hash, "damage arguments");
}

/* One seeded run: fresh worlds, fresh systems, identical op sequences. */
static void run_seed(uint32_t seed, uint32_t steps) {
  g_seed = seed;
  g_rng = seed * 2654435761u + 1;
  memset(g_rec, 0, sizeof g_rec);
  memset(g_st, 0, sizeof g_st);

  for (int s = 0; s < 2; s++) {
    g_side = s;
    g_world[s] = ecs_world_create(NULL);
    set_ecs_components(g_world[s]);
    g_api[s]->h_init(g_world[s]);
    g_api[s]->p_init(g_world[s]);
  }
  g_side = 0;
  compare_records();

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
    compare_records();
  }

  for (int s = 0; s < 2; s++) {
    g_side = s;
    for (int t = 0; t < MAX_TIMERS; t++) {
      if (g_st[s].tm[t])
        g_api[s]->t_destroy(g_st[s].tm[t]);
      g_st[s].tm[t] = NULL;
    }
    g_api[s]->h_shutdown();
    g_api[s]->p_shutdown();
    ecs_world_destroy(g_world[s]);
  }
  g_side = 0;
}

int main(void) {
  const uint32_t seeds = 40;
  const uint32_t steps = 800;
  for (uint32_t seed = 1; seed <= seeds; seed++)
    run_seed(seed, steps);

  printf("combat parity: %lu checks, %lu mismatches (%u seeds x %u steps)\n",
         g_checks, g_fail, seeds, steps);
  if (PARITY_REPORT_ONLY)
    return 0;
  return g_fail == 0 ? 0 : 1;
}
