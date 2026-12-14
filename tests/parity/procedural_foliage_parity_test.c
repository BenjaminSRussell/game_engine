/*
 * procedural_foliage_parity_test.c
 *
 * Runs the original procedural foliage spawner
 * (src/engine/environment/procedural/procedural_foliage.c, built with its
 * three exports renamed to c_ref_*) and the Rust port
 * (rust/engine_env_procedural_foliage) side by side. Both sides draw from the
 * same C library srand/rand and acosf, and each simulate reseeds with srand,
 * so a seed must place the same instances bit for bit on both sides. The
 * driver itself never calls rand (it uses its own splitmix64).
 *
 * Per seed, one spawner per side goes through random add_type calls (random
 * types, NULL spawner, more than MAX_FOLIAGE_TYPES), direct field changes
 * (area, origin, seed, type_count, terrain provider: none, height only,
 * height and normal) and simulate calls (NULL spawner, NULL callback). Terrain
 * queries return planes and normals whose Y runs past [-1, 1] (so acosf gives
 * NaN) and inject NaN heights; type fields include NaN, infinities, reversed
 * ranges and zero/negative densities. The spawn callback sometimes changes
 * the spawner mid-run (halves the width, zeroes type_count, adds a type
 * through the side's own add_type, drops get_height), which the C loop sees
 * because it re-reads those fields.
 *
 * After every operation the driver compares the full recorded call stream
 * (every terrain query with its arguments, every spawn callback with the mesh
 * pointer as an offset into the spawner, the mesh string, all four lanes of
 * pos and scale and the rotation, floats by bits; any NaN matches any NaN,
 * see fkey) and every field of both spawners, floats by bits.
 */

#include "environment/procedural_foliage.h"

#include <math.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifndef PARITY_REPORT_ONLY
#define PARITY_REPORT_ONLY 0
#endif

#define SEEDS 300
#define OPS 40

_Static_assert(sizeof(Vec3) == 16 && _Alignof(Vec3) == 16, "Vec3 layout");
_Static_assert(sizeof(FoliageType) == 236, "FoliageType layout");
_Static_assert(offsetof(FoliageType, density) == 128, "FoliageType layout");
_Static_assert(offsetof(FoliageType, lock_scale_xy) == 144, "FoliageType layout");
_Static_assert(offsetof(FoliageType, random_pitch_angle) == 148, "FoliageType layout");
_Static_assert(offsetof(FoliageType, random_yaw) == 152, "FoliageType layout");
_Static_assert(offsetof(FoliageType, min_slope) == 156, "FoliageType layout");
_Static_assert(offsetof(FoliageType, max_height) == 168, "FoliageType layout");
_Static_assert(offsetof(FoliageType, layer_name) == 172, "FoliageType layout");
_Static_assert(offsetof(ProceduralFoliageSpawner, type_count) == 7552, "spawner layout");
_Static_assert(offsetof(ProceduralFoliageSpawner, origin) == 7568, "spawner layout");
_Static_assert(offsetof(ProceduralFoliageSpawner, width) == 7584, "spawner layout");
_Static_assert(offsetof(ProceduralFoliageSpawner, random_seed) == 7592, "spawner layout");
_Static_assert(offsetof(ProceduralFoliageSpawner, tile_size) == 7596, "spawner layout");
_Static_assert(offsetof(ProceduralFoliageSpawner, get_height) == 7600, "spawner layout");
_Static_assert(offsetof(ProceduralFoliageSpawner, terrain_user_data) == 7616, "spawner layout");
_Static_assert(sizeof(ProceduralFoliageSpawner) == 7632, "spawner layout");

typedef void (*SpawnCb)(const char *mesh, Vec3 pos, Vec3 scale, f32 rot);

ProceduralFoliageSpawner *c_ref_foliage_spawner_create(void);
void c_ref_foliage_spawner_add_type(ProceduralFoliageSpawner *spawner, FoliageType type);
void c_ref_foliage_spawner_simulate(ProceduralFoliageSpawner *spawner, u32 steps, SpawnCb cb);

enum { SIDE_C = 0, SIDE_RS = 1 };

static ProceduralFoliageSpawner *api_create(int side) {
    return side == SIDE_C ? c_ref_foliage_spawner_create() : foliage_spawner_create();
}
static void api_add_type(int side, ProceduralFoliageSpawner *s, FoliageType t) {
    if (side == SIDE_C)
        c_ref_foliage_spawner_add_type(s, t);
    else
        foliage_spawner_add_type(s, t);
}
static void api_simulate(int side, ProceduralFoliageSpawner *s, u32 steps, SpawnCb cb) {
    if (side == SIDE_C)
        c_ref_foliage_spawner_simulate(s, steps, cb);
    else
        foliage_spawner_simulate(s, steps, cb);
}

/* ---- driver PRNG (never libc rand) ---- */
static uint64_t g_rng;
static uint64_t next_u64(void) {
    uint64_t z = (g_rng += 0x9E3779B97F4A7C15ull);
    z = (z ^ (z >> 30)) * 0xBF58476D1CE4E5B9ull;
    z = (z ^ (z >> 27)) * 0x94D049BB133111EBull;
    return z ^ (z >> 31);
}
static uint32_t rnd(uint32_t n) { return n ? (uint32_t)(next_u64() % n) : 0; }
static float rf(float lo, float hi) {
    return lo + (float)((double)(next_u64() >> 11) / 9007199254740992.0) * (hi - lo);
}
/* Mostly ordinary values in [lo, hi]; sometimes NaN, +-inf, -0 or the ends. */
static float rf_wild(float lo, float hi) {
    switch (rnd(40)) {
    case 0: return NAN;
    case 1: return INFINITY;
    case 2: return -INFINITY;
    case 3: return -0.0f;
    case 4: return lo;
    case 5: return hi;
    default: return rf(lo, hi);
    }
}

static uint32_t fbits(float f) {
    uint32_t u;
    memcpy(&u, &f, 4);
    return u;
}
static uint32_t fkey(float f) { return isnan(f) ? 0x7fc00000u : fbits(f); }

/* ---- comparison ---- */
static unsigned long g_checks, g_mismatches, g_spawns, g_terrain_calls, g_simulates;
static int g_seed, g_step;
static const char *g_op = "";

static void mismatch(const char *what, long long c, long long r) {
    g_mismatches++;
    if (g_mismatches <= 40)
        fprintf(stderr, "MISMATCH seed %d step %d op %s: %s: C %lld, Rust %lld\n", g_seed, g_step,
                g_op, what, c, r);
}
static void check(const char *what, long long c, long long r) {
    g_checks++;
    if (c != r)
        mismatch(what, c, r);
}

/* ---- recorded call stream ---- */
#define REC_ARGS 10
typedef struct {
    int kind; /* 1 height, 2 normal, 3 spawn */
    long long a[REC_ARGS];
} Rec;

typedef struct {
    Rec *recs;
    size_t count, cap;
} Log;
static Log g_log[2];

static Rec *rec_new(int side, int kind) {
    Log *l = &g_log[side];
    if (l->count == l->cap) {
        l->cap = l->cap ? l->cap * 2 : 4096;
        l->recs = realloc(l->recs, l->cap * sizeof(Rec));
        if (!l->recs) {
            fprintf(stderr, "out of memory\n");
            exit(2);
        }
    }
    Rec *r = &l->recs[l->count++];
    memset(r, 0, sizeof(*r));
    r->kind = kind;
    return r;
}

/* ---- terrain providers (one per side, identical parameters) ---- */
typedef struct {
    float a, b, c;          /* height = a * x + b * z + c */
    unsigned nan_every;     /* every Nth height query returns NaN (0: never) */
    float ny_base, ny_amp;  /* normal.y = ny_base + ny_amp * (x - floorf(x)) */
    float nw;               /* value written to the normal's x, z and _w lanes */
    unsigned calls;
} Terrain;
static Terrain g_terrain[2];
static int g_side;

static long long ud_key(int side, void *ud) {
    if (!ud)
        return 0;
    return ud == (void *)&g_terrain[side] ? 1 : 2;
}

static f32 terrain_height(f32 x, f32 z, void *ud) {
    Rec *r = rec_new(g_side, 1);
    r->a[0] = fkey(x);
    r->a[1] = fkey(z);
    r->a[2] = ud_key(g_side, ud);
    Terrain *t = ud ? (Terrain *)ud : &g_terrain[g_side];
    t->calls++;
    if (t->nan_every && t->calls % t->nan_every == 0)
        return NAN;
    return t->a * x + t->b * z + t->c;
}

static void terrain_normal(f32 x, f32 z, Vec3 *out, void *ud) {
    Rec *r = rec_new(g_side, 2);
    r->a[0] = fkey(x);
    r->a[1] = fkey(z);
    r->a[2] = ud_key(g_side, ud);
    Terrain *t = ud ? (Terrain *)ud : &g_terrain[g_side];
    out->x = t->nw;
    out->y = t->ny_base + t->ny_amp * (x - floorf(x));
    out->z = t->nw;
    out->_w = t->nw;
}

/* ---- spawn callback ---- */
static ProceduralFoliageSpawner *g_sp[2];
static int g_cb_mode;
static unsigned g_cb_trigger, g_cb_calls;
static FoliageType g_cb_extra;

static void spawn_cb(const char *mesh, Vec3 pos, Vec3 scale, f32 rot) {
    Rec *r = rec_new(g_side, 3);
    ProceduralFoliageSpawner *s = g_sp[g_side];
    r->a[0] = (long long)((const char *)mesh - (const char *)s);
    uint32_t h = 2166136261u;
    for (size_t i = 0; i < 128 && mesh[i]; i++)
        h = (h ^ (unsigned char)mesh[i]) * 16777619u;
    r->a[1] = h;
    for (int i = 0; i < 4; i++) {
        r->a[2 + i] = fkey(pos.e[i]);
        r->a[6 + i] = fkey(scale.e[i]);
    }
    /* rot shares the last slot with scale._w: fold it in. */
    r->a[9] = r->a[9] * 4294967296ll + fkey(rot);

    g_cb_calls++;
    if (g_cb_mode && g_cb_calls == g_cb_trigger) {
        switch (g_cb_mode) {
        case 1: s->width *= 0.5f; break;
        case 2: s->type_count = 0; break;
        case 3: api_add_type(g_side, s, g_cb_extra); break;
        case 4: s->get_height = NULL; break;
        case 5: s->origin.x += 1000.0f; s->length *= 0.25f; break;
        }
    }
}

/* ---- random inputs ---- */
static FoliageType random_type(float area_hint) {
    FoliageType t;
    memset(&t, 0, sizeof(t));
    int n = (int)rnd(12);
    for (int i = 0; i < n; i++)
        t.mesh_path[i] = (char)('a' + rnd(26));
    if (rnd(30) == 0)
        memset(t.mesh_path, 'm', sizeof(t.mesh_path)); /* not NUL-terminated */
    /* Keep area * density in (-1, ~400] so the u32 conversion is defined in
     * C; now and then aim past the 100000 cap. */
    float target = rnd(400) == 0 ? rf(100000.0f, 130000.0f) : rf(-0.9f, 400.0f);
    if (rnd(10) == 0)
        target = 0.0f;
    t.density = area_hint != 0.0f ? target / area_hint : rf(-1.0f, 1.0f);
    t.radius = rf_wild(0.0f, 5.0f);
    t.min_scale = rf_wild(0.1f, 3.0f);
    t.max_scale = rf_wild(0.1f, 3.0f);
    t.lock_scale_xy = rnd(2);
    t.random_pitch_angle = rf_wild(0.0f, 45.0f);
    t.random_yaw = rnd(2);
    t.min_slope = rnd(3) == 0 ? 0.0f : rf_wild(-10.0f, 60.0f);
    t.max_slope = rnd(3) == 0 ? 90.0f : rf_wild(0.0f, 120.0f);
    t.min_height = rnd(3) == 0 ? -1000.0f : rf_wild(-200.0f, 100.0f);
    t.max_height = rnd(3) == 0 ? 1000.0f : rf_wild(-100.0f, 300.0f);
    for (int i = 0; i < (int)rnd(10); i++)
        t.layer_name[i] = (char)('A' + rnd(26));
    return t;
}

static float area_of(const ProceduralFoliageSpawner *s) { return s->width * s->length; }

/* Keeps every type's area * density inside (-1, 130000] for the current
 * area, so a later area change never makes the C conversion undefined. */
static void clamp_densities(void) {
    for (int side = 0; side < 2; side++) {
        ProceduralFoliageSpawner *s = g_sp[side];
        float area = area_of(s);
        for (int i = 0; i < MAX_FOLIAGE_TYPES; i++) {
            float p = area * s->types[i].density;
            if (isnan(p) || p <= -1.0f || p > 130000.0f)
                s->types[i].density = 0.0f;
        }
    }
}

/* ---- spawner comparison ---- */
static void compare_type(const FoliageType *c, const FoliageType *r) {
    check("type.mesh_path", memcmp(c->mesh_path, r->mesh_path, sizeof(c->mesh_path)), 0);
    check("type.density", fkey(c->density), fkey(r->density));
    check("type.radius", fkey(c->radius), fkey(r->radius));
    check("type.min_scale", fkey(c->min_scale), fkey(r->min_scale));
    check("type.max_scale", fkey(c->max_scale), fkey(r->max_scale));
    check("type.lock_scale_xy", c->lock_scale_xy, r->lock_scale_xy);
    check("type.random_pitch_angle", fkey(c->random_pitch_angle), fkey(r->random_pitch_angle));
    check("type.random_yaw", c->random_yaw, r->random_yaw);
    check("type.min_slope", fkey(c->min_slope), fkey(r->min_slope));
    check("type.max_slope", fkey(c->max_slope), fkey(r->max_slope));
    check("type.min_height", fkey(c->min_height), fkey(r->min_height));
    check("type.max_height", fkey(c->max_height), fkey(r->max_height));
    check("type.layer_name", memcmp(c->layer_name, r->layer_name, sizeof(c->layer_name)), 0);
}

static void compare_spawners(void) {
    const ProceduralFoliageSpawner *c = g_sp[SIDE_C], *r = g_sp[SIDE_RS];
    for (int i = 0; i < MAX_FOLIAGE_TYPES; i++)
        compare_type(&c->types[i], &r->types[i]);
    check("type_count", c->type_count, r->type_count);
    for (int i = 0; i < 4; i++)
        check("origin", fkey(c->origin.e[i]), fkey(r->origin.e[i]));
    check("width", fkey(c->width), fkey(r->width));
    check("length", fkey(c->length), fkey(r->length));
    check("random_seed", c->random_seed, r->random_seed);
    check("tile_size", c->tile_size, r->tile_size);
    check("get_height", (long long)(uintptr_t)c->get_height, (long long)(uintptr_t)r->get_height);
    check("get_normal", (long long)(uintptr_t)c->get_normal, (long long)(uintptr_t)r->get_normal);
    check("terrain_user_data", ud_key(SIDE_C, c->terrain_user_data),
          ud_key(SIDE_RS, r->terrain_user_data));
}

static void compare_logs(void) {
    Log *c = &g_log[SIDE_C], *r = &g_log[SIDE_RS];
    check("record count", (long long)c->count, (long long)r->count);
    size_t n = c->count < r->count ? c->count : r->count;
    for (size_t i = 0; i < n; i++) {
        check("record kind", c->recs[i].kind, r->recs[i].kind);
        if (c->recs[i].kind == 3)
            g_spawns++;
        else
            g_terrain_calls++;
        for (int k = 0; k < REC_ARGS; k++) {
            g_checks++;
            if (c->recs[i].a[k] != r->recs[i].a[k]) {
                char what[64];
                snprintf(what, sizeof(what), "record %zu kind %d arg %d", i, c->recs[i].kind, k);
                mismatch(what, c->recs[i].a[k], r->recs[i].a[k]);
            }
        }
    }
    c->count = r->count = 0;
}

/* ---- operations ---- */
static void op_add_type(void) {
    g_op = "add_type";
    FoliageType t = random_type(area_of(g_sp[SIDE_C]));
    int null_spawner = rnd(15) == 0;
    int times = rnd(8) == 0 ? 1 + (int)rnd(40) : 1;
    for (int k = 0; k < times; k++)
        for (int side = 0; side < 2; side++)
            api_add_type(side, null_spawner ? NULL : g_sp[side], t);
    clamp_densities();
}

static void op_set_fields(void) {
    g_op = "set_fields";
    uint32_t which = rnd(7);
    float w = rnd(10) == 0 ? 0.0f : rf(-5.0f, 120.0f);
    float l = rnd(10) == 0 ? 0.0f : rf(-5.0f, 120.0f);
    float ox = rf_wild(-500.0f, 500.0f), oy = rf(-10.0f, 10.0f), oz = rf_wild(-500.0f, 500.0f);
    float ow = rf(-1.0f, 1.0f);
    uint32_t seed = (uint32_t)next_u64();
    uint32_t tc = rnd(MAX_FOLIAGE_TYPES + 1);
    uint32_t terrain = rnd(4);
    int ud_null = rnd(10) == 0;
    Terrain t = {rf(-2.0f, 2.0f), rf(-2.0f, 2.0f), rf(-50.0f, 50.0f), rnd(3) == 0 ? 1 + rnd(7) : 0,
                 rf(-0.3f, 1.0f), rf(0.0f, 0.6f), rf(-1.0f, 1.0f), 0};
    if (rnd(8) == 0)
        t.a = NAN;
    for (int side = 0; side < 2; side++) {
        ProceduralFoliageSpawner *s = g_sp[side];
        switch (which) {
        case 0: s->width = w; s->length = l; break;
        case 1: s->origin.x = ox; s->origin.y = oy; s->origin.z = oz; s->origin._w = ow; break;
        case 2: s->random_seed = seed; break;
        case 3: s->type_count = tc; break;
        case 4: s->tile_size = seed & 255; break;
        default:
            g_terrain[side] = t;
            s->terrain_user_data = ud_null ? NULL : &g_terrain[side];
            s->get_height = terrain == 0 ? NULL : terrain_height;
            s->get_normal = terrain >= 2 ? terrain_normal : NULL;
            break;
        }
    }
    clamp_densities();
}

static void op_simulate(void) {
    g_op = "simulate";
    int null_spawner = rnd(20) == 0;
    int null_cb = rnd(20) == 0;
    u32 steps = (u32)next_u64();
    g_cb_mode = rnd(4) == 0 ? 1 + (int)rnd(5) : 0;
    g_cb_trigger = 1 + rnd(30);
    g_cb_extra = random_type(area_of(g_sp[SIDE_C]));
    /* Modes 1 and 5 only scale the area by a positive factor below 1, so
     * every area * density stays inside (-1, 130000] and the C conversion
     * stays defined. */
    g_simulates++;
    for (int side = 0; side < 2; side++) {
        g_side = side;
        g_cb_calls = 0;
        g_terrain[side].calls = 0;
        api_simulate(side, null_spawner ? NULL : g_sp[side], steps, null_cb ? NULL : spawn_cb);
    }
    clamp_densities();
}

int main(void) {
    for (g_seed = 0; g_seed < SEEDS; g_seed++) {
        g_rng = 0x5EEDull * 1000003ull + (uint64_t)g_seed;
        g_step = -1;
        g_op = "create";
        for (int side = 0; side < 2; side++)
            g_sp[side] = api_create(side);
        if (!g_sp[SIDE_C] || !g_sp[SIDE_RS]) {
            fprintf(stderr, "create returned NULL\n");
            return 2;
        }
        g_checks++;
        if (memcmp(g_sp[SIDE_C], g_sp[SIDE_RS], sizeof(ProceduralFoliageSpawner)) != 0)
            mismatch("create: spawner bytes", 0, 1);
        compare_spawners();

        for (g_step = 0; g_step < OPS; g_step++) {
            uint32_t r = rnd(10);
            if (r < 3)
                op_add_type();
            else if (r < 6)
                op_set_fields();
            else
                op_simulate();
            compare_logs();
            compare_spawners();
        }
        free(g_sp[SIDE_C]);
        free(g_sp[SIDE_RS]);
    }
    printf("procedural_foliage parity: %d seeds x %d ops, %lu simulate calls, %lu spawns, "
           "%lu terrain queries compared, %lu checks, %lu mismatches\n",
           SEEDS, OPS, g_simulates, g_spawns, g_terrain_calls, g_checks, g_mismatches);
    if (g_mismatches && !PARITY_REPORT_ONLY)
        return 1;
    return 0;
}
