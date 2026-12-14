/*
 * lod_generator_parity_test.c
 *
 * Runs the original LOD generator (src/engine/geometry/lod/lod_generator.c,
 * built with its exports renamed to c_ref_*) and the Rust port
 * (rust/engine_geometry_lod_generator) on the same inputs. Every step calls
 * the C reference, then Rust, with the same arguments:
 *   - qem_simplify, qem_simplify_advanced (NULL / random config, NULL /
 *     seeded out_error), lod_generate_chain (NULL source, NULL ratios,
 *     counts 0..6), lod_generate_chain_advanced (NULL source, NULL / random
 *     config) and lod_get_default_config;
 *   - on random source meshes: grids and closed tubes (many equal edge
 *     errors, so qsort's tie order matters), jittered and folded grids,
 *     random triangle soups with repeated and out-of-range indices, UV seams
 *     (coincident corners, different UVs), sharp normals, NaN / infinite /
 *     zero positions and normals, index counts that are not a multiple of 3,
 *     no indices, NULL index array with a non-zero count, no vertices,
 *     random submesh tables (0, 1, many, with wrapping ranges) and material
 *     tables of 0..20 entries, and random bytes in the unused vector lanes;
 *   - configs with edge ratios (0, 1, negative, above 1, NaN, denormal,
 *     1 - ulp), weights, angles, weld distances and smoothing factors
 *     (negative, above 1, NaN, infinite);
 *   - injected failures of mesh_create and of mesh_allocate_buffers at a
 *     random call, identical on both sides;
 *   - chain destruction (each side destroys its own chain), sometimes with
 *     NULL entries, a lowered lod_count or shared meshes (ref_count 2).
 * Compared at every step: the returned mesh / chain (NULL-ness; every mesh_t
 *   field except the array pointers and the id, which is compared as the
 *   rank of the mesh_create call that made it; all vertex floats including
 *   the unused lanes, every index up to the capacity, the submesh table byte
 *   for byte; the chain's lod_count, lods[0] == source, every level, both
 *   float arrays and the stored config); out_error; the default config;
 *   everything printed to stdout (byte for byte); the log of mesh_create
 *   (name), mesh_allocate_buffers (counts) and mesh_destroy (which mesh)
 *   calls; and that the source mesh is unchanged.
 * Floats are compared by bits; any NaN equals any NaN.
 * mesh.c is linked once, with mesh_create / mesh_destroy /
 * mesh_allocate_buffers renamed real_* so this driver can log and fail them.
 * stdout is redirected to a temporary file for the run; the report goes to
 * stderr. The C reference is built with -ffp-contract=off.
 */

#include "geometry/lod/lod_generator.h"
#include "geometry/mesh.h"

#include <math.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifndef PARITY_REPORT_ONLY
#define PARITY_REPORT_ONLY 0
#endif

lod_chain_t* c_ref_lod_generate_chain(const mesh_t* source, const float* ratios, uint32_t count);
lod_chain_t* c_ref_lod_generate_chain_advanced(const mesh_t* source,
                                               const lod_generation_config_t* config);
lod_generation_config_t c_ref_lod_get_default_config(void);
void c_ref_lod_chain_destroy(lod_chain_t* chain);
mesh_t* c_ref_qem_simplify(const mesh_t* source, float target_ratio);
mesh_t* c_ref_qem_simplify_advanced(const mesh_t* source, float target_ratio,
                                    const lod_generation_config_t* config, float* out_error);

mesh_t* real_mesh_create(const char* name);
void real_mesh_destroy(mesh_t* mesh);
void real_mesh_allocate_buffers(mesh_t* mesh, u32 vertex_count, u32 index_count);

#ifndef STEPS
#define STEPS 100000
#endif
#define LOG_MAX 256

enum { SIDE_C = 0, SIDE_RS = 1 };

static uint64_t g_rng = 0x9E3779B97F4A7C15ull;
static long g_checks;
static long g_mismatches;
static long g_step;
static const char* g_step_name = "";

static uint32_t next_u32(void) {
    g_rng ^= g_rng << 13;
    g_rng ^= g_rng >> 7;
    g_rng ^= g_rng << 17;
    return (uint32_t)(g_rng >> 16);
}
static uint32_t rnd(uint32_t n) { return n ? next_u32() % n : 0; }
static float frand(float lo, float hi) { return lo + (hi - lo) * ((float)rnd(1u << 24) / 16777216.0f); }
static float bits_f(uint32_t b) {
    float f;
    memcpy(&f, &b, 4);
    return f;
}
static uint32_t f_bits(float f) {
    uint32_t b;
    memcpy(&b, &f, 4);
    return b;
}

/* ---- logging of the mesh.c calls --------------------------------------- */

static long create_rank(int side, const mesh_t* m);

typedef struct {
    int op; /* 1 create, 2 allocate, 3 destroy */
    char name[64];
    uint32_t a, b;
    long which; /* mesh_destroy: create rank of the mesh at the time of the call */
    const void* ptr;
} log_entry_t;

static int g_side;
static log_entry_t g_log[2][LOG_MAX];
static int g_log_n[2];
static int g_creates; /* mesh_create calls this side, this step */
static int g_allocs;
static int g_fail_create_at = -1; /* fail the n-th mesh_create of the step */
static int g_fail_alloc_at = -1;
static mesh_t* g_created[2][LOG_MAX]; /* meshes made this step, per side */

static log_entry_t* log_add(int op) {
    int n = g_log_n[g_side];
    if (n >= LOG_MAX) return NULL;
    g_log_n[g_side] = n + 1;
    log_entry_t* e = &g_log[g_side][n];
    memset(e, 0, sizeof *e);
    e->op = op;
    return e;
}

mesh_t* mesh_create(const char* name) {
    int nth = g_creates++;
    log_entry_t* e = log_add(1);
    if (e && name) strncpy(e->name, name, 63);
    if (nth == g_fail_create_at) {
        if (e) e->a = 1;
        return NULL;
    }
    mesh_t* m = real_mesh_create(name);
    if (nth < LOG_MAX) g_created[g_side][nth] = m;
    return m;
}

void mesh_allocate_buffers(mesh_t* mesh, u32 vertex_count, u32 index_count) {
    int nth = g_allocs++;
    log_entry_t* e = log_add(2);
    if (e) {
        e->a = vertex_count;
        e->b = index_count;
    }
    real_mesh_allocate_buffers(mesh, vertex_count, index_count);
    if (nth == g_fail_alloc_at && mesh) {
        /* What a failed calloc of the vertex buffer leaves behind. */
        free(mesh->vertices);
        mesh->vertices = NULL;
        mesh->vertex_capacity = 0;
        mesh->vertex_count = 0;
    }
}

void mesh_destroy(mesh_t* mesh) {
    log_entry_t* e = log_add(3);
    if (e) {
        e->ptr = mesh;
        e->which = create_rank(g_side, mesh);
    }
    real_mesh_destroy(mesh);
}

/* ---- stdout capture ------------------------------------------------------ */

static FILE* g_reader;
static char g_out_path[512];

static long out_pos(void) {
    fflush(stdout);
    return ftell(stdout);
}

static char* read_range(long from, long to) {
    long n = to - from;
    char* buf = (char*)malloc((size_t)n + 1);
    fflush(stdout);
    fseek(g_reader, from, SEEK_SET);
    size_t got = fread(buf, 1, (size_t)n, g_reader);
    buf[got] = '\0';
    return buf;
}

/* ---- comparison ---------------------------------------------------------- */

static void mismatch(const char* what, long want, long got) {
    g_mismatches++;
    if (g_mismatches <= 30)
        fprintf(stderr, "MISMATCH step %ld %s: %s: C %ld, Rust %ld\n", g_step, g_step_name, what, want,
                got);
}

static void check_long(const char* what, long want, long got) {
    g_checks++;
    if (want != got) mismatch(what, want, got);
}

static void check_float(const char* what, float want, float got) {
    g_checks++;
    if (isnan(want) && isnan(got)) return;
    if (f_bits(want) != f_bits(got)) {
        g_mismatches++;
        if (g_mismatches <= 30)
            fprintf(stderr, "MISMATCH step %ld %s: %s: C %.9g (0x%08x), Rust %.9g (0x%08x)\n", g_step,
                    g_step_name, what, want, f_bits(want), got, f_bits(got));
    }
}

static void check_bytes(const char* what, const void* a, const void* b, size_t n) {
    check_long(what, 0, memcmp(a, b, n) != 0);
}

/* The rank of the mesh_create call (this step, this side) that made `m`.
 * Searched from the latest call back: a freed address can be handed out
 * again, and the two sides free their scratch memory differently. */
static long create_rank(int side, const mesh_t* m) {
    if (!m) return -1;
    for (int i = LOG_MAX - 1; i >= 0; i--)
        if (g_created[side][i] == m) return i;
    return -1;
}

static void compare_mesh(const mesh_t* a, const mesh_t* b) {
    check_long("mesh NULL", a == NULL, b == NULL);
    if (!a || !b) return;
    check_bytes("name", a->name, b->name, 64);
    check_long("id rank", create_rank(SIDE_C, a), create_rank(SIDE_RS, b));
    check_long("flags", a->flags, b->flags);
    check_long("vertex_count", a->vertex_count, b->vertex_count);
    check_long("vertex_capacity", a->vertex_capacity, b->vertex_capacity);
    check_long("index_count", a->index_count, b->index_count);
    check_long("index_capacity", a->index_capacity, b->index_capacity);
    check_long("vertices NULL", a->vertices == NULL, b->vertices == NULL);
    check_long("indices NULL", a->indices == NULL, b->indices == NULL);
    if (a->vertices && b->vertices && a->vertex_capacity == b->vertex_capacity) {
        for (u32 i = 0; i < a->vertex_capacity; i++) {
            const float* fa = (const float*)&a->vertices[i];
            const float* fb = (const float*)&b->vertices[i];
            for (int k = 0; k < 16; k++) check_float("vertex lane", fa[k], fb[k]);
        }
    }
    if (a->indices && b->indices && a->index_capacity == b->index_capacity) {
        for (u32 i = 0; i < a->index_capacity; i++) check_long("index", a->indices[i], b->indices[i]);
    }
    check_long("submesh_count", a->submesh_count, b->submesh_count);
    check_long("submeshes NULL", a->submeshes == NULL, b->submeshes == NULL);
    if (a->submeshes && b->submeshes && a->submesh_count == b->submesh_count)
        check_bytes("submeshes", a->submeshes, b->submeshes, a->submesh_count * sizeof(submesh_t));
    check_bytes("lods", a->lods, b->lods, sizeof a->lods);
    check_long("lod_count", a->lod_count, b->lod_count);
    check_bytes("material_ids", a->material_ids, b->material_ids, sizeof a->material_ids);
    check_long("material_count", a->material_count, b->material_count);
    {
        const float* fa = (const float*)&a->bounds;
        const float* fb = (const float*)&b->bounds;
        for (int k = 0; k < 13; k++) check_float("bounds", fa[k], fb[k]);
    }
    check_long("vertex_buffer_handle", a->vertex_buffer_handle, b->vertex_buffer_handle);
    check_long("index_buffer_handle", a->index_buffer_handle, b->index_buffer_handle);
    check_long("blend_shapes", a->blend_shapes != NULL, b->blend_shapes != NULL);
    check_long("blend_shape_count", a->blend_shape_count, b->blend_shape_count);
    check_long("base_vertices", a->base_vertices != NULL, b->base_vertices != NULL);
    check_long("skeleton", a->skeleton != NULL, b->skeleton != NULL);
    check_long("skinned_vertices", a->skinned_vertices != NULL, b->skinned_vertices != NULL);
    check_long("ref_count", a->ref_count, b->ref_count);
    check_long("last_accessed_frame", (long)a->last_accessed_frame, (long)b->last_accessed_frame);
}

static void compare_config(const lod_generation_config_t* a, const lod_generation_config_t* b) {
    for (int i = 0; i < 4; i++) check_float("reduction_ratios", a->reduction_ratios[i], b->reduction_ratios[i]);
    for (int i = 0; i < 3; i++) check_float("quality_weights", a->quality_weights[i], b->quality_weights[i]);
    check_long("preserve_boundaries", a->preserve_boundaries, b->preserve_boundaries);
    check_long("preserve_seams", a->preserve_seams, b->preserve_seams);
    check_long("preserve_features", a->preserve_features, b->preserve_features);
    check_float("feature_angle", a->feature_angle, b->feature_angle);
    check_float("weld_distance", a->weld_distance, b->weld_distance);
    check_float("normal_smoothing", a->normal_smoothing, b->normal_smoothing);
}

static void compare_chain(const lod_chain_t* a, const lod_chain_t* b, const mesh_t* source) {
    check_long("chain NULL", a == NULL, b == NULL);
    if (!a || !b) return;
    check_long("chain lod_count", a->lod_count, b->lod_count);
    check_long("C lods[0] is source", 1, a->lods[0] == source);
    check_long("Rust lods[0] is source", 1, b->lods[0] == source);
    for (u32 i = 1; i < 8; i++) {
        if (i < a->lod_count && i < b->lod_count)
            compare_mesh(a->lods[i], b->lods[i]);
        else
            check_long("unused lod NULL", a->lods[i] == NULL, b->lods[i] == NULL);
    }
    for (int i = 0; i < 8; i++) {
        check_float("switch_distances", a->switch_distances[i], b->switch_distances[i]);
        check_float("geometric_errors", a->geometric_errors[i], b->geometric_errors[i]);
    }
    compare_config(&a->config, &b->config);
}

/* Compares the mesh.c call logs; destroyed meshes are compared by `which`
 * (the index in the chain being destroyed, or the create rank). */
static long which_mesh(const log_entry_t* e, mesh_t* const* lods, u32 n) {
    for (u32 i = 0; i < n; i++)
        if (lods && lods[i] == e->ptr) return 100 + (long)i;
    if (e->which >= 0) return e->which;
    return e->ptr ? -2 : -1;
}

static void compare_logs(mesh_t* const* lods_c, mesh_t* const* lods_rs, u32 n) {
    check_long("mesh.c call count", g_log_n[0], g_log_n[1]);
    int n_min = g_log_n[0] < g_log_n[1] ? g_log_n[0] : g_log_n[1];
    for (int i = 0; i < n_min; i++) {
        const log_entry_t* a = &g_log[0][i];
        const log_entry_t* b = &g_log[1][i];
        check_long("mesh.c op", a->op, b->op);
        check_long("mesh.c a", a->a, b->a);
        check_long("mesh.c b", a->b, b->b);
        check_bytes("mesh.c name", a->name, b->name, 64);
        if (a->op == 3 && b->op == 3)
            check_long("destroyed mesh", which_mesh(a, lods_c, n), which_mesh(b, lods_rs, n));
    }
}

/* ---- step framing -------------------------------------------------------- */

static long g_mark0, g_mark1;
static int g_fail_create_plan, g_fail_alloc_plan;

static void begin(const char* name) {
    g_step_name = name;
    g_log_n[0] = g_log_n[1] = 0;
    memset(g_created, 0, sizeof g_created);
    g_side = SIDE_C;
    g_creates = 0;
    g_allocs = 0;
    g_fail_create_at = g_fail_create_plan;
    g_fail_alloc_at = g_fail_alloc_plan;
    g_mark0 = out_pos();
}

static int g_c_creates;

static void mid(void) {
    g_mark1 = out_pos();
    g_c_creates = g_creates;
    g_side = SIDE_RS;
    g_creates = 0;
    g_allocs = 0;
}

static void end_output(void) {
    long g_mark2 = out_pos();
    char* a = read_range(g_mark0, g_mark1);
    char* b = read_range(g_mark1, g_mark2);
    g_checks++;
    if (strcmp(a, b) != 0) {
        g_mismatches++;
        if (g_mismatches <= 30)
            fprintf(stderr, "MISMATCH step %ld %s: stdout\n  C:    [%s]\n  Rust: [%s]\n", g_step, g_step_name, a,
                    b);
    }
    free(a);
    free(b);
    check_long("mesh_create calls", g_c_creates, g_creates);
}

/* ---- inputs -------------------------------------------------------------- */

static float special_float(void) {
    static const uint32_t bits[] = {0x7fc00000u, 0xffc00001u, 0x7f800000u, 0xff800000u, 0x00000000u,
                                    0x80000000u, 0x00000001u, 0x7f7fffffu, 0x3f800000u, 0xbf800000u};
    return bits_f(bits[rnd(sizeof bits / sizeof bits[0])]);
}

static float pick_ratio(void) {
    switch (rnd(14)) {
    case 0: return 0.75f;
    case 1: return 0.5f;
    case 2: return 0.25f;
    case 3: return 0.1f;
    case 4: return 0.0f;
    case 5: return 1.0f;
    case 6: return -0.5f;
    case 7: return 1.5f;
    case 8: return bits_f(0x7fc00000u);
    case 9: return bits_f(0x00000010u);
    case 10: return bits_f(0x3f7fffffu); /* 1 - ulp */
    case 11: return frand(0.0f, 0.05f);
    default: return frand(0.0f, 1.0f);
    }
}

static float pick_weight(void) {
    switch (rnd(10)) {
    case 0: return 0.0f;
    case 1: return 1.0f;
    case 2: return -frand(0.0f, 2.0f);
    case 3: return special_float();
    default: return frand(0.0f, 3.0f);
    }
}

static void random_config(lod_generation_config_t* c) {
    if (rnd(4) == 0) {
        *c = lod_get_default_config();
    } else {
        memset(c, 0, sizeof *c);
        for (int i = 0; i < 4; i++) c->reduction_ratios[i] = pick_ratio();
        for (int i = 0; i < 3; i++) c->quality_weights[i] = pick_weight();
        c->preserve_boundaries = rnd(2);
        c->preserve_seams = rnd(2);
        c->preserve_features = rnd(2);
        switch (rnd(7)) {
        case 0: c->feature_angle = 30.0f; break;
        case 1: c->feature_angle = 0.0f; break;
        case 2: c->feature_angle = 180.0f; break;
        case 3: c->feature_angle = special_float(); break;
        default: c->feature_angle = frand(-10.0f, 120.0f);
        }
        switch (rnd(7)) {
        case 0: c->weld_distance = 0.001f; break;
        case 1: c->weld_distance = 0.0f; break;
        case 2: c->weld_distance = -1.0f; break;
        case 3: c->weld_distance = special_float(); break;
        default: c->weld_distance = frand(0.0f, 0.6f);
        }
        switch (rnd(8)) {
        case 0: c->normal_smoothing = 0.0f; break;
        case 1: c->normal_smoothing = 1.0f; break;
        case 2: c->normal_smoothing = -1.0f; break;
        case 3: c->normal_smoothing = 2.0f; break;
        case 4: c->normal_smoothing = special_float(); break;
        default: c->normal_smoothing = frand(0.0f, 1.0f);
        }
    }
}

typedef struct {
    mesh_t mesh;
    unsigned char snapshot[sizeof(mesh_t)];
    size_t vbytes, ibytes, sbytes;
    void* vcopy;
    void* icopy;
    void* scopy;
} source_t;

static void set_vec(Vec3* v, float x, float y, float z, int junk) {
    float* f = (float*)v;
    f[0] = x;
    f[1] = y;
    f[2] = z;
    f[3] = junk ? frand(-5.0f, 5.0f) : 0.0f;
}

static void random_vertex(geometry_vertex_t* v, float x, float y, float z, int junk) {
    float* t;
    memset(v, 0, sizeof *v);
    set_vec(&v->position, x, y, z, junk);
    switch (rnd(6)) {
    case 0: set_vec(&v->normal, frand(-1, 1), frand(-1, 1), frand(-1, 1), junk); break;
    case 1: set_vec(&v->normal, 1.0f, 0.0f, 0.0f, junk); break;
    case 2: set_vec(&v->normal, 0.0f, 0.0f, 0.0f, junk); break;
    default: set_vec(&v->normal, 0.0f, 0.0f, 1.0f, junk); break;
    }
    t = (float*)&v->texcoord;
    t[0] = frand(0.0f, 1.0f);
    t[1] = frand(0.0f, 1.0f);
    t[2] = junk ? frand(-1.0f, 1.0f) : 0.0f;
    t[3] = junk ? frand(-1.0f, 1.0f) : 0.0f;
    t = (float*)&v->tangent;
    for (int k = 0; k < 4; k++) t[k] = frand(-1.0f, 1.0f);
}

static void build_source(source_t* s) {
    mesh_t* m = &s->mesh;
    int junk = rnd(3) == 0;
    u32 vc = 0, ic = 0;
    geometry_vertex_t* verts = NULL;
    u32* idx = NULL;
    int shape = (int)rnd(10);

    memset(s, 0, sizeof *s);
    for (int i = 0; i < 63; i++) m->name[i] = (char)('a' + rnd(26));
    m->id = next_u32();
    m->flags = next_u32();

    if (shape <= 3) {
        /* Grid (or tube when shape == 1), possibly jittered or folded. */
        u32 w = 2 + rnd(rnd(12) == 0 ? 20 : 7), h = 2 + rnd(rnd(12) == 0 ? 20 : 7);
        int tube = shape == 1;
        float jitter = shape == 2 ? frand(0.0f, 0.3f) : 0.0f;
        float spacing = rnd(4) == 0 ? 1e-4f : 1.0f;
        vc = w * h;
        verts = (geometry_vertex_t*)calloc(vc, sizeof *verts);
        for (u32 y = 0; y < h; y++) {
            for (u32 x = 0; x < w; x++) {
                float px = (float)x * spacing, py = (float)y * spacing, pz = 0.0f;
                if (tube) {
                    float ang = 6.2831853f * (float)x / (float)w;
                    px = cosf(ang);
                    pz = sinf(ang);
                }
                if (shape == 3) pz = (x % 2) ? 1.0f : 0.0f;
                px += frand(-jitter, jitter);
                py += frand(-jitter, jitter);
                random_vertex(&verts[y * w + x], px, py, pz, junk);
                if (rnd(3)) set_vec(&verts[y * w + x].normal, 0.0f, 0.0f, 1.0f, junk);
                float* t = (float*)&verts[y * w + x].texcoord;
                t[0] = (float)x / (float)w;
                t[1] = (float)y / (float)h;
            }
        }
        u32 cols = tube ? w : w - 1;
        ic = cols * (h - 1) * 6;
        idx = (u32*)malloc((ic + 3) * sizeof *idx);
        u32 n = 0;
        for (u32 y = 0; y + 1 < h; y++) {
            for (u32 x = 0; x < cols; x++) {
                u32 x1 = (x + 1) % w;
                u32 a = y * w + x, b = y * w + x1, c = (y + 1) * w + x, d = (y + 1) * w + x1;
                idx[n++] = a;
                idx[n++] = c;
                idx[n++] = b;
                idx[n++] = b;
                idx[n++] = c;
                idx[n++] = d;
            }
        }
    } else if (shape <= 6) {
        /* Triangle soup over a small cloud, with repeats and bad indices. */
        vc = 1 + rnd(40);
        ic = 3 * rnd(60);
        verts = (geometry_vertex_t*)calloc(vc, sizeof *verts);
        for (u32 i = 0; i < vc; i++) {
            float x = frand(-2, 2), y = frand(-2, 2), z = frand(-2, 2);
            if (i > 0 && rnd(5) == 0) {
                /* Seam: a near-duplicate corner with different UVs. */
                const float* p = (const float*)&verts[i - 1].position;
                x = p[0] + frand(-1e-4f, 1e-4f);
                y = p[1];
                z = p[2];
            }
            random_vertex(&verts[i], x, y, z, junk);
            if (rnd(25) == 0) ((float*)&verts[i].position)[rnd(3)] = special_float();
            if (rnd(25) == 0) ((float*)&verts[i].normal)[rnd(3)] = special_float();
            if (rnd(30) == 0) ((float*)&verts[i].texcoord)[rnd(2)] = special_float();
        }
        idx = (u32*)malloc((ic + 3) * sizeof *idx);
        for (u32 i = 0; i < ic; i++) {
            idx[i] = rnd(vc);
            if (rnd(40) == 0) idx[i] = vc + rnd(4);
            if (i % 3 && rnd(15) == 0) idx[i] = idx[i - 1];
        }
    } else if (shape == 7) {
        /* A fan around one centre vertex (closed ring or open). */
        u32 ring = 3 + rnd(12);
        int closed = rnd(2);
        vc = ring + 1;
        verts = (geometry_vertex_t*)calloc(vc, sizeof *verts);
        random_vertex(&verts[0], 0, 0, 0, junk);
        for (u32 i = 0; i < ring; i++) {
            float ang = 6.2831853f * (float)i / (float)ring;
            random_vertex(&verts[i + 1], cosf(ang), sinf(ang), frand(-0.2f, 0.2f), junk);
        }
        u32 tris = closed ? ring : ring - 1;
        ic = tris * 3;
        idx = (u32*)malloc((ic + 3) * sizeof *idx);
        for (u32 i = 0; i < tris; i++) {
            idx[3 * i] = 0;
            idx[3 * i + 1] = 1 + i;
            idx[3 * i + 2] = 1 + (i + 1) % ring;
        }
    } else if (shape == 8) {
        /* Tiny meshes: 1-4 vertices, 0-2 triangles. */
        vc = 1 + rnd(4);
        ic = 3 * rnd(3) + rnd(3);
        verts = (geometry_vertex_t*)calloc(vc, sizeof *verts);
        for (u32 i = 0; i < vc; i++) random_vertex(&verts[i], frand(-1, 1), frand(-1, 1), 0, junk);
        idx = (u32*)malloc((ic + 3) * sizeof *idx);
        for (u32 i = 0; i < ic; i++) idx[i] = rnd(vc + 1);
    } else {
        /* Degenerate headers: no vertices, NULL arrays, no indices. */
        switch (rnd(4)) {
        case 0: vc = 0; break;
        case 1: vc = 3; break; /* vertices left NULL */
        case 2:
            vc = 3;
            verts = (geometry_vertex_t*)calloc(vc, sizeof *verts);
            for (u32 i = 0; i < vc; i++) random_vertex(&verts[i], (float)i, (float)(i % 2), 0, junk);
            ic = 0;
            break;
        default:
            vc = 3;
            verts = (geometry_vertex_t*)calloc(vc, sizeof *verts);
            for (u32 i = 0; i < vc; i++) random_vertex(&verts[i], (float)i, (float)(i % 2), 0, junk);
            ic = 6; /* indices left NULL */
            break;
        }
    }

    /* Index counts that are not a multiple of 3. */
    if (idx && ic > 0 && rnd(8) == 0) {
        u32 extra = 1 + rnd(2);
        for (u32 i = 0; i < extra; i++) idx[ic + i] = rnd(vc ? vc : 1);
        ic += extra;
    }

    m->vertices = verts;
    m->vertex_count = vc;
    m->vertex_capacity = vc + rnd(3);
    m->indices = idx;
    m->index_count = ic;
    m->index_capacity = ic;

    /* Submeshes. */
    u32 sc = rnd(4) == 0 ? 0 : (rnd(2) ? 1 : 2 + rnd(5));
    if (sc && rnd(10) == 0) {
        m->submeshes = NULL; /* count without a table */
    } else if (sc) {
        m->submeshes = (submesh_t*)malloc(sc * sizeof(submesh_t));
        unsigned char* p = (unsigned char*)m->submeshes;
        for (size_t i = 0; i < sc * sizeof(submesh_t); i++) p[i] = (unsigned char)next_u32();
        for (u32 i = 0; i < sc; i++) {
            submesh_t* sm = &m->submeshes[i];
            switch (rnd(4)) {
            case 0: break; /* random words */
            case 1:
                sm->index_start = 0xFFFFFFF0u + rnd(16);
                sm->index_count = rnd(64);
                break;
            default:
                sm->index_start = rnd(ic + 6);
                sm->index_count = rnd(ic + 6);
                sm->vertex_start = rnd(vc + 1);
                sm->vertex_count = rnd(vc + 6);
            }
        }
    }
    m->submesh_count = sc;
    for (int i = 0; i < MESH_MAX_LODS; i++) {
        m->lods[i].index_start = next_u32();
        m->lods[i].index_count = next_u32();
    }
    m->lod_count = rnd(9);
    for (int i = 0; i < MESH_MAX_MATERIALS; i++) m->material_ids[i] = next_u32();
    m->material_count = rnd(21);
    m->ref_count = 1 + rnd(3);
    m->last_accessed_frame = next_u32();

    /* Snapshots, to check the source is left alone. */
    memcpy(s->snapshot, m, sizeof(mesh_t));
    s->vbytes = verts ? vc * sizeof *verts : 0;
    s->ibytes = idx ? ic * sizeof *idx : 0;
    s->sbytes = m->submeshes ? sc * sizeof(submesh_t) : 0;
    s->vcopy = malloc(s->vbytes + 1);
    s->icopy = malloc(s->ibytes + 1);
    s->scopy = malloc(s->sbytes + 1);
    if (s->vbytes) memcpy(s->vcopy, verts, s->vbytes);
    if (s->ibytes) memcpy(s->icopy, idx, s->ibytes);
    if (s->sbytes) memcpy(s->scopy, m->submeshes, s->sbytes);
}

static void check_source(const source_t* s) {
    const mesh_t* m = &s->mesh;
    check_bytes("source header", s->snapshot, m, sizeof(mesh_t));
    if (s->vbytes) check_bytes("source vertices", s->vcopy, m->vertices, s->vbytes);
    if (s->ibytes) check_bytes("source indices", s->icopy, m->indices, s->ibytes);
    if (s->sbytes) check_bytes("source submeshes", s->scopy, m->submeshes, s->sbytes);
}

static void free_source(source_t* s) {
    free(s->mesh.vertices);
    free(s->mesh.indices);
    free(s->mesh.submeshes);
    free(s->vcopy);
    free(s->icopy);
    free(s->scopy);
}

static void plan_failures(void) {
    g_fail_create_plan = -1;
    g_fail_alloc_plan = -1;
    if (rnd(12) == 0) g_fail_create_plan = (int)rnd(4);
    if (rnd(12) == 0) g_fail_alloc_plan = (int)rnd(4);
}

/* Destroys both chains (each with its own side's function) and compares the
 * mesh_destroy calls. Sometimes edits both chains the same way first. */
static void destroy_chains(lod_chain_t* cc, lod_chain_t* rc) {
    mesh_t* lods_c[8];
    mesh_t* lods_rs[8];
    mesh_t* extra[2][8];
    int n_extra = 0;
    if (!cc || !rc) {
        g_fail_create_plan = g_fail_alloc_plan = -1;
        begin("lod_chain_destroy(NULL)");
        c_ref_lod_chain_destroy(cc ? NULL : cc);
        mid();
        lod_chain_destroy(rc ? NULL : rc);
        end_output();
        compare_logs(NULL, NULL, 0);
        if (cc) c_ref_lod_chain_destroy(cc);
        if (rc) lod_chain_destroy(rc);
        return;
    }
    memcpy(lods_c, cc->lods, sizeof lods_c);
    memcpy(lods_rs, rc->lods, sizeof lods_rs);
    u32 n = cc->lod_count < rc->lod_count ? cc->lod_count : rc->lod_count;
    if (n > 8) n = 8;
    switch (rnd(5)) {
    case 0: /* NULL entry: that mesh is skipped (freed here instead) */
        if (n > 1) {
            u32 k = 1 + rnd(n - 1);
            extra[0][n_extra] = cc->lods[k];
            extra[1][n_extra] = rc->lods[k];
            n_extra++;
            cc->lods[k] = NULL;
            rc->lods[k] = NULL;
        }
        break;
    case 1: /* lowered count: the tail is not destroyed */
        if (n > 1) {
            u32 keep = rnd(n);
            for (u32 k = keep > 1 ? keep : 1; k < n; k++) {
                extra[0][n_extra] = cc->lods[k];
                extra[1][n_extra] = rc->lods[k];
                n_extra++;
            }
            cc->lod_count = keep;
            rc->lod_count = keep;
        }
        break;
    case 2: /* shared mesh: destroy only drops a reference */
        if (n > 1) {
            u32 k = 1 + rnd(n - 1);
            cc->lods[k]->ref_count = 2;
            rc->lods[k]->ref_count = 2;
            extra[0][n_extra] = cc->lods[k];
            extra[1][n_extra] = rc->lods[k];
            n_extra++;
        }
        break;
    default: break;
    }
    g_fail_create_plan = g_fail_alloc_plan = -1;
    begin("lod_chain_destroy");
    c_ref_lod_chain_destroy(cc);
    mid();
    lod_chain_destroy(rc);
    end_output();
    compare_logs(lods_c, lods_rs, 8);
    for (int i = 0; i < n_extra; i++) {
        check_long("kept mesh ref_count", extra[0][i]->ref_count, extra[1][i]->ref_count);
        real_mesh_destroy(extra[0][i]);
        real_mesh_destroy(extra[1][i]);
    }
}

static void step_random(void) {
    source_t src;
    lod_generation_config_t cfg;
    int use_cfg = rnd(5) != 0;
    build_source(&src);
    const mesh_t* srcp = rnd(40) == 0 ? NULL : &src.mesh;
    random_config(&cfg);
    plan_failures();

    switch (rnd(5)) {
    case 0: {
        float r = pick_ratio();
        begin("qem_simplify");
        mesh_t* a = c_ref_qem_simplify(srcp, r);
        mid();
        mesh_t* b = qem_simplify(srcp, r);
        end_output();
        compare_logs(NULL, NULL, 0);
        compare_mesh(a, b);
        if (a) real_mesh_destroy(a);
        if (b) real_mesh_destroy(b);
        break;
    }
    case 1: {
        float r = pick_ratio();
        float ea = bits_f(0x7fc00042u), eb = ea;
        int use_err = rnd(4) != 0;
        begin("qem_simplify_advanced");
        mesh_t* a = c_ref_qem_simplify_advanced(srcp, r, use_cfg ? &cfg : NULL, use_err ? &ea : NULL);
        mid();
        mesh_t* b = qem_simplify_advanced(srcp, r, use_cfg ? &cfg : NULL, use_err ? &eb : NULL);
        end_output();
        compare_logs(NULL, NULL, 0);
        compare_mesh(a, b);
        check_float("out_error", ea, eb);
        if (a) real_mesh_destroy(a);
        if (b) real_mesh_destroy(b);
        break;
    }
    case 2: {
        float ratios[6];
        for (int i = 0; i < 6; i++) ratios[i] = pick_ratio();
        u32 count = rnd(7);
        const float* rp = rnd(30) == 0 ? NULL : ratios;
        begin("lod_generate_chain");
        lod_chain_t* a = c_ref_lod_generate_chain(srcp, rp, count);
        mid();
        lod_chain_t* b = lod_generate_chain(srcp, rp, count);
        end_output();
        compare_logs(NULL, NULL, 0);
        compare_chain(a, b, srcp);
        check_source(&src);
        destroy_chains(a, b);
        break;
    }
    case 3: {
        begin("lod_generate_chain_advanced");
        lod_chain_t* a = c_ref_lod_generate_chain_advanced(srcp, use_cfg ? &cfg : NULL);
        mid();
        lod_chain_t* b = lod_generate_chain_advanced(srcp, use_cfg ? &cfg : NULL);
        end_output();
        compare_logs(NULL, NULL, 0);
        compare_chain(a, b, srcp);
        check_source(&src);
        destroy_chains(a, b);
        break;
    }
    default: {
        begin("lod_get_default_config");
        lod_generation_config_t a = c_ref_lod_get_default_config();
        mid();
        lod_generation_config_t b = lod_get_default_config();
        end_output();
        compare_config(&a, &b);
        break;
    }
    }
    check_source(&src);
    free_source(&src);
}

int main(void) {
    const char* tmp = getenv("TMPDIR");
    if (!tmp) tmp = getenv("TEMP");
    if (!tmp) tmp = "/tmp";
    snprintf(g_out_path, sizeof g_out_path, "%s/lod_generator_parity_%lu.out", tmp,
             (unsigned long)(next_u32() ^ (uint32_t)(uintptr_t)&g_rng));
    if (!freopen(g_out_path, "wb", stdout)) {
        fprintf(stderr, "cannot redirect stdout to %s\n", g_out_path);
        return 2;
    }
    g_reader = fopen(g_out_path, "rb");
    if (!g_reader) {
        fprintf(stderr, "cannot read back %s\n", g_out_path);
        return 2;
    }

    /* Layout the Rust side assumes. */
#if UINTPTR_MAX == 0xFFFFFFFFFFFFFFFFu
    check_long("sizeof(mesh_t)", 416, (long)sizeof(mesh_t));
    check_long("offsetof(mesh_t, bounds)", 288, (long)offsetof(mesh_t, bounds));
    check_long("offsetof(mesh_t, material_ids)", 216, (long)offsetof(mesh_t, material_ids));
    check_long("sizeof(lod_chain_t)", 176, (long)sizeof(lod_chain_t));
    check_long("offsetof(lod_chain_t, config)", 132, (long)offsetof(lod_chain_t, config));
#endif
    check_long("sizeof(geometry_vertex_t)", 64, (long)sizeof(geometry_vertex_t));
    check_long("sizeof(submesh_t)", 96, (long)sizeof(submesh_t));
    check_long("sizeof(lod_generation_config_t)", 44, (long)sizeof(lod_generation_config_t));

    for (g_step = 0; g_step < STEPS; g_step++) step_random();

    fclose(g_reader);
    fclose(stdout);
    remove(g_out_path);

    fprintf(stderr, "lod_generator parity: %ld steps, %ld checks, %ld mismatches\n", (long)STEPS, g_checks,
            g_mismatches);
    if (g_mismatches && !PARITY_REPORT_ONLY) return 1;
    return 0;
}
