/*
 * mesh_primitives_parity_test.c
 *
 * Runs the original C generators (src/engine/geometry/mesh_primitives.c,
 * built with every mesh_create_* renamed to c_ref_*) and the Rust port
 * (libengine_rs, rust/engine_geometry_mesh_primitives) on the same inputs
 * and compares the results:
 *  - NULL versus non-NULL;
 *  - every byte of mesh_t except the three array pointers (name, counts,
 *    capacities, submesh_count and the zeroed rest);
 *  - every byte of the single submesh_t;
 *  - every vertex: position, normal and tangent (all four lanes, so the _w
 *    padding of Vec3 must be 0 on both sides) and texcoord x, y, compared by
 *    bits (any NaN equals any NaN). The 8 bytes after texcoord.y are union
 *    padding that C leaves unspecified, so they are not compared;
 *  - every index.
 * Inputs: hand-picked edge values (0, -0, denormals, huge, inf, NaN, the
 * rejection boundaries) plus random sizes and segment counts from a fixed
 * xorshift seed. Segment counts stay small enough that the C reference does
 * not wrap its u32 vertex counts (it writes out of bounds when it does).
 */

#include "geometry/mesh_primitives.h"

#include <math.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifndef PARITY_REPORT_ONLY
#define PARITY_REPORT_ONLY 0
#endif

#define RANDOM_ROUNDS 600

mesh_t *c_ref_mesh_create_cube(f32 size);
mesh_t *c_ref_mesh_create_sphere(f32 radius, u32 segments);
mesh_t *c_ref_mesh_create_cylinder(f32 radius, f32 height, u32 segments);
mesh_t *c_ref_mesh_create_plane(f32 width, f32 depth, u32 subdivisions);
mesh_t *c_ref_mesh_create_cone(f32 radius, f32 height, u32 segments);
mesh_t *c_ref_mesh_create_torus(f32 major_radius, f32 minor_radius,
                                u32 major_segments, u32 minor_segments);

/* The Rust side mirrors this layout; pin it here too. */
_Static_assert(sizeof(geometry_vertex_t) == 64, "geometry_vertex_t size");
_Static_assert(sizeof(submesh_t) == 96, "submesh_t size");
_Static_assert(sizeof(mesh_t) == 416, "mesh_t size");
_Static_assert(offsetof(mesh_t, vertices) == 72, "mesh_t.vertices");
_Static_assert(offsetof(mesh_t, indices) == 88, "mesh_t.indices");
_Static_assert(offsetof(mesh_t, submeshes) == 104, "mesh_t.submeshes");
_Static_assert(offsetof(mesh_t, bounds) == 288, "mesh_t.bounds");
_Static_assert(offsetof(mesh_t, last_accessed_frame) == 408,
               "mesh_t.last_accessed_frame");

static uint64_t g_rng = 0x9E3779B97F4A7C15ull;
static unsigned long g_checks, g_mismatches, g_meshes, g_nulls;
static char g_case[128];

static uint32_t next_u32(void) {
  g_rng ^= g_rng << 13;
  g_rng ^= g_rng >> 7;
  g_rng ^= g_rng << 17;
  return (uint32_t)(g_rng >> 16);
}

static uint32_t below(uint32_t n) { return n ? next_u32() % n : 0; }

static float bits_to_f(uint32_t u) {
  float f;
  memcpy(&f, &u, 4);
  return f;
}

static uint32_t f_to_bits(float f) {
  uint32_t u;
  memcpy(&u, &f, 4);
  return u;
}

/* A size argument: mostly ordinary values, sometimes an edge value or raw bits. */
static float rand_size(void) {
  static const float edges[] = {0.0f,   -0.0f,  1.0f,     -1.0f,  0.5f,
                                1e-38f, 1e-45f, 3.0e38f,  1e20f,  -1e-30f,
                                INFINITY, -INFINITY, NAN, 1e-7f, 7.25f};
  switch (below(8)) {
  case 0:
    return edges[below(sizeof edges / sizeof edges[0])];
  case 1:
    return bits_to_f(next_u32());
  case 2:
    return -(float)(next_u32() % 100000) / 1000.0f;
  default:
    return (float)(next_u32() % 1000000) / 10000.0f + 1e-3f;
  }
}

static void mismatch(const char *what, unsigned long i, uint32_t c,
                     uint32_t r) {
  g_mismatches++;
  if (g_mismatches <= 40)
    fprintf(stderr, "MISMATCH %s: %s[%lu]: C 0x%08x, Rust 0x%08x\n", g_case,
            what, i, c, r);
}

static void same_f(float c, float r, const char *what, unsigned long i) {
  g_checks++;
  if (isnan(c) && isnan(r))
    return;
  if (f_to_bits(c) != f_to_bits(r))
    mismatch(what, i, f_to_bits(c), f_to_bits(r));
}

static void same_u(uint32_t c, uint32_t r, const char *what, unsigned long i) {
  g_checks++;
  if (c != r)
    mismatch(what, i, c, r);
}

static void same_bytes(const void *c, const void *r, size_t n,
                       const char *what) {
  const unsigned char *a = c, *b = r;
  for (size_t i = 0; i < n; i++)
    same_u(a[i], b[i], what, (unsigned long)i);
}

static void destroy(mesh_t *m) {
  if (!m)
    return;
  free(m->vertices);
  free(m->indices);
  free(m->submeshes);
  free(m);
}

static void compare(mesh_t *c, mesh_t *r) {
  same_u(c != NULL, r != NULL, "non-NULL", 0);
  if (!c || !r) {
    if (!c && !r)
      g_nulls++;
    destroy(c);
    destroy(r);
    return;
  }
  g_meshes++;

  mesh_t hc = *c, hr = *r;
  hc.vertices = hr.vertices = NULL;
  hc.indices = hr.indices = NULL;
  hc.submeshes = hr.submeshes = NULL;
  same_bytes(&hc, &hr, sizeof hc, "mesh_t byte");
  same_u(c->submeshes != NULL, r->submeshes != NULL, "submeshes", 0);
  if (c->submeshes && r->submeshes)
    same_bytes(c->submeshes, r->submeshes, sizeof(submesh_t), "submesh byte");

  if (c->vertex_count == r->vertex_count) {
    for (u32 i = 0; i < c->vertex_count; i++) {
      const geometry_vertex_t *a = &c->vertices[i], *b = &r->vertices[i];
      for (int k = 0; k < 4; k++) {
        same_f(a->position.e[k], b->position.e[k], "position", i * 4 + k);
        same_f(a->normal.e[k], b->normal.e[k], "normal", i * 4 + k);
        same_f(a->tangent.e[k], b->tangent.e[k], "tangent", i * 4 + k);
      }
      same_f(a->texcoord.x, b->texcoord.x, "texcoord.x", i);
      same_f(a->texcoord.y, b->texcoord.y, "texcoord.y", i);
    }
  }
  if (c->index_count == r->index_count) {
    for (u32 i = 0; i < c->index_count; i++)
      same_u(c->indices[i], r->indices[i], "index", i);
  }
  destroy(c);
  destroy(r);
}

static void run_cube(float size) {
  snprintf(g_case, sizeof g_case, "cube(%a)", size);
  compare(c_ref_mesh_create_cube(size), mesh_create_cube(size));
}

static void run_sphere(float radius, u32 seg) {
  snprintf(g_case, sizeof g_case, "sphere(%a, %u)", radius, seg);
  compare(c_ref_mesh_create_sphere(radius, seg), mesh_create_sphere(radius, seg));
}

static void run_cylinder(float radius, float height, u32 seg) {
  snprintf(g_case, sizeof g_case, "cylinder(%a, %a, %u)", radius, height, seg);
  compare(c_ref_mesh_create_cylinder(radius, height, seg),
          mesh_create_cylinder(radius, height, seg));
}

static void run_plane(float w, float d, u32 sub) {
  snprintf(g_case, sizeof g_case, "plane(%a, %a, %u)", w, d, sub);
  compare(c_ref_mesh_create_plane(w, d, sub), mesh_create_plane(w, d, sub));
}

static void run_cone(float radius, float height, u32 seg) {
  snprintf(g_case, sizeof g_case, "cone(%a, %a, %u)", radius, height, seg);
  compare(c_ref_mesh_create_cone(radius, height, seg),
          mesh_create_cone(radius, height, seg));
}

static void run_torus(float major, float minor, u32 a, u32 b) {
  snprintf(g_case, sizeof g_case, "torus(%a, %a, %u, %u)", major, minor, a, b);
  compare(c_ref_mesh_create_torus(major, minor, a, b),
          mesh_create_torus(major, minor, a, b));
}

int main(void) {
  static const float fixed[] = {0.0f,  -0.0f,  1.0f,     2.0f,     -1.0f,
                                0.25f, 1e-38f, 1e-45f,   3.0e38f,  INFINITY,
                                -INFINITY, NAN, 1e-7f,  123.456f, 0.001f};
  const size_t nf = sizeof fixed / sizeof fixed[0];

  /* Every fixed value through every float argument. */
  for (size_t i = 0; i < nf; i++) {
    run_cube(fixed[i]);
    run_sphere(fixed[i], 6);
    run_cylinder(fixed[i], 2.0f, 7);
    run_cylinder(1.5f, fixed[i], 7);
    run_plane(fixed[i], 2.0f, 3);
    run_plane(4.0f, fixed[i], 3);
    run_cone(fixed[i], 3.0f, 9);
    run_cone(1.0f, fixed[i], 9);
    run_torus(fixed[i], 0.25f, 8, 6);
    run_torus(1.0f, fixed[i], 8, 6);
  }

  /* Segment-count sweeps, including the rejected 0..2. */
  for (u32 s = 0; s <= 64; s++) {
    run_sphere(1.0f, s);
    run_sphere(2.5f, s);
    run_cylinder(1.0f, 2.0f, s);
    run_cone(0.75f, 3.0f, s);
    run_plane(4.0f, 2.0f, s);
  }
  for (u32 s = 65; s <= 400; s += 7) {
    run_cylinder(3.0f, 1.0f, s);
    run_cone(3.0f, 1.0f, s);
    run_plane(10.0f, 10.0f, s);
  }
  for (u32 a = 0; a <= 24; a++)
    for (u32 b = 0; b <= 24; b++)
      run_torus(1.0f, 0.3f, a, b);
  run_sphere(1.0f, 200);
  run_torus(5.0f, 1.0f, 300, 100);

  /* Random sizes and counts. */
  for (int round = 0; round < RANDOM_ROUNDS; round++) {
    run_cube(rand_size());
    run_sphere(rand_size(), below(48));
    run_cylinder(rand_size(), rand_size(), below(96));
    run_plane(rand_size(), rand_size(), below(48));
    run_cone(rand_size(), rand_size(), below(96));
    run_torus(rand_size(), rand_size(), below(40), below(40));
  }

  printf("mesh_primitives parity: %lu checks, %lu meshes compared, %lu NULL "
         "pairs, %lu mismatches\n",
         g_checks, g_meshes, g_nulls, g_mismatches);
  if (g_mismatches && !PARITY_REPORT_ONLY) {
    printf("FAIL\n");
    return 1;
  }
  printf("PASS\n");
  return 0;
}
