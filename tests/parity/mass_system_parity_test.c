/*
 * mass_system_parity_test.c
 *
 * Runs the original C mass system (src/engine/ecs/mass_system.c, built with
 * its exported names renamed to c_ref_*) and the Rust port (libengine_rs,
 * rust/engine_ecs_mass_system) side by side. Both keep one global system, so
 * each seed drives the two with the same random operations: init (capacities
 * 0 to 48, including re-init over a live system), shutdown (also twice),
 * spawn (past capacity too; random padding lanes in the input vectors),
 * set_target (valid and unknown ids; targets near and far, so the 0.1 m
 * arrive radius is hit both ways) and update (dt negative, zero, tiny,
 * ordinary and long, so the blend clamp is hit on both ends).
 *
 * After every op the driver compares the return value and, for every id from
 * 0 to capacity + 2, whether a transform exists and, when it does, its
 * position, rotation, velocity (all four lanes) and scale bit for bit. The
 * system does not expose its movement fragments; they are checked through
 * their effect on later updates.
 *
 * Not compared: allocation failure (C crashes on the first spawn; the Rust
 * port stays empty) and the leak on re-init.
 */

#include "ecs/mass_system.h"

#include <stdint.h>
#include <stdio.h>
#include <string.h>

#ifndef PARITY_REPORT_ONLY
#define PARITY_REPORT_ONLY 0
#endif

void c_ref_mass_system_init(u32 max_entities);
void c_ref_mass_system_shutdown(void);
MassEntity c_ref_mass_entity_spawn(Vec3 position, Vec3 velocity);
void c_ref_mass_system_update(float dt);
const MassFragment_Transform *c_ref_mass_entity_get_transform(MassEntity e);
void c_ref_mass_entity_set_target(MassEntity entity, Vec3 target);

#define SEEDS 200
#define OPS 1500
#define MAX_CAP 48

static uint64_t g_rng;
static unsigned long g_checks, g_mismatches;
static int g_seed, g_step;
static const char *g_op = "";
static u32 g_cap; /* capacity of the last init, 0 after shutdown */
static unsigned long g_rotated;

static uint32_t next_u32(void) {
  g_rng ^= g_rng << 13;
  g_rng ^= g_rng >> 7;
  g_rng ^= g_rng << 17;
  return (uint32_t)(g_rng >> 16);
}

static uint32_t below(uint32_t n) { return n ? next_u32() % n : 0; }

/* Uniform in [lo, hi). */
static float frand(float lo, float hi) {
  return lo + (hi - lo) * ((float)(next_u32() & 0xFFFFFF) / 16777216.0f);
}

static void mismatch(const char *what, unsigned long long c,
                     unsigned long long r) {
  g_mismatches++;
  if (g_mismatches <= 40)
    printf("MISMATCH seed %d step %d (%s) %s: C %llx, Rust %llx\n", g_seed,
           g_step, g_op, what, c, r);
}

static void same_u64(unsigned long long c, unsigned long long r,
                     const char *what) {
  g_checks++;
  if (c != r)
    mismatch(what, c, r);
}

static uint32_t bits(float f) {
  uint32_t u;
  memcpy(&u, &f, sizeof u);
  return u;
}

static void same_lanes(const float *c, const float *r, int n,
                       const char *what) {
  int i;
  for (i = 0; i < n; i++)
    same_u64(bits(c[i]), bits(r[i]), what);
}

static Vec3 rand_vec(float span) {
  Vec3 v;
  v.x = frand(-span, span);
  v.y = frand(-span, span);
  v.z = frand(-span, span);
  /* The padding lane is stored as passed by spawn and set_target. */
  v._w = below(4) == 0 ? frand(-9.0f, 9.0f) : 0.0f;
  return v;
}

/* A point near entity e's current position (C side), or anywhere. */
static Vec3 rand_target(MassEntity e) {
  const MassFragment_Transform *t = c_ref_mass_entity_get_transform(e);
  Vec3 v = rand_vec(40.0f);
  if (t && below(3) == 0) {
    float r = below(2) ? 0.12f : 0.08f; /* either side of the 0.1 radius */
    v.x = t->position.x + frand(-r, r);
    v.y = t->position.y + frand(-r, r);
    v.z = t->position.z + frand(-r, r);
  } else if (below(8) == 0) {
    v.y = 0.0f; /* in the horizontal plane */
  }
  return v;
}

static float rand_dt(void) {
  switch (below(8)) {
  case 0:
    return 0.0f;
  case 1:
    return -frand(0.0f, 0.5f);
  case 2:
    return frand(0.0f, 1e-4f);
  case 3:
    return frand(0.2f, 3.0f); /* blend clamps to 1 */
  default:
    return frand(0.001f, 0.1f);
  }
}

static void compare_state(void) {
  u32 id;
  for (id = 0; id < g_cap + 3; id++) {
    const MassFragment_Transform *c = c_ref_mass_entity_get_transform(id);
    const MassFragment_Transform *r = mass_entity_get_transform(id);
    same_u64(c != NULL, r != NULL, "transform exists");
    if (!c || !r)
      continue;
    same_lanes(c->position.e, r->position.e, 4, "position");
    same_lanes(c->rotation.data, r->rotation.data, 4, "rotation");
    same_lanes(c->velocity.e, r->velocity.e, 4, "velocity");
    same_lanes(&c->scale, &r->scale, 1, "scale");
    if (c->rotation.w != 1.0f)
      g_rotated++;
  }
}

static void run_seed(int seed) {
  g_seed = seed;
  g_rng = 0x9E3779B97F4A7C15ull ^ ((uint64_t)seed * 0x100000001B3ull);
  next_u32();
  /* Seed 0 starts with no init: spawn and update on an empty system. */
  if (seed != 0) {
    g_cap = 1 + below(MAX_CAP);
    c_ref_mass_system_init(g_cap);
    mass_system_init(g_cap);
  }
  for (g_step = 0; g_step < OPS; g_step++) {
    u32 k = below(100);
    if (k < 2) {
      g_op = "init";
      g_cap = below(4) == 0 ? below(3) : below(MAX_CAP + 1);
      c_ref_mass_system_init(g_cap);
      mass_system_init(g_cap);
    } else if (k < 4) {
      g_op = "shutdown";
      c_ref_mass_system_shutdown();
      mass_system_shutdown();
      if (below(2)) {
        c_ref_mass_system_shutdown();
        mass_system_shutdown();
      }
      g_cap = 0;
    } else if (k < 30) {
      Vec3 p = rand_vec(30.0f), v = rand_vec(3.0f);
      g_op = "spawn";
      if (below(5) == 0)
        v = vec3_zero();
      same_u64(c_ref_mass_entity_spawn(p, v), mass_entity_spawn(p, v),
               "spawn id");
    } else if (k < 55) {
      MassEntity e = below(g_cap + 3);
      Vec3 t;
      g_op = "set_target";
      if (below(20) == 0)
        e = 0xFFFFFFFFu - below(2);
      t = rand_target(e);
      c_ref_mass_entity_set_target(e, t);
      mass_entity_set_target(e, t);
    } else {
      float dt = rand_dt();
      int n = 1 + (int)below(4), i;
      g_op = "update";
      for (i = 0; i < n; i++) {
        c_ref_mass_system_update(dt);
        mass_system_update(dt);
      }
    }
    compare_state();
  }
  c_ref_mass_system_shutdown();
  mass_system_shutdown();
  g_cap = 0;
}

int main(void) {
  int seed;
  for (seed = 0; seed < SEEDS; seed++)
    run_seed(seed);
  printf("mass_system parity: %lu checks, %lu mismatches, %lu rotated "
         "transforms seen (%d seeds x %d ops)\n",
         g_checks, g_mismatches, g_rotated, SEEDS, OPS);
  if (PARITY_REPORT_ONLY)
    return 0;
  return g_mismatches ? 1 : 0;
}
