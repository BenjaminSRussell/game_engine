/*
 * landscape_spline_parity_test.c
 *
 * Runs the original landscape spline (src/engine/environment/landscape_spline.c,
 * built with its six exports renamed to c_ref_*) and the Rust port
 * (rust/engine_env_landscape_spline) side by side.
 *
 * Per seed, one spline per side goes through random operations: add_point
 * (random positions with NaN, infinities, denormals and random fourth lanes;
 * past SPLINE_MAX_POINTS; NULL spline), eval_position and eval_tangent (NULL
 * spline, every point count, t inside and outside [0, 1], exact segment
 * boundaries, -0.0 and NaN), generate_mesh (NULL spline, NULL callback, a
 * callback that counts calls) and direct field changes (point_count,
 * closed_loop, segment_length). After every operation the driver compares the
 * whole LandscapeSpline of both sides byte for byte, and every evaluation
 * result: x, y, z of positions (the fourth lane of an interpolated position
 * is uninitialised in C), all four lanes of tangents, floats by bits with any
 * NaN matching any NaN. At the end of a seed each side's spline is destroyed
 * by the other side's destroy (both use the C library's calloc/free).
 *
 * (u32)segment_t is undefined in C for segment_t <= -1, >= 2^32 or infinite
 * (the port saturates, as AArch64 does; x86-64 GCC keeps the low 32 bits), so
 * t is redrawn until t * (n - 1) is NaN or inside (-1, 2^32).
 */

#include "environment/landscape_spline.h"

#include <math.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifndef PARITY_REPORT_ONLY
#define PARITY_REPORT_ONLY 0
#endif

#define SEEDS 1000
#define OPS 300

_Static_assert(sizeof(Vec3) == 16 && _Alignof(Vec3) == 16, "Vec3 layout");
_Static_assert(sizeof(SplineControlPoint) == 64, "SplineControlPoint layout");
_Static_assert(offsetof(SplineControlPoint, tangent_in) == 16, "SplineControlPoint layout");
_Static_assert(offsetof(SplineControlPoint, tangent_out) == 32, "SplineControlPoint layout");
_Static_assert(offsetof(SplineControlPoint, width) == 48, "SplineControlPoint layout");
_Static_assert(offsetof(SplineControlPoint, roll) == 52, "SplineControlPoint layout");
_Static_assert(offsetof(LandscapeSpline, point_count) == 8192, "LandscapeSpline layout");
_Static_assert(offsetof(LandscapeSpline, closed_loop) == 8196, "LandscapeSpline layout");
_Static_assert(offsetof(LandscapeSpline, segment_length) == 8200, "LandscapeSpline layout");
_Static_assert(offsetof(LandscapeSpline, mesh_profile_path) == 8204, "LandscapeSpline layout");
_Static_assert(sizeof(LandscapeSpline) == 8336, "LandscapeSpline layout");

typedef void (*MeshCb)(Vec3 p1, Vec3 p2, Vec3 p3, Vec3 normal);

LandscapeSpline *c_ref_landscape_spline_create(void);
void c_ref_landscape_spline_add_point(LandscapeSpline *spline, Vec3 pos, f32 width);
void c_ref_landscape_spline_destroy(LandscapeSpline *spline);
Vec3 c_ref_landscape_spline_eval_position(LandscapeSpline *spline, f32 t);
Vec3 c_ref_landscape_spline_eval_tangent(LandscapeSpline *spline, f32 t);
void c_ref_landscape_spline_generate_mesh(LandscapeSpline *spline, MeshCb cb);

/* ---- checks ---- */

static unsigned long long g_checks, g_mismatches;
static unsigned long long g_by_kind[8];
static const char *const g_kind_names[8] = {"create",        "struct",        "eval_position",
                                            "eval_tangent",  "mesh_callback", "null_calls",
                                            "unused",        "unused"};

static void check(int kind, int ok, unsigned seed, int op, const char *what) {
    g_checks++;
    g_by_kind[kind]++;
    if (!ok) {
        if (g_mismatches < 20)
            fprintf(stderr, "MISMATCH seed=%u op=%d %s\n", seed, op, what);
        g_mismatches++;
    }
}

static uint32_t fbits(f32 f) {
    uint32_t u;
    memcpy(&u, &f, 4);
    return u;
}

static f32 bitsf(uint32_t u) {
    f32 f;
    memcpy(&f, &u, 4);
    return f;
}

/* Floats by bits; any NaN matches any NaN. */
static int feq(f32 a, f32 b) {
    if (a != a && b != b)
        return 1;
    return fbits(a) == fbits(b);
}

/* ---- random ---- */

static uint64_t g_rng;

static uint64_t next_u64(void) {
    uint64_t z = (g_rng += 0x9E3779B97F4A7C15ull);
    z = (z ^ (z >> 30)) * 0xBF58476D1CE4E5B9ull;
    z = (z ^ (z >> 27)) * 0x94D049BB133111EBull;
    return z ^ (z >> 31);
}

static uint32_t rnd(uint32_t n) { return (uint32_t)(next_u64() % n); }

static f32 unit(void) { return (f32)(next_u64() >> 40) / (f32)(1u << 24); }

static f32 rand_float(void) {
    switch (rnd(10)) {
    case 0: {
        static const uint32_t specials[] = {
            0x00000000u, 0x80000000u, 0x7F800000u, 0xFF800000u, 0x7FC00000u,
            0xFFC00001u, 0x7F812345u, 0x00000001u, 0x807FFFFFu, 0x7F7FFFFFu,
            0xFF7FFFFFu, 0x3F800000u, 0xBF800000u, 0x00800000u};
        return bitsf(specials[rnd(sizeof specials / sizeof specials[0])]);
    }
    case 1:
        return bitsf((uint32_t)next_u64());
    case 2:
        return (f32)((int32_t)rnd(41) - 20);
    case 3:
        return (unit() - 0.5f) * 2e6f;
    default:
        return (unit() - 0.5f) * 2000.0f;
    }
}

static Vec3 rand_vec(void) {
    Vec3 v;
    v.x = rand_float();
    v.y = rand_float();
    v.z = rand_float();
    v._w = rnd(2) ? rand_float() : 0.0f;
    return v;
}

static f32 rand_t_raw(u32 n) {
    f32 segs = n > 1 ? (f32)(n - 1) : 1.0f;
    switch (rnd(12)) {
    case 0: {
        static const uint32_t specials[] = {0x00000000u, 0x80000000u, 0x3F800000u,
                                            0x7FC00000u, 0xFFC00000u, 0x00000001u,
                                            0x3F7FFFFFu, 0x3F800001u, 0x7F800000u,
                                            0xFF800000u, 0xBF800000u, 0x4F800000u};
        return bitsf(specials[rnd(sizeof specials / sizeof specials[0])]);
    }
    case 1:
    case 2:
        /* Exact segment boundary. */
        return (f32)rnd((uint32_t)segs + 1) / segs;
    case 3:
        /* Just below / above a boundary. */
        return nextafterf((f32)rnd((uint32_t)segs + 1) / segs, rnd(2) ? 2.0f : -2.0f);
    case 4:
        return -unit() / segs;
    case 5:
        return 1.0f + unit() * 1000.0f;
    case 6:
        return bitsf((uint32_t)next_u64());
    case 7:
        return (unit() - 0.5f) * 1e10f;
    default:
        return unit();
    }
}

static f32 rand_t(u32 n) {
    for (;;) {
        f32 t = rand_t_raw(n);
        if (n < 2)
            return t;
        f32 seg = t * (f32)(n - 1);
        if (seg != seg || (seg > -1.0f && seg < 4294967296.0f))
            return t;
    }
}

/* ---- sides ---- */

enum { SIDE_C = 0, SIDE_RS = 1 };

static int g_mesh_calls[2];
static void mesh_cb_c(Vec3 a, Vec3 b, Vec3 c, Vec3 n) {
    (void)a, (void)b, (void)c, (void)n;
    g_mesh_calls[SIDE_C]++;
}
static void mesh_cb_rs(Vec3 a, Vec3 b, Vec3 c, Vec3 n) {
    (void)a, (void)b, (void)c, (void)n;
    g_mesh_calls[SIDE_RS]++;
}

static int vec_xyz_eq(Vec3 a, Vec3 b) { return feq(a.x, b.x) && feq(a.y, b.y) && feq(a.z, b.z); }
static int vec4_eq(Vec3 a, Vec3 b) { return vec_xyz_eq(a, b) && feq(a._w, b._w); }

static void compare_splines(LandscapeSpline *c, LandscapeSpline *r, unsigned seed, int op) {
    check(1, memcmp(c, r, sizeof(LandscapeSpline)) == 0, seed, op, "struct bytes");
}

static void run_seed(unsigned seed) {
    g_rng = 0xC0FFEEull * (seed + 1);

    LandscapeSpline *c = c_ref_landscape_spline_create();
    LandscapeSpline *r = landscape_spline_create();
    if (!c || !r) {
        fprintf(stderr, "allocation failed\n");
        exit(2);
    }
    check(0, c->point_count == 0 && fbits(c->segment_length) == 0x3F800000u, seed, -1,
          "C create defaults");
    compare_splines(c, r, seed, -1);

    for (int op = 0; op < OPS; op++) {
        uint32_t kind = rnd(100);
        if (kind < 35) {
            /* add_point; runs past SPLINE_MAX_POINTS on long seeds. */
            Vec3 pos = rand_vec();
            f32 w = rand_float();
            int reps = rnd(10) == 0 ? (int)rnd(40) + 1 : 1;
            for (int i = 0; i < reps; i++) {
                c_ref_landscape_spline_add_point(c, pos, w);
                landscape_spline_add_point(r, pos, w);
                pos.x = rand_float();
            }
        } else if (kind < 65) {
            f32 t = rand_t(c->point_count);
            Vec3 a = c_ref_landscape_spline_eval_position(c, t);
            Vec3 b = landscape_spline_eval_position(r, t);
            if (!vec_xyz_eq(a, b)) {
                char msg[160];
                snprintf(msg, sizeof msg,
                         "eval_position n=%u t=%08x c=(%08x %08x %08x) rs=(%08x %08x %08x)",
                         c->point_count, fbits(t), fbits(a.x), fbits(a.y), fbits(a.z),
                         fbits(b.x), fbits(b.y), fbits(b.z));
                check(2, 0, seed, op, msg);
            } else {
                check(2, 1, seed, op, "");
            }
        } else if (kind < 75) {
            f32 t = rand_float();
            Vec3 a = c_ref_landscape_spline_eval_tangent(c, t);
            Vec3 b = landscape_spline_eval_tangent(r, t);
            check(3, vec4_eq(a, b), seed, op, "eval_tangent");
        } else if (kind < 80) {
            int with_cb = (int)rnd(2);
            c_ref_landscape_spline_generate_mesh(c, with_cb ? mesh_cb_c : NULL);
            landscape_spline_generate_mesh(r, with_cb ? mesh_cb_rs : NULL);
            check(4, g_mesh_calls[SIDE_C] == g_mesh_calls[SIDE_RS], seed, op, "mesh calls");
        } else if (kind < 88) {
            /* NULL spline on every export. */
            f32 t = rand_float();
            Vec3 pos = rand_vec();
            c_ref_landscape_spline_add_point(NULL, pos, 1.0f);
            landscape_spline_add_point(NULL, pos, 1.0f);
            c_ref_landscape_spline_destroy(NULL);
            landscape_spline_destroy(NULL);
            c_ref_landscape_spline_generate_mesh(NULL, mesh_cb_c);
            landscape_spline_generate_mesh(NULL, mesh_cb_rs);
            check(5, vec4_eq(c_ref_landscape_spline_eval_position(NULL, t),
                             landscape_spline_eval_position(NULL, t)),
                  seed, op, "eval_position(NULL)");
            check(5, vec4_eq(c_ref_landscape_spline_eval_tangent(NULL, t),
                             landscape_spline_eval_tangent(NULL, t)),
                  seed, op, "eval_tangent(NULL)");
            check(5, g_mesh_calls[SIDE_C] == g_mesh_calls[SIDE_RS], seed, op,
                  "mesh calls (NULL)");
        } else {
            /* Direct field changes, the same on both sides. */
            switch (rnd(4)) {
            case 0:
            case 1: {
                u32 n = rnd(SPLINE_MAX_POINTS + 1);
                c->point_count = n;
                r->point_count = n;
                break;
            }
            case 2:
                c->closed_loop = !c->closed_loop;
                r->closed_loop = !r->closed_loop;
                break;
            default: {
                f32 s = rand_float();
                c->segment_length = s;
                r->segment_length = s;
                break;
            }
            }
        }
        compare_splines(c, r, seed, op);
    }

    /* Cross destroy: both sides allocate with the C library's calloc. */
    if (seed & 1) {
        c_ref_landscape_spline_destroy(r);
        landscape_spline_destroy(c);
    } else {
        c_ref_landscape_spline_destroy(c);
        landscape_spline_destroy(r);
    }
}

int main(void) {
    for (unsigned seed = 0; seed < SEEDS; seed++)
        run_seed(seed);

    printf("landscape_spline parity: %u seeds x %d ops\n", SEEDS, OPS);
    for (int k = 0; k < 6; k++)
        printf("  %-14s %llu checks\n", g_kind_names[k], g_by_kind[k]);
    printf("checks=%llu mismatches=%llu\n", g_checks, g_mismatches);
    if (g_mismatches && !PARITY_REPORT_ONLY)
        return 1;
    return 0;
}
