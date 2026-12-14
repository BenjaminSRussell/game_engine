/*
 * rendering_mesh_parity_test.c
 *
 * Runs the original C renderer mesh code (src/engine/rendering/core/mesh.c,
 * built with mesh_init, mesh_free and mesh_optimize_vertex_cache renamed to
 * c_ref_*) and the Rust port (libengine_rs, rust/engine_rendering_core_mesh)
 * side by side on identical inputs from a fixed xorshift seed.
 *
 * mesh_init / mesh_free: both sides start from the same garbage-filled Mesh.
 * After mesh_init it compares every byte of the struct except the two array
 * pointers (counts, capacities, GPU handles, material, flag and padding),
 * whether each array pointer is NULL, and that every byte of each array is
 * zero. After the same field edits and mesh_free it compares all 64 bytes
 * (both pointers must be NULL again). Capacities: 0, 1, small, up to 65536.
 * Meshes initialised on one side and freed on the other are also run, since
 * C and Rust share the C allocator.
 *
 * mesh_optimize_vertex_cache: both sides get their own copy of the same index
 * buffer; afterwards every index and every byte of the Mesh except the index
 * pointer are compared. Inputs: random meshes (uniform and locally clustered
 * indices, so the 32-entry cache fills, hits and evicts), scrambled quad grids
 * up to 100 x 100 (20000 triangles), meshes with degenerate triangles and
 * repeated triangles, single triangles, and the rejected cases (index_count
 * not a multiple of 3 or below 3, an index at or past vertex_count, no
 * vertices, NULL indices, NULL mesh), which must leave the mesh unchanged.
 */

#include <common.h>
#include <rendering/mesh.h>
#include <rendering/mesh_optimizer.h>

#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifndef PARITY_REPORT_ONLY
#define PARITY_REPORT_ONLY 0
#endif

void c_ref_mesh_init(Mesh *mesh, u32 vertex_capacity, u32 index_capacity);
void c_ref_mesh_free(Mesh *mesh);
void c_ref_mesh_optimize_vertex_cache(Mesh *mesh);

/* The Rust side pins the same layout with const asserts. */
_Static_assert(sizeof(Vertex) == 64, "Vertex size");
_Static_assert(sizeof(Mesh) == 64, "Mesh size");
_Static_assert(offsetof(Mesh, indices) == 16, "Mesh.indices");
_Static_assert(offsetof(Mesh, vao) == 32, "Mesh.vao");
_Static_assert(offsetof(Mesh, material) == 48, "Mesh.material");
_Static_assert(offsetof(Mesh, is_uploaded) == 56, "Mesh.is_uploaded");

static uint64_t g_rng = 0x9E3779B97F4A7C15ull;
static unsigned long g_checks, g_mismatches, g_cases;
static char g_case[128];

static uint32_t next_u32(void) {
  g_rng ^= g_rng << 13;
  g_rng ^= g_rng >> 7;
  g_rng ^= g_rng << 17;
  return (uint32_t)(g_rng >> 16);
}

static uint32_t below(uint32_t n) { return n ? next_u32() % n : 0; }

static void same(uint32_t c, uint32_t r, const char *what, unsigned long i) {
  g_checks++;
  if (c != r) {
    g_mismatches++;
    if (g_mismatches <= 40)
      fprintf(stderr, "MISMATCH %s: %s[%lu]: C 0x%08x, Rust 0x%08x\n", g_case,
              what, i, c, r);
  }
}

/* Compares the Mesh bytes in [from, to). */
static void same_bytes(const Mesh *c, const Mesh *r, size_t from, size_t to,
                       const char *what) {
  const unsigned char *cb = (const unsigned char *)c;
  const unsigned char *rb = (const unsigned char *)r;
  for (size_t i = from; i < to; i++) same(cb[i], rb[i], what, (unsigned long)i);
}

/* Every byte except the vertices (0..8) and indices (16..24) pointers. */
static void same_mesh_fields(const Mesh *c, const Mesh *r) {
  same_bytes(c, r, 8, 16, "mesh");
  same_bytes(c, r, 24, sizeof(Mesh), "mesh");
}

static void same_zeroed(const void *p, size_t n, const char *what) {
  const unsigned char *b = p;
  size_t nonzero = 0;
  for (size_t i = 0; i < n; i++) nonzero += b[i] != 0;
  same(0, (uint32_t)nonzero, what, 0);
}

static void garbage(Mesh *c, Mesh *r) {
  unsigned char *cb = (unsigned char *)c;
  for (size_t i = 0; i < sizeof(Mesh); i++) cb[i] = (unsigned char)next_u32();
  memcpy(r, c, sizeof(Mesh));
}

/* ---- mesh_init / mesh_free ------------------------------------------- */

static uint32_t pick_capacity(void) {
  switch (below(6)) {
  case 0: return 0;
  case 1: return 1;
  case 2: return 1 + below(16);
  case 3: return below(1000);
  case 4: return 65536;
  default: return below(65537);
  }
}

static void edit_fields(Mesh *m, uint32_t a, uint32_t b, uint32_t c) {
  m->vertex_count = a;
  m->index_count = b;
  m->vao = c;
  m->vbo = c ^ 1u;
  m->ebo = c ^ 2u;
  m->is_uploaded = (c & 1u) != 0;
}

static void run_init_free(int round, int cross) {
  Mesh c, r;
  garbage(&c, &r);
  const uint32_t vcap = pick_capacity();
  const uint32_t icap = pick_capacity();
  snprintf(g_case, sizeof g_case, "init/free %d (cap %u/%u%s)", round, vcap,
           icap, cross ? ", cross" : "");
  g_cases++;

  c_ref_mesh_init(&c, vcap, icap);
  mesh_init(&r, vcap, icap);
  same_mesh_fields(&c, &r);
  same(c.vertices == NULL, r.vertices == NULL, "vertices NULL", 0);
  same(c.indices == NULL, r.indices == NULL, "indices NULL", 0);
  if (c.vertices && r.vertices) {
    same_zeroed(c.vertices, (size_t)vcap * sizeof(Vertex), "C vertices zero");
    same_zeroed(r.vertices, (size_t)vcap * sizeof(Vertex), "Rust vertices zero");
  }
  if (c.indices && r.indices) {
    same_zeroed(c.indices, (size_t)icap * sizeof(u32), "C indices zero");
    same_zeroed(r.indices, (size_t)icap * sizeof(u32), "Rust indices zero");
  }
  if (c.vertices && vcap) c.vertices[vcap - 1].ao = 7;
  if (r.vertices && vcap) r.vertices[vcap - 1].ao = 7;

  const uint32_t a = next_u32(), b = next_u32(), h = next_u32();
  edit_fields(&c, a, b, h);
  edit_fields(&r, a, b, h);
  if (cross) {
    /* Swap the arrays so each side frees the other's allocations. */
    Vertex *v = c.vertices;
    u32 *i = c.indices;
    c.vertices = r.vertices;
    c.indices = r.indices;
    r.vertices = v;
    r.indices = i;
  }
  c_ref_mesh_free(&c);
  mesh_free(&r);
  same_bytes(&c, &r, 0, sizeof(Mesh), "after free");
  same(c.vertices == NULL, 1, "C vertices freed", 0);
  same(r.vertices == NULL, 1, "Rust vertices freed", 0);

  /* Freeing again is a no-op apart from the resets. */
  c_ref_mesh_free(&c);
  mesh_free(&r);
  same_bytes(&c, &r, 0, sizeof(Mesh), "second free");
}

/* ---- mesh_optimize_vertex_cache -------------------------------------- */

static void run_optimize(const char *label, uint32_t vertex_count,
                         const uint32_t *indices, uint32_t index_count,
                         int null_indices) {
  snprintf(g_case, sizeof g_case, "%s (v %u, i %u)", label, vertex_count,
           index_count);
  g_cases++;
  Mesh c, r;
  garbage(&c, &r);
  const size_t bytes = (size_t)(index_count ? index_count : 1) * sizeof(u32);
  u32 *ci = malloc(bytes);
  u32 *ri = malloc(bytes);
  if (!ci || !ri) {
    fprintf(stderr, "out of memory\n");
    exit(2);
  }
  if (index_count) {
    memcpy(ci, indices, (size_t)index_count * sizeof(u32));
    memcpy(ri, indices, (size_t)index_count * sizeof(u32));
  }
  c.vertices = NULL;
  r.vertices = NULL;
  c.vertex_count = r.vertex_count = vertex_count;
  c.index_count = r.index_count = index_count;
  c.indices = null_indices ? NULL : ci;
  r.indices = null_indices ? NULL : ri;

  c_ref_mesh_optimize_vertex_cache(&c);
  mesh_optimize_vertex_cache(&r);

  same_mesh_fields(&c, &r);
  same(c.indices == ci || c.indices == NULL, 1, "C indices pointer", 0);
  same(r.indices == ri || r.indices == NULL, 1, "Rust indices pointer", 0);
  for (uint32_t i = 0; i < index_count; i++) same(ci[i], ri[i], "index", i);
  free(ci);
  free(ri);
}

static uint32_t *g_buf;
static uint32_t g_cap;

static uint32_t *buf(uint32_t n) {
  if (n > g_cap) {
    g_buf = realloc(g_buf, (size_t)n * sizeof(uint32_t));
    if (!g_buf) {
      fprintf(stderr, "out of memory\n");
      exit(2);
    }
    g_cap = n;
  }
  return g_buf;
}

/* n x n quads, triangles shuffled (Fisher-Yates) and some rotated. */
static uint32_t grid(uint32_t n, uint32_t *out) {
  const uint32_t tris = 2 * n * n;
  uint32_t t = 0;
  for (uint32_t y = 0; y < n; y++) {
    for (uint32_t x = 0; x < n; x++) {
      const uint32_t a = y * (n + 1) + x, b = a + 1, c = a + n + 1, d = c + 1;
      const uint32_t q[6] = {a, b, d, a, d, c};
      memcpy(out + 3 * t, q, sizeof q);
      t += 2;
    }
  }
  for (uint32_t i = tris - 1; i > 0; i--) {
    const uint32_t j = below(i + 1);
    uint32_t tmp[3];
    memcpy(tmp, out + 3 * i, sizeof tmp);
    memcpy(out + 3 * i, out + 3 * j, sizeof tmp);
    memcpy(out + 3 * j, tmp, sizeof tmp);
  }
  for (uint32_t i = 0; i < tris; i++) {
    if (below(3) == 0) {
      const uint32_t v0 = out[3 * i];
      out[3 * i] = out[3 * i + 1];
      out[3 * i + 1] = out[3 * i + 2];
      out[3 * i + 2] = v0;
    }
  }
  return tris * 3;
}

static void random_meshes(void) {
  for (int round = 0; round < 1500; round++) {
    const uint32_t vc = 1 + below(round < 500 ? 12 : 400);
    const uint32_t tris = 1 + below(round < 500 ? 20 : 600);
    const int clustered = round % 2;
    uint32_t *idx = buf(tris * 3);
    uint32_t window = 0;
    for (uint32_t i = 0; i < tris * 3; i++) {
      if (clustered) {
        if (i % 3 == 0 && below(4) == 0) window = below(vc);
        idx[i] = (window + below(vc < 24 ? vc : 24)) % vc;
      } else {
        idx[i] = below(vc);
      }
    }
    /* Some degenerate and repeated triangles. */
    if (round % 5 == 0 && tris > 1) {
      idx[3] = idx[4] = idx[5];
      idx[0] = idx[3];
    }
    if (round % 7 == 0 && tris > 2) memcpy(idx + 6, idx, 3 * sizeof(uint32_t));
    run_optimize(clustered ? "random clustered" : "random uniform", vc, idx,
                 tris * 3, 0);
  }
}

static void grids(void) {
  static const uint32_t sizes[] = {1, 2, 3, 4, 5, 7, 8, 10, 13, 16, 20, 31, 40, 64, 100};
  for (size_t s = 0; s < sizeof sizes / sizeof sizes[0]; s++) {
    const uint32_t n = sizes[s];
    uint32_t *idx = buf(6 * n * n);
    const uint32_t count = grid(n, idx);
    run_optimize("grid", (n + 1) * (n + 1), idx, count, 0);
    /* The same grid with spare unreferenced vertices. */
    run_optimize("grid + spare vertices", (n + 1) * (n + 1) + 50, idx, count, 0);
  }
}

static void rejected(void) {
  uint32_t idx[12] = {0, 1, 2, 2, 1, 3, 3, 1, 0, 0, 2, 3};
  run_optimize("single triangle", 3, idx, 3, 0);
  run_optimize("valid 4 triangles", 4, idx, 12, 0);
  run_optimize("not whole triangles", 4, idx, 10, 0);
  run_optimize("two indices", 4, idx, 2, 0);
  run_optimize("no indices", 4, idx, 0, 0);
  run_optimize("no vertices", 0, idx, 12, 0);
  run_optimize("index == vertex_count", 3, idx, 12, 0);
  run_optimize("NULL indices", 4, idx, 12, 1);
  idx[11] = 0xFFFFFFFFu;
  run_optimize("huge index", 4, idx, 12, 0);
  for (int round = 0; round < 200; round++) {
    const uint32_t vc = 1 + below(50);
    const uint32_t count = 3 + below(90);
    uint32_t *b = buf(count);
    for (uint32_t i = 0; i < count; i++) b[i] = below(vc + (round & 1));
    run_optimize("random maybe rejected", vc, b, count, 0);
  }
  c_ref_mesh_optimize_vertex_cache(NULL);
  mesh_optimize_vertex_cache(NULL);
  c_ref_mesh_init(NULL, 4, 4);
  mesh_init(NULL, 4, 4);
  c_ref_mesh_free(NULL);
  mesh_free(NULL);
}

/* mesh_init + fill + optimize + free, the way an engine caller uses it. */
static void lifecycle(void) {
  for (int round = 0; round < 40; round++) {
    const uint32_t n = 1 + below(24);
    const uint32_t vc = (n + 1) * (n + 1);
    const uint32_t count = 6 * n * n;
    Mesh c, r;
    garbage(&c, &r);
    snprintf(g_case, sizeof g_case, "lifecycle %d (n %u)", round, n);
    g_cases++;
    c_ref_mesh_init(&c, vc, count);
    mesh_init(&r, vc, count);
    if (!c.indices || !r.indices) {
      fprintf(stderr, "out of memory\n");
      exit(2);
    }
    grid(n, c.indices);
    memcpy(r.indices, c.indices, (size_t)count * sizeof(u32));
    c.vertex_count = r.vertex_count = vc;
    c.index_count = r.index_count = count;
    c_ref_mesh_optimize_vertex_cache(&c);
    mesh_optimize_vertex_cache(&r);
    same_mesh_fields(&c, &r);
    for (uint32_t i = 0; i < count; i++) same(c.indices[i], r.indices[i], "index", i);
    c_ref_mesh_free(&c);
    mesh_free(&r);
    same_bytes(&c, &r, 0, sizeof(Mesh), "after free");
  }
}

int main(void) {
  for (int round = 0; round < 600; round++) run_init_free(round, round % 3 == 2);
  const unsigned long init_checks = g_checks;
  random_meshes();
  grids();
  rejected();
  lifecycle();
  free(g_buf);

  printf("rendering mesh parity: %lu cases, %lu checks (%lu init/free), "
         "%lu mismatches\n",
         g_cases, g_checks, init_checks, g_mismatches);
  if (g_mismatches && !PARITY_REPORT_ONLY) return 1;
  return 0;
}
