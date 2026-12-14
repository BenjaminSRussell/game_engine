/*
 * geometry_mesh_parity_test.c
 *
 * Runs the original C mesh container (src/engine/geometry/mesh.c, built with
 * every exported mesh_* function renamed to c_ref_*) and the Rust port
 * (libengine_rs, rust/engine_geometry_mesh) side by side. Each round creates
 * one mesh on each side with the same name and applies the same random
 * sequence of operations to both. After every operation it compares:
 *  - every 32-bit word of mesh_t except the three array pointers (name, id,
 *    flags, counts, capacities, LOD and material tables, GPU handles, ref
 *    count and the zeroed rest); the 64-byte bounds block is compared as
 *    floats by bits (any NaN equals any NaN);
 *  - every vertex up to vertex_capacity, all 16 float lanes by bits (NaN
 *    equals NaN). The inputs are fully defined bytes and the C code only ever
 *    writes whole Vec3/Vec4 values or x/y/z lanes, so no lane is unspecified;
 *  - every index up to index_capacity;
 *  - every submesh up to submesh_count (its five u32 fields and the 13 bounds
 *    floats; the struct padding is not compared);
 *  - return values (mesh_validate, mesh_upload) and everything the call
 *    printed to stdout (captured per call by redirecting fd 1 to a file).
 * Inputs: names (NULL, empty, 63/64/100 bytes, random bytes), buffer sizes,
 * vertex data with edge floats (0, -0, denormals, huge, inf, NaN), in-range,
 * out-of-range and huge indices, offsets on both sides of the capacity,
 * submeshes with bad ranges and material slots, and NULL meshes/pointers,
 * from a fixed xorshift seed. Offsets whose sum with the count wraps u32 are
 * not generated: C writes out of bounds there (the port rejects them; see
 * rust/engine_geometry_mesh/src/lib.rs).
 */

#include "geometry/mesh.h"

#include <fcntl.h>
#include <math.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#ifdef _WIN32
#include <io.h>
#define dup _dup
#define dup2 _dup2
#define close _close
#define fileno _fileno
#else
#include <unistd.h>
#endif

#ifndef PARITY_REPORT_ONLY
#define PARITY_REPORT_ONLY 0
#endif

#define ROUNDS 500
#define OPS_PER_ROUND 48
#define CAPTURE_PATH "geometry_mesh_parity_stdout.tmp"

mesh_t *c_ref_mesh_create(const char *name);
void c_ref_mesh_destroy(mesh_t *mesh);
void c_ref_mesh_allocate_buffers(mesh_t *mesh, u32 vertex_count,
                                 u32 index_count);
void c_ref_mesh_set_vertices(mesh_t *mesh, const geometry_vertex_t *vertices,
                             u32 count, u32 offset);
void c_ref_mesh_set_indices(mesh_t *mesh, const u32 *indices, u32 count,
                            u32 offset);
void c_ref_mesh_add_submesh(mesh_t *mesh, submesh_t submesh);
void c_ref_mesh_clear_submeshes(mesh_t *mesh);
void c_ref_mesh_set_material(mesh_t *mesh, u32 slot, u32 material_id);
void c_ref_mesh_calculate_bounds(mesh_t *mesh);
void c_ref_mesh_calculate_normals(mesh_t *mesh);
void c_ref_mesh_calculate_tangents(mesh_t *mesh);
bool c_ref_mesh_upload(mesh_t *mesh);
void c_ref_mesh_unload(mesh_t *mesh);
void c_ref_mesh_print_stats(const mesh_t *mesh);
bool c_ref_mesh_validate(const mesh_t *mesh);

/* The Rust side mirrors this layout; pin it here too. */
_Static_assert(sizeof(geometry_vertex_t) == 64, "geometry_vertex_t size");
_Static_assert(sizeof(submesh_t) == 96, "submesh_t size");
_Static_assert(offsetof(submesh_t, bounds) == 32, "submesh_t.bounds");
_Static_assert(sizeof(mesh_t) == 416, "mesh_t size");
_Static_assert(offsetof(mesh_t, vertices) == 72, "mesh_t.vertices");
_Static_assert(offsetof(mesh_t, indices) == 88, "mesh_t.indices");
_Static_assert(offsetof(mesh_t, submeshes) == 104, "mesh_t.submeshes");
_Static_assert(offsetof(mesh_t, bounds) == 288, "mesh_t.bounds");
_Static_assert(offsetof(mesh_t, ref_count) == 400, "mesh_t.ref_count");
_Static_assert(offsetof(mesh_t, last_accessed_frame) == 408,
               "mesh_t.last_accessed_frame");

static uint64_t g_rng = 0x2545F4914F6CDD1Dull;
static unsigned long g_checks, g_mismatches, g_ops, g_rounds, g_out_bytes;
static char g_case[160];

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

static int is_nan_bits(uint32_t u) {
  return (u & 0x7f800000u) == 0x7f800000u && (u & 0x007fffffu) != 0;
}

static void mismatch(const char *what, unsigned long i, uint32_t c,
                     uint32_t r) {
  g_mismatches++;
  if (g_mismatches <= 40)
    fprintf(stderr, "MISMATCH %s: %s[%lu]: C 0x%08x, Rust 0x%08x\n", g_case,
            what, i, c, r);
}

static void same_u(uint32_t c, uint32_t r, const char *what, unsigned long i) {
  g_checks++;
  if (c != r)
    mismatch(what, i, c, r);
}

/* Float words by bits; any NaN equals any NaN. */
static void same_fw(uint32_t c, uint32_t r, const char *what,
                    unsigned long i) {
  g_checks++;
  if (is_nan_bits(c) && is_nan_bits(r))
    return;
  if (c != r)
    mismatch(what, i, c, r);
}

static void words(const void *p, size_t off, uint32_t *out) {
  memcpy(out, (const unsigned char *)p + off, 4);
}

/* ---- stdout capture ---------------------------------------------------- */

static int g_saved_fd = -1;
static FILE *g_cap;

static void cap_begin(void) {
  fflush(stdout);
  g_cap = fopen(CAPTURE_PATH, "w+b");
  if (!g_cap) {
    fprintf(stderr, "cannot open %s\n", CAPTURE_PATH);
    exit(2);
  }
  g_saved_fd = dup(1);
  dup2(fileno(g_cap), 1);
}

static size_t cap_end(char *buf, size_t cap) {
  fflush(stdout);
  dup2(g_saved_fd, 1);
  close(g_saved_fd);
  fseek(g_cap, 0, SEEK_SET);
  size_t n = fread(buf, 1, cap - 1, g_cap);
  buf[n] = '\0';
  fclose(g_cap);
  return n;
}

static char g_out_c[16384], g_out_r[16384];

static void same_output(size_t nc, size_t nr) {
  g_checks++;
  g_out_bytes += nc;
  if (nc != nr || memcmp(g_out_c, g_out_r, nc) != 0) {
    g_mismatches++;
    if (g_mismatches <= 40)
      fprintf(stderr, "MISMATCH %s: stdout\n--- C ---\n%s--- Rust ---\n%s---\n",
              g_case, g_out_c, g_out_r);
  }
}

/* Runs STMT_C and STMT_R each with stdout captured, then compares output. */
#define BOTH(STMT_C, STMT_R)                                                   \
  do {                                                                         \
    size_t nc_, nr_;                                                           \
    cap_begin();                                                               \
    STMT_C;                                                                    \
    nc_ = cap_end(g_out_c, sizeof g_out_c);                                    \
    cap_begin();                                                               \
    STMT_R;                                                                    \
    nr_ = cap_end(g_out_r, sizeof g_out_r);                                    \
    same_output(nc_, nr_);                                                     \
  } while (0)

/* ---- state comparison -------------------------------------------------- */

static void compare_mesh(const mesh_t *c, const mesh_t *r) {
  same_u(c != NULL, r != NULL, "non-NULL", 0);
  if (!c || !r)
    return;

  for (size_t off = 0; off < sizeof(mesh_t); off += 4) {
    if (off >= offsetof(mesh_t, vertices) &&
        off < offsetof(mesh_t, vertices) + sizeof(void *))
      continue;
    if (off >= offsetof(mesh_t, indices) &&
        off < offsetof(mesh_t, indices) + sizeof(void *))
      continue;
    if (off >= offsetof(mesh_t, submeshes) &&
        off < offsetof(mesh_t, submeshes) + sizeof(void *))
      continue;
    uint32_t a, b;
    words(c, off, &a);
    words(r, off, &b);
    if (off >= offsetof(mesh_t, bounds) &&
        off < offsetof(mesh_t, bounds) + sizeof(mesh_bounds_t))
      same_fw(a, b, "mesh_t.bounds word", (unsigned long)off / 4);
    else
      same_u(a, b, "mesh_t word", (unsigned long)off / 4);
  }

  same_u(c->vertices != NULL, r->vertices != NULL, "vertices non-NULL", 0);
  same_u(c->indices != NULL, r->indices != NULL, "indices non-NULL", 0);
  same_u(c->submeshes != NULL, r->submeshes != NULL, "submeshes non-NULL", 0);

  if (c->vertices && r->vertices && c->vertex_capacity == r->vertex_capacity) {
    for (u32 i = 0; i < c->vertex_capacity; i++)
      for (size_t off = 0; off < sizeof(geometry_vertex_t); off += 4) {
        uint32_t a, b;
        words(&c->vertices[i], off, &a);
        words(&r->vertices[i], off, &b);
        same_fw(a, b, "vertex word", (unsigned long)(i * 16 + off / 4));
      }
  }
  if (c->indices && r->indices && c->index_capacity == r->index_capacity) {
    for (u32 i = 0; i < c->index_capacity; i++)
      same_u(c->indices[i], r->indices[i], "index", i);
  }
  if (c->submeshes && r->submeshes && c->submesh_count == r->submesh_count) {
    for (u32 i = 0; i < c->submesh_count; i++) {
      const submesh_t *a = &c->submeshes[i], *b = &r->submeshes[i];
      same_u(a->index_start, b->index_start, "submesh.index_start", i);
      same_u(a->index_count, b->index_count, "submesh.index_count", i);
      same_u(a->vertex_start, b->vertex_start, "submesh.vertex_start", i);
      same_u(a->vertex_count, b->vertex_count, "submesh.vertex_count", i);
      same_u(a->material_index, b->material_index, "submesh.material_index",
             i);
      for (size_t off = 0; off < 13 * 4; off += 4) {
        uint32_t x, y;
        words(&a->bounds, off, &x);
        words(&b->bounds, off, &y);
        same_fw(x, y, "submesh.bounds word", i * 13 + off / 4);
      }
    }
  }
}

/* ---- inputs ------------------------------------------------------------ */

static float rand_float(void) {
  static const float edges[] = {0.0f,     -0.0f,  1.0f,   -1.0f,     0.5f,
                                1e-38f,   1e-45f, 3.0e38f, -3.0e38f, 1e20f,
                                INFINITY, -INFINITY, NAN, 1e-7f,    -2.5f};
  switch (below(16)) {
  case 0:
    return edges[below(sizeof edges / sizeof edges[0])];
  case 1:
    return bits_to_f(next_u32());
  default:
    return ((float)(int32_t)(next_u32() % 200001) - 100000.0f) / 1000.0f;
  }
}

/* Mostly a small grid of positions/UVs (so triangles share vertices and
 * degenerate cases appear), sometimes arbitrary floats. */
static void rand_vertex(geometry_vertex_t *v, int wild) {
  uint32_t *w = (uint32_t *)v;
  for (int k = 0; k < 16; k++)
    w[k] = next_u32(); /* every lane defined, padding included */
  for (int k = 0; k < 3; k++) {
    v->position.e[k] = wild ? rand_float() : (float)(int)below(5) * 0.5f;
    v->normal.e[k] = wild ? rand_float() : (float)(int)below(3) - 1.0f;
  }
  v->texcoord.x = wild ? rand_float() : (float)below(9) * 0.125f;
  v->texcoord.y = wild ? rand_float() : (float)below(9) * 0.125f;
}

static geometry_vertex_t g_vsrc[160];
static u32 g_isrc[480];

static u32 rand_offset(u32 cap) {
  switch (below(10)) {
  case 0:
    return cap + below(4);
  case 1:
    return 0x7fffffffu; /* far past the capacity, no u32 wrap */
  default:
    return below(cap + 1);
  }
}

static u32 rand_count(u32 cap, u32 max) {
  u32 n = below(5) == 0 ? below(max + 1) : below(cap + 2);
  return n > max ? max : n;
}

static void rand_submesh(submesh_t *s, u32 ic) {
  memset(s, 0, sizeof *s);
  s->index_start = below(6) == 0 ? next_u32() : below(ic + 4);
  s->index_count = below(6) == 0 ? next_u32() : below(ic + 4);
  s->vertex_start = next_u32();
  s->vertex_count = next_u32();
  s->material_index = below(20);
  for (int k = 0; k < 4; k++) {
    s->bounds.min.e[k] = rand_float();
    s->bounds.max.e[k] = rand_float();
    s->bounds.sphere_center.e[k] = rand_float();
  }
  s->bounds.sphere_radius = rand_float();
}

static void rand_name(char *buf, size_t cap, const char **out) {
  switch (below(7)) {
  case 0:
    *out = NULL;
    return;
  case 1:
    buf[0] = '\0';
    break;
  case 2:
  case 3: {
    u32 len = below(6) == 0 ? 63 + below(40) : below(70);
    if (len >= cap)
      len = (u32)cap - 1;
    for (u32 i = 0; i < len; i++)
      buf[i] = (char)(1 + below(255));
    buf[len] = '\0';
    break;
  }
  default:
    snprintf(buf, cap, "mesh_%u%%s_%u", below(1000), next_u32());
    break;
  }
  *out = buf;
}

/* ---- one round --------------------------------------------------------- */

static void run_null_calls(void) {
  submesh_t s;
  rand_submesh(&s, 4);
  bool bc = 0, br = 0;
  snprintf(g_case, sizeof g_case, "NULL mesh");
  BOTH(c_ref_mesh_destroy(NULL), mesh_destroy(NULL));
  BOTH(c_ref_mesh_allocate_buffers(NULL, 4, 4),
       mesh_allocate_buffers(NULL, 4, 4));
  BOTH(c_ref_mesh_set_vertices(NULL, g_vsrc, 1, 0),
       mesh_set_vertices(NULL, g_vsrc, 1, 0));
  BOTH(c_ref_mesh_set_indices(NULL, g_isrc, 1, 0),
       mesh_set_indices(NULL, g_isrc, 1, 0));
  BOTH(c_ref_mesh_add_submesh(NULL, s), mesh_add_submesh(NULL, s));
  BOTH(c_ref_mesh_clear_submeshes(NULL), mesh_clear_submeshes(NULL));
  BOTH(c_ref_mesh_set_material(NULL, 1, 1), mesh_set_material(NULL, 1, 1));
  BOTH(c_ref_mesh_calculate_bounds(NULL), mesh_calculate_bounds(NULL));
  BOTH(c_ref_mesh_calculate_normals(NULL), mesh_calculate_normals(NULL));
  BOTH(c_ref_mesh_calculate_tangents(NULL), mesh_calculate_tangents(NULL));
  BOTH(c_ref_mesh_print_stats(NULL), mesh_print_stats(NULL));
  BOTH(bc = c_ref_mesh_validate(NULL), br = mesh_validate(NULL));
  same_u(bc, br, "validate(NULL)", 0);
  BOTH(bc = c_ref_mesh_upload(NULL), br = mesh_upload(NULL));
  same_u(bc, br, "upload(NULL)", 0);
  BOTH(c_ref_mesh_unload(NULL), mesh_unload(NULL));
}

static void run_round(int round) {
  char name[128];
  const char *np;
  rand_name(name, sizeof name, &np);
  mesh_t *c = NULL, *r = NULL;
  snprintf(g_case, sizeof g_case, "round %d create", round);
  BOTH(c = c_ref_mesh_create(np), r = mesh_create(np));
  compare_mesh(c, r);
  if (!c || !r)
    return;
  g_rounds++;

  const int wild = below(4) == 0;
  for (int op = 0; op < OPS_PER_ROUND; op++) {
    u32 kind = below(16);
    bool bc = 0, br = 0;
    snprintf(g_case, sizeof g_case, "round %d op %d kind %u", round, op, kind);
    g_ops++;
    switch (kind) {
    case 0: {
      u32 vc = below(8) == 0 ? 0 : below(41);
      u32 ic = below(8) == 0 ? 0 : below(121);
      BOTH(c_ref_mesh_allocate_buffers(c, vc, ic),
           mesh_allocate_buffers(r, vc, ic));
      break;
    }
    case 1:
    case 2: {
      u32 n = rand_count(c->vertex_capacity, 160);
      u32 off = rand_offset(c->vertex_capacity);
      for (u32 i = 0; i < n; i++)
        rand_vertex(&g_vsrc[i], wild || below(30) == 0);
      const geometry_vertex_t *src = below(12) == 0 ? NULL : g_vsrc;
      BOTH(c_ref_mesh_set_vertices(c, src, n, off),
           mesh_set_vertices(r, src, n, off));
      break;
    }
    case 3:
    case 4: {
      u32 n = rand_count(c->index_capacity, 480);
      u32 off = rand_offset(c->index_capacity);
      u32 lim = c->vertex_capacity + 1;
      for (u32 i = 0; i < n; i++)
        g_isrc[i] = below(40) == 0 ? next_u32() : below(lim);
      const u32 *src = below(12) == 0 ? NULL : g_isrc;
      BOTH(c_ref_mesh_set_indices(c, src, n, off),
           mesh_set_indices(r, src, n, off));
      break;
    }
    case 5: {
      submesh_t s;
      rand_submesh(&s, c->index_count);
      BOTH(c_ref_mesh_add_submesh(c, s), mesh_add_submesh(r, s));
      break;
    }
    case 6:
      if (below(3) == 0)
        BOTH(c_ref_mesh_clear_submeshes(c), mesh_clear_submeshes(r));
      break;
    case 7: {
      u32 slot = below(20), id = next_u32();
      BOTH(c_ref_mesh_set_material(c, slot, id),
           mesh_set_material(r, slot, id));
      break;
    }
    case 8:
      BOTH(c_ref_mesh_calculate_bounds(c), mesh_calculate_bounds(r));
      break;
    case 9:
      BOTH(c_ref_mesh_calculate_normals(c), mesh_calculate_normals(r));
      break;
    case 10:
      BOTH(c_ref_mesh_calculate_tangents(c), mesh_calculate_tangents(r));
      break;
    case 11:
      BOTH((c_ref_mesh_calculate_normals(c), c_ref_mesh_calculate_tangents(c),
            c_ref_mesh_calculate_bounds(c)),
           (mesh_calculate_normals(r), mesh_calculate_tangents(r),
            mesh_calculate_bounds(r)));
      break;
    case 12:
      BOTH(bc = c_ref_mesh_validate(c), br = mesh_validate(r));
      same_u(bc, br, "validate", 0);
      break;
    case 13:
      BOTH(c_ref_mesh_print_stats(c), mesh_print_stats(r));
      break;
    case 14:
      BOTH((bc = c_ref_mesh_upload(c), c_ref_mesh_unload(c)),
           (br = mesh_upload(r), mesh_unload(r)));
      same_u(bc, br, "upload", 0);
      break;
    default: {
      /* Extra reference: destroy only drops it; the mesh stays live. */
      u32 extra = 1 + below(3);
      c->ref_count += extra;
      r->ref_count += extra;
      BOTH(c_ref_mesh_destroy(c), mesh_destroy(r));
      break;
    }
    }
    compare_mesh(c, r);
  }

  /* Drop whatever references remain; the last one frees. */
  while (c->ref_count > 1) {
    same_u(c->ref_count, r->ref_count, "ref_count before destroy", 0);
    c_ref_mesh_destroy(c);
    mesh_destroy(r);
  }
  c_ref_mesh_destroy(c);
  mesh_destroy(r);
}

int main(void) {
  run_null_calls();
  for (int round = 0; round < ROUNDS; round++)
    run_round(round);
  remove(CAPTURE_PATH);

  printf("geometry_mesh parity: %lu checks, %d rounds, %lu meshes, %lu ops, "
         "%lu stdout bytes compared, %lu mismatches\n",
         g_checks, ROUNDS, g_rounds, g_ops, g_out_bytes, g_mismatches);
  if (g_mismatches && !PARITY_REPORT_ONLY) {
    printf("FAIL\n");
    return 1;
  }
  printf("PASS\n");
  return 0;
}
