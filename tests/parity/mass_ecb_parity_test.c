/*
 * mass_ecb_parity_test.c
 *
 * Runs the original C mass command buffer (src/engine/ecs/mass_ecb.c, built
 * with every mass_ecb_* name renamed to c_ref_mass_ecb_*) and the Rust port
 * (libengine_rs, rust/engine_ecs/src/mass_ecb.rs) on the same random command
 * batches. Each side records into its own buffer over its own world (both
 * worlds are the Rust ECS, which ecs_parity_test checks against ecs.c), then
 * plays back, clears or is destroyed. After every playback the two worlds
 * must hold the same entities (id, generation, validity) with the same
 * components and values, and the placeholder entities returned by
 * mass_ecb_create_entity must match.
 *
 * Inputs avoid what the C code or the ECS cannot handle: a batch stays within
 * the 1024 commands C allocates up front (C leaves the slots realloc adds
 * uninitialised and later frees them), component ids are registered ones,
 * and after the first destroy a seed only records creates and destroys,
 * never adds, sets or removes, which can move entities between archetypes
 * (ecs_destroy_entity leaves the entity in its archetype; see
 * ecs_parity_test.c).
 */

#include "core/logging/unified_logger.h"
#include "ecs/ecs.h"
#include "ecs/mass_ecb.h"

#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifndef PARITY_REPORT_ONLY
#define PARITY_REPORT_ONLY 0
#endif

#define SEEDS 60
#define BATCHES 60

MassCommandBuffer *c_ref_mass_ecb_create(World *world);
void c_ref_mass_ecb_destroy(MassCommandBuffer *buffer);
Entity c_ref_mass_ecb_create_entity(MassCommandBuffer *buffer);
void c_ref_mass_ecb_destroy_entity(MassCommandBuffer *buffer, Entity entity);
void c_ref_mass_ecb_add_component(MassCommandBuffer *buffer, Entity entity,
                                  ECSComponentID component_id,
                                  const void *data);
void c_ref_mass_ecb_remove_component(MassCommandBuffer *buffer, Entity entity,
                                     ECSComponentID component_id);
void c_ref_mass_ecb_set_component(MassCommandBuffer *buffer, Entity entity,
                                  ECSComponentID component_id,
                                  const void *data);
void c_ref_mass_ecb_playback(MassCommandBuffer *buffer);
void c_ref_mass_ecb_clear(MassCommandBuffer *buffer);

/* The ECS logs through the unified logger; the driver drops the text. */
void unified_logger_log(LogLevel level, LogCategory category, const char *file,
                        int line, const char *function, const char *format,
                        ...) {
  (void)level;
  (void)category;
  (void)file;
  (void)line;
  (void)function;
  (void)format;
}

static uint64_t g_rng;
static unsigned long g_checks, g_mismatches;
static int g_seed, g_batch;

static uint32_t next_u32(void) {
  g_rng ^= g_rng << 13;
  g_rng ^= g_rng >> 7;
  g_rng ^= g_rng << 17;
  return (uint32_t)(g_rng >> 16);
}

static uint32_t below(uint32_t n) { return n ? next_u32() % n : 0; }

static void same(long long c, long long r, const char *what, long long id) {
  g_checks++;
  if (c != r) {
    g_mismatches++;
    if (g_mismatches <= 40)
      fprintf(stderr,
              "MISMATCH seed %d batch %d: %s (entity %lld): C %lld, Rust %lld\n",
              g_seed, g_batch, what, id, c, r);
  }
}

static uint32_t entity_bits(Entity e) {
  uint32_t b;
  memcpy(&b, &e, sizeof b);
  return b;
}

/* Component types: a 12-byte value, a 4-byte value, a 1-byte value. */
#define COMPONENTS 3
static const u32 SIZES[COMPONENTS] = {12, 4, 1};
static const char *const NAMES[COMPONENTS] = {"Vec3", "Health", "Flag"};

typedef struct {
  World *world;
  ECSComponentID ids[COMPONENTS];
} Side;

static void side_init(Side *s) {
  s->world = ecs_world_create(NULL);
  for (int i = 0; i < COMPONENTS; i++)
    s->ids[i] = ecs_register_component_simple(s->world, NAMES[i], SIZES[i]);
}

/* Every entity id up to the highest ever issued: same validity, bits,
 * components and component bytes. */
static void compare_worlds(Side *c, Side *r) {
  same(c->world->entity_count, r->world->entity_count, "entity_count", -1);
  u32 max_c = ecs_get_max_entity_id(c->world);
  u32 max_r = ecs_get_max_entity_id(r->world);
  same(max_c, max_r, "max entity id", -1);
  for (u32 id = 0; id <= max_c && id <= max_r; id++) {
    Entity ec = ecs_get_entity_by_id(c->world, id);
    Entity er = ecs_get_entity_by_id(r->world, id);
    same(entity_bits(ec), entity_bits(er), "entity bits", id);
    bool vc = ecs_is_valid(c->world, ec), vr = ecs_is_valid(r->world, er);
    same(vc, vr, "valid", id);
    if (!vc || !vr)
      continue;
    for (int k = 0; k < COMPONENTS; k++) {
      bool hc = ecs_has_component(c->world, ec, c->ids[k]);
      bool hr = ecs_has_component(r->world, er, r->ids[k]);
      same(hc, hr, NAMES[k], id);
      if (hc && hr) {
        const unsigned char *pc = ecs_get_component(c->world, ec, c->ids[k]);
        const unsigned char *pr = ecs_get_component(r->world, er, r->ids[k]);
        same(pc != NULL, pr != NULL, "component pointer", id);
        if (pc && pr)
          same(memcmp(pc, pr, SIZES[k]) != 0, 0, "component bytes", id);
      }
    }
  }
}

/* An entity to target: a live one, a stale generation, an id never issued
 * or the placeholder {0, 0}. Picked on the C world; the Rust world has the
 * same ids when the two agree. */
static Entity pick_entity(Side *c) {
  u32 max = ecs_get_max_entity_id(c->world);
  switch (below(8)) {
  case 0:
    return ecs_get_entity_by_id(c->world, 0);
  case 1: {
    Entity e = ecs_get_entity_by_id(c->world, 1 + below(max + 1));
    Entity stale;
    uint32_t b = entity_bits(e) + (1u << 24);
    memcpy(&stale, &b, sizeof stale);
    return stale;
  }
  case 2:
    return ecs_get_entity_by_id(c->world, max + 1 + below(5));
  default:
    return ecs_get_entity_by_id(c->world, max ? 1 + below(max) : 0);
  }
}

static void run_seed(void) {
  Side c, r;
  side_init(&c);
  side_init(&r);
  MassCommandBuffer *bc = c_ref_mass_ecb_create(c.world);
  MassCommandBuffer *br = mass_ecb_create(r.world);
  bool destroyed = false;
  unsigned char value[16];

  for (g_batch = 0; g_batch < BATCHES; g_batch++) {
    int n = (int)below(below(4) ? 40 : 1000);
    for (int i = 0; i < n; i++) {
      Entity e = pick_entity(&c);
      int k = (int)below(COMPONENTS);
      for (unsigned j = 0; j < sizeof value; j++)
        value[j] = (unsigned char)next_u32();
      const void *data = below(6) ? value : NULL;
      /* ecs_set_component is an add, so after a destroy only creates and
       * destroys are recorded. */
      switch (destroyed ? (below(2) ? 0 : 2) : (int)below(6)) {
      case 0:
        same(entity_bits(c_ref_mass_ecb_create_entity(bc)),
             entity_bits(mass_ecb_create_entity(br)), "placeholder", -1);
        break;
      case 1:
        c_ref_mass_ecb_set_component(bc, e, c.ids[k], data);
        mass_ecb_set_component(br, e, r.ids[k], data);
        break;
      case 2:
        if (below(4) == 0) {
          c_ref_mass_ecb_destroy_entity(bc, e);
          mass_ecb_destroy_entity(br, e);
          destroyed = true;
        }
        break;
      case 3:
      case 4:
        c_ref_mass_ecb_add_component(bc, e, c.ids[k], data);
        mass_ecb_add_component(br, e, r.ids[k], data);
        break;
      default:
        c_ref_mass_ecb_remove_component(bc, e, c.ids[k]);
        mass_ecb_remove_component(br, e, r.ids[k]);
        break;
      }
    }
    switch (below(10)) {
    case 0:
      /* dropped unplayed */
      c_ref_mass_ecb_clear(bc);
      mass_ecb_clear(br);
      break;
    case 1:
      /* destroyed with commands pending, then a fresh buffer */
      c_ref_mass_ecb_destroy(bc);
      mass_ecb_destroy(br);
      bc = c_ref_mass_ecb_create(c.world);
      br = mass_ecb_create(r.world);
      break;
    default:
      c_ref_mass_ecb_playback(bc);
      mass_ecb_playback(br);
      /* a second playback of the now empty buffer changes nothing */
      c_ref_mass_ecb_playback(bc);
      mass_ecb_playback(br);
      break;
    }
    compare_worlds(&c, &r);
  }
  c_ref_mass_ecb_destroy(bc);
  mass_ecb_destroy(br);
  c_ref_mass_ecb_destroy(NULL);
  mass_ecb_destroy(NULL);
  ecs_world_destroy(c.world);
  ecs_world_destroy(r.world);
}

int main(void) {
  for (g_seed = 0; g_seed < SEEDS; g_seed++) {
    g_rng = 0x2545F4914F6CDD1Dull ^ ((uint64_t)g_seed * 0x9E3779B97F4A7C15ull);
    if (!g_rng)
      g_rng = 1;
    run_seed();
  }
  printf("mass_ecb parity: %d seeds x %d batches, %lu checks, %lu mismatches\n",
         SEEDS, BATCHES, g_checks, g_mismatches);
  if (g_mismatches && !PARITY_REPORT_ONLY) {
    printf("FAIL\n");
    return 1;
  }
  printf("PASS\n");
  return 0;
}
