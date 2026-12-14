/*
 * svg_particle_system_parity_test.c
 *
 * Runs the original SVG particle system
 * (src/engine/effects/svg_particles/svg_particle_system.c, built with its
 * twelve exports renamed to c_ref_*) and the Rust port
 * (rust/engine_effects_svg_particle_system) side by side. The particle system
 * calls only the C library (malloc, calloc, free, rand), which both sides
 * share. Per seed, each side keeps up to four standalone emitters and two
 * systems and runs random create, destroy, add_emitter, set_position, start,
 * stop, burst, update, get_active_count and get_particles calls, on
 * standalone emitters, on the emitter copies inside a system and with NULL
 * arguments, plus direct writes of random values (NaN, infinities, negative
 * and huge numbers included) to an emitter's config, identical on both sides.
 * Before every operation both sides are reseeded with the same srand value,
 * and afterwards each side's next rand() is compared, so both must draw the
 * same number of random values in the same order. After every operation the
 * driver compares the return value and every field of every live emitter, of
 * its whole particle pool and of every live system and its emitter slots
 * (floats by bits; any NaN matches any NaN: see fkey; pointers by what they
 * point to).
 *
 * Not covered: allocation failure (the code calls the C library malloc and
 * calloc directly, which a driver cannot fail on one side only), and
 * svg_particle_system_destroy on a system that holds emitters, which corrupts
 * the heap in C (see the crate docs). The C side frees such a system by hand
 * (its array and itself); the Rust side calls the port's destroy, which does
 * exactly that. update is only called with a delta_time for which every
 * emitting emitter's accumulator converts to uint32_t without undefined
 * behaviour in C (otherwise 0 is used).
 */

#include "effects/svg_particles/svg_particle_system.h"

#include <math.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifndef PARITY_REPORT_ONLY
#define PARITY_REPORT_ONLY 0
#endif

#define SEEDS 400
#define OPS 300
#define NE 4
#define NS 2

_Static_assert(sizeof(SVGParticleSpawnParams) == 28, "SVGParticleSpawnParams layout");
_Static_assert(sizeof(SVGParticle) == 64, "SVGParticle layout");
_Static_assert(offsetof(SVGParticle, color) == 44, "SVGParticle layout");
_Static_assert(offsetof(SVGParticle, active) == 60, "SVGParticle layout");
_Static_assert(sizeof(SVGParticleEmitterConfig) == 56, "SVGParticleEmitterConfig layout");
_Static_assert(offsetof(SVGParticleEmitterConfig, svg_shape) == 40, "config layout");
_Static_assert(offsetof(SVGParticleEmitterConfig, svg_element_count) == 48, "config layout");
_Static_assert(sizeof(SVGParticleEmitter) == 96, "SVGParticleEmitter layout");
_Static_assert(offsetof(SVGParticleEmitter, particles) == 56, "emitter layout");
_Static_assert(offsetof(SVGParticleEmitter, emission_accumulator) == 72, "emitter layout");
_Static_assert(offsetof(SVGParticleEmitter, is_emitting) == 76, "emitter layout");
_Static_assert(offsetof(SVGParticleEmitter, position) == 80, "emitter layout");
_Static_assert(sizeof(SVGParticleSystem) == 24, "SVGParticleSystem layout");
_Static_assert(offsetof(SVGParticleSystem, delta_time) == 16, "SVGParticleSystem layout");

SVGParticleSystem *c_ref_svg_particle_system_create(uint32_t max_emitters);
void c_ref_svg_particle_system_destroy(SVGParticleSystem *system);
SVGParticleEmitter *c_ref_svg_particle_emitter_create(SVGParticleEmitterConfig config);
void c_ref_svg_particle_emitter_destroy(SVGParticleEmitter *emitter);
bool c_ref_svg_particle_system_add_emitter(SVGParticleSystem *system, SVGParticleEmitter *emitter);
void c_ref_svg_particle_emitter_start(SVGParticleEmitter *emitter);
void c_ref_svg_particle_emitter_stop(SVGParticleEmitter *emitter);
void c_ref_svg_particle_system_update(SVGParticleSystem *system, float delta_time);
void c_ref_svg_particle_emitter_set_position(SVGParticleEmitter *emitter, float x, float y, float z);
void c_ref_svg_particle_emitter_burst(SVGParticleEmitter *emitter, uint32_t count);
uint32_t c_ref_svg_particle_emitter_get_active_count(const SVGParticleEmitter *emitter);
const SVGParticle *c_ref_svg_particle_emitter_get_particles(const SVGParticleEmitter *emitter,
                                                            uint32_t *out_count);

/* Side 0 is the C reference, side 1 the Rust port. */
#define API(side, fn, ...) ((side) == 0 ? c_ref_##fn(__VA_ARGS__) : fn(__VA_ARGS__))

/* ---- driver random numbers (independent of the C library rand) ---- */
static uint64_t g_rng;
static uint32_t rnd(void) {
    g_rng ^= g_rng << 13;
    g_rng ^= g_rng >> 7;
    g_rng ^= g_rng << 17;
    return (uint32_t)(g_rng >> 16);
}
static uint32_t below(uint32_t n) { return n ? rnd() % n : 0; }
static float unit(void) { return (float)(rnd() & 0xffffff) / 16777216.0f; }

static float rnd_float(void) {
    switch (below(16)) {
    case 0: return 0.0f;
    case 1: return -0.0f;
    case 2: return NAN;
    case 3: return INFINITY;
    case 4: return -INFINITY;
    case 5: return 1e30f;
    case 6: return 1e-40f;
    case 7: return (float)below(5);
    default: return unit() * 20.0f - 10.0f;
    }
}

/* ---- comparison ---- */
static unsigned long g_checks, g_mismatches;
static int g_seed, g_step;
static const char *g_op = "";

static uint32_t fbits(float f) {
    uint32_t u;
    memcpy(&u, &f, 4);
    return u;
}
static uint32_t fkey(float f) { return isnan(f) ? 0x7fc00000u : fbits(f); }
static unsigned bbyte(const bool *b) {
    unsigned char c;
    memcpy(&c, b, 1);
    return c;
}

static void same_i(long long c, long long r, const char *what) {
    g_checks++;
    if (c != r) {
        g_mismatches++;
        if (g_mismatches <= 20)
            printf("MISMATCH seed %d step %d op %s: %s: C %lld, Rust %lld\n", g_seed, g_step, g_op,
                   what, c, r);
    }
}
static void same_f(float c, float r, const char *what) {
    g_checks++;
    if (fkey(c) != fkey(r)) {
        g_mismatches++;
        if (g_mismatches <= 20)
            printf("MISMATCH seed %d step %d op %s: %s: C %a (0x%08x), Rust %a (0x%08x)\n", g_seed,
                   g_step, g_op, what, (double)c, fbits(c), (double)r, fbits(r));
    }
}

/* ---- per-side state ---- */
typedef struct {
    SVGParticleEmitter *e[NE];
    SVGParticleSystem *s[NS];
} Side;
static Side g_side[2];
/* Shared bookkeeping (identical on both sides when they agree). */
static int g_held[NE];          /* copies of emitter e inside live systems */
static int g_src[NS][8];        /* emitter index each system slot was copied from */

static void cmp_particle(const SVGParticle *c, const SVGParticle *r) {
    same_f(c->x, r->x, "particle x");
    same_f(c->y, r->y, "particle y");
    same_f(c->z, r->z, "particle z");
    same_f(c->vx, r->vx, "particle vx");
    same_f(c->vy, r->vy, "particle vy");
    same_f(c->vz, r->vz, "particle vz");
    same_f(c->scale, r->scale, "particle scale");
    same_f(c->rotation, r->rotation, "particle rotation");
    same_f(c->lifetime, r->lifetime, "particle lifetime");
    same_f(c->max_lifetime, r->max_lifetime, "particle max_lifetime");
    same_f(c->opacity, r->opacity, "particle opacity");
    for (int k = 0; k < 4; k++) same_f(c->color[k], r->color[k], "particle color");
    same_i(bbyte(&c->active), bbyte(&r->active), "particle active");
}

/* Compares two emitters (standalone or slots), pools included. */
static void cmp_emitter(const SVGParticleEmitter *c, const SVGParticleEmitter *r, int pool) {
    const SVGParticleEmitterConfig *cc = &c->config, *rc = &r->config;
    same_i(cc->max_particles, rc->max_particles, "config max_particles");
    same_i(cc->spawn_rate, rc->spawn_rate, "config spawn_rate");
    same_f(cc->lifetime_min, rc->lifetime_min, "config lifetime_min");
    same_f(cc->lifetime_max, rc->lifetime_max, "config lifetime_max");
    same_f(cc->scale_min, rc->scale_min, "config scale_min");
    same_f(cc->scale_max, rc->scale_max, "config scale_max");
    same_f(cc->opacity, rc->opacity, "config opacity");
    same_f(cc->gravity, rc->gravity, "config gravity");
    same_f(cc->drag, rc->drag, "config drag");
    same_i((long long)(uintptr_t)cc->svg_shape, (long long)(uintptr_t)rc->svg_shape, "config svg_shape");
    same_i(cc->svg_element_count, rc->svg_element_count, "config svg_element_count");
    same_i(c->particles != NULL, r->particles != NULL, "emitter particles");
    same_i(c->particle_count, r->particle_count, "emitter particle_count");
    same_i(c->active_count, r->active_count, "emitter active_count");
    same_f(c->emission_accumulator, r->emission_accumulator, "emitter emission_accumulator");
    same_i(bbyte(&c->is_emitting), bbyte(&r->is_emitting), "emitter is_emitting");
    for (int k = 0; k < 3; k++) same_f(c->position[k], r->position[k], "emitter position");
    if (pool && c->particles && r->particles && cc->max_particles == rc->max_particles)
        for (uint32_t i = 0; i < cc->max_particles; i++) cmp_particle(&c->particles[i], &r->particles[i]);
}

static void compare_all(void) {
    for (int i = 0; i < NE; i++) {
        SVGParticleEmitter *c = g_side[0].e[i], *r = g_side[1].e[i];
        same_i(c != NULL, r != NULL, "emitter live");
        if (c && r) cmp_emitter(c, r, 1);
    }
    for (int i = 0; i < NS; i++) {
        SVGParticleSystem *c = g_side[0].s[i], *r = g_side[1].s[i];
        same_i(c != NULL, r != NULL, "system live");
        if (!c || !r) continue;
        same_i(c->emitter_count, r->emitter_count, "system emitter_count");
        same_i(c->max_emitters, r->max_emitters, "system max_emitters");
        same_f(c->delta_time, r->delta_time, "system delta_time");
        same_i(c->emitters != NULL, r->emitters != NULL, "system emitters");
        if (c->emitter_count != r->emitter_count) continue;
        for (uint32_t k = 0; k < c->emitter_count; k++) {
            int src = g_src[i][k];
            /* The slot shares the pool of the emitter it was copied from. */
            same_i(c->emitters[k].particles == g_side[0].e[src]->particles,
                   r->emitters[k].particles == g_side[1].e[src]->particles, "slot shares pool");
            cmp_emitter(&c->emitters[k], &r->emitters[k], 0);
        }
    }
}

/* ---- targets: NULL, a standalone emitter, or a slot inside a system ---- */
typedef struct {
    int kind; /* 0 NULL, 1 emitter, 2 slot */
    int a, b;
} Target;

static Target pick_target(void) {
    Target t = {0, 0, 0};
    uint32_t roll = below(20);
    if (roll == 0) return t;
    if (roll < 8) {
        for (int n = 0; n < NE; n++) {
            int i = (int)below(NE);
            if (g_side[0].e[i]) { t.kind = 1; t.a = i; return t; }
        }
    }
    for (int n = 0; n < NS; n++) {
        int i = (int)below(NS);
        SVGParticleSystem *s = g_side[0].s[i];
        if (s && s->emitter_count && g_side[1].s[i] && g_side[1].s[i]->emitter_count == s->emitter_count) {
            t.kind = 2; t.a = i; t.b = (int)below(s->emitter_count);
            return t;
        }
    }
    for (int i = 0; i < NE; i++)
        if (g_side[0].e[i] && g_side[1].e[i]) { t.kind = 1; t.a = i; return t; }
    return t;
}
static SVGParticleEmitter *resolve(int side, Target t) {
    if (t.kind == 1) return g_side[side].e[t.a];
    if (t.kind == 2) return &g_side[side].s[t.a]->emitters[t.b];
    return NULL;
}

/* ---- operations ---- */
static SVGParticleEmitterConfig rnd_config(void) {
    SVGParticleEmitterConfig c;
    memset(&c, 0, sizeof c);
    c.max_particles = below(8) == 0 ? 0 : below(40) + 1;
    c.spawn_rate = below(8) == 0 ? 0 : (below(10) == 0 ? 4000000000u : below(300));
    c.lifetime_min = below(4) ? unit() * 2.0f : rnd_float();
    c.lifetime_max = below(4) ? c.lifetime_min + unit() * 3.0f : rnd_float();
    c.scale_min = below(4) ? unit() : rnd_float();
    c.scale_max = below(4) ? c.scale_min + unit() : rnd_float();
    c.opacity = below(4) ? unit() : rnd_float();
    c.gravity = below(4) ? 9.81f : rnd_float();
    c.drag = below(4) ? unit() : rnd_float();
    c.svg_shape = below(2) ? NULL : (SVGElement *)(uintptr_t)(0x1000u + 16u * below(64));
    c.svg_element_count = below(5);
    return c;
}

/* True when C's `(uint32_t)(acc + rate * dt)` is defined for every emitting
 * slot of system i. */
static int dt_is_safe(int i, float dt) {
    SVGParticleSystem *s = g_side[0].s[i];
    if (!s) return 1;
    for (uint32_t k = 0; k < s->emitter_count; k++) {
        SVGParticleEmitter *e = &s->emitters[k];
        if (!e->is_emitting) continue;
        /* volatile: no fused multiply-add here, whatever the driver's flags. */
        volatile float add = (float)e->config.spawn_rate * dt;
        float acc = e->emission_accumulator + add;
        if (!(acc > -1.0f && acc < 4294967296.0f)) return 0;
    }
    return 1;
}

static float rnd_dt(void) {
    switch (below(12)) {
    case 0: return 0.0f;
    case 1: return 1.0f / 60.0f;
    case 2: return 0.1f;
    case 3: return 0.5f;
    case 4: return 2.0f;
    case 5: return -0.01f;
    case 6: return -0.5f;
    case 7: return NAN;
    case 8: return INFINITY;
    default: return unit() * 0.3f;
    }
}

static void free_system_by_hand(SVGParticleSystem *s) {
    free(s->emitters);
    free(s);
}

static void step(void) {
    unsigned seed = rnd();
    long long ret[2] = {0, 0};
    uint32_t op = below(13);
    switch (op) {
    case 0: { /* emitter_create */
        g_op = "emitter_create";
        int i = (int)below(NE);
        if (g_side[0].e[i] || g_side[1].e[i]) return;
        SVGParticleEmitterConfig cfg = rnd_config();
        for (int s = 0; s < 2; s++) {
            srand(seed);
            g_side[s].e[i] = API(s, svg_particle_emitter_create, cfg);
            ret[s] = g_side[s].e[i] != NULL;
            ret[s] = ret[s] * 1000003 + rand();
        }
        break;
    }
    case 1: { /* emitter_destroy (only when no system holds a copy) */
        g_op = "emitter_destroy";
        int i = (int)below(NE + 1);
        if (i < NE && g_held[i]) return;
        for (int s = 0; s < 2; s++) {
            srand(seed);
            if (i < NE) {
                API(s, svg_particle_emitter_destroy, g_side[s].e[i]);
                g_side[s].e[i] = NULL;
            } else {
                API(s, svg_particle_emitter_destroy, NULL);
            }
            ret[s] = rand();
        }
        break;
    }
    case 2: { /* system_create */
        g_op = "system_create";
        int i = (int)below(NS);
        if (g_side[0].s[i] || g_side[1].s[i]) return;
        uint32_t max = below(5);
        for (int s = 0; s < 2; s++) {
            srand(seed);
            g_side[s].s[i] = API(s, svg_particle_system_create, max);
            ret[s] = (long long)(g_side[s].s[i] != NULL) * 1000003 + rand();
        }
        break;
    }
    case 3: { /* system_destroy */
        g_op = "system_destroy";
        int i = (int)below(NS + 1);
        if (i < NS && g_side[0].s[i]) {
            for (uint32_t k = 0; k < g_side[0].s[i]->emitter_count && k < 8; k++) g_held[g_src[i][k]]--;
        }
        for (int s = 0; s < 2; s++) {
            srand(seed);
            if (i == NS) {
                API(s, svg_particle_system_destroy, NULL);
            } else if (g_side[s].s[i]) {
                if (s == 0 && g_side[0].s[i]->emitter_count)
                    free_system_by_hand(g_side[0].s[i]); /* C's destroy corrupts the heap */
                else
                    API(s, svg_particle_system_destroy, g_side[s].s[i]);
            }
            ret[s] = rand();
        }
        if (i < NS) g_side[0].s[i] = g_side[1].s[i] = NULL;
        break;
    }
    case 4: { /* add_emitter */
        g_op = "add_emitter";
        int si = (int)below(NS + 1), ei = (int)below(NE + 1);
        uint32_t before = si < NS && g_side[0].s[si] ? g_side[0].s[si]->emitter_count : 0;
        for (int s = 0; s < 2; s++) {
            srand(seed);
            SVGParticleSystem *sys = si < NS ? g_side[s].s[si] : NULL;
            SVGParticleEmitter *em = ei < NE ? g_side[s].e[ei] : NULL;
            ret[s] = API(s, svg_particle_system_add_emitter, sys, em);
            ret[s] = ret[s] * 1000003 + rand();
        }
        if (si < NS && g_side[0].s[si] && g_side[0].s[si]->emitter_count == before + 1 && ei < NE) {
            g_src[si][before] = ei;
            g_held[ei]++;
        }
        break;
    }
    case 5: { /* set_position */
        g_op = "set_position";
        Target t = pick_target();
        float x = rnd_float(), y = rnd_float(), z = rnd_float();
        for (int s = 0; s < 2; s++) {
            srand(seed);
            API(s, svg_particle_emitter_set_position, resolve(s, t), x, y, z);
            ret[s] = rand();
        }
        break;
    }
    case 6: { /* start / stop */
        Target t = pick_target();
        int start = (int)below(2);
        g_op = start ? "start" : "stop";
        for (int s = 0; s < 2; s++) {
            srand(seed);
            if (start) API(s, svg_particle_emitter_start, resolve(s, t));
            else API(s, svg_particle_emitter_stop, resolve(s, t));
            ret[s] = rand();
        }
        break;
    }
    case 7: { /* burst */
        g_op = "burst";
        Target t = pick_target();
        uint32_t count = below(10) == 0 ? 0xffffffffu : below(50);
        for (int s = 0; s < 2; s++) {
            srand(seed);
            API(s, svg_particle_emitter_burst, resolve(s, t), count);
            ret[s] = rand();
        }
        break;
    }
    case 8:
    case 9: { /* update */
        g_op = "update";
        int i = (int)below(NS + 1);
        float dt = rnd_dt();
        if (i < NS && !dt_is_safe(i, dt)) dt = 0.0f;
        for (int s = 0; s < 2; s++) {
            srand(seed);
            API(s, svg_particle_system_update, i < NS ? g_side[s].s[i] : NULL, dt);
            ret[s] = rand();
        }
        break;
    }
    case 10: { /* get_active_count */
        g_op = "get_active_count";
        Target t = pick_target();
        for (int s = 0; s < 2; s++) {
            srand(seed);
            ret[s] = API(s, svg_particle_emitter_get_active_count, resolve(s, t));
            ret[s] = ret[s] * 1000003 + rand();
        }
        break;
    }
    case 11: { /* get_particles */
        g_op = "get_particles";
        Target t = pick_target();
        int with_out = below(5) != 0;
        for (int s = 0; s < 2; s++) {
            srand(seed);
            uint32_t out = 0xdeadbeefu;
            SVGParticleEmitter *e = resolve(s, t);
            const SVGParticle *p =
                API(s, svg_particle_emitter_get_particles, e, with_out ? &out : NULL);
            long long tag = p == NULL ? 0 : (e && p == e->particles ? 1 : 2);
            ret[s] = (tag * 4294967296LL + out) * 7 + (rand() & 3);
        }
        break;
    }
    default: { /* write a random value straight into a config field */
        g_op = "poke_config";
        Target t = pick_target();
        if (t.kind == 0) return;
        uint32_t field = below(8);
        float v = rnd_float();
        uint32_t rate = below(3) == 0 ? 4000000000u : below(500);
        for (int s = 0; s < 2; s++) {
            SVGParticleEmitterConfig *c = &resolve(s, t)->config;
            switch (field) {
            case 0: c->spawn_rate = rate; break;
            case 1: c->lifetime_min = v; break;
            case 2: c->lifetime_max = v; break;
            case 3: c->scale_min = v; break;
            case 4: c->scale_max = v; break;
            case 5: c->opacity = v; break;
            case 6: c->gravity = v; break;
            default: c->drag = v; break;
            }
        }
        break;
    }
    }
    same_i(ret[0], ret[1], "return value and next rand()");
    compare_all();
}

static void teardown(void) {
    for (int i = 0; i < NS; i++) {
        if (g_side[0].s[i]) free_system_by_hand(g_side[0].s[i]);
        if (g_side[1].s[i]) svg_particle_system_destroy(g_side[1].s[i]);
        g_side[0].s[i] = g_side[1].s[i] = NULL;
    }
    for (int i = 0; i < NE; i++) {
        c_ref_svg_particle_emitter_destroy(g_side[0].e[i]);
        svg_particle_emitter_destroy(g_side[1].e[i]);
        g_side[0].e[i] = g_side[1].e[i] = NULL;
        g_held[i] = 0;
    }
}

static void run_seed(int seed) {
    g_seed = seed;
    g_rng = 0x9e3779b97f4a7c15ull ^ (uint64_t)seed * 0x100000001b3ull;
    for (g_step = 0; g_step < OPS; g_step++) step();
    teardown();
}

/* NULL arguments, once. */
static void null_args(void) {
    g_seed = -1;
    g_op = "null args";
    long long r[2][3];
    for (int s = 0; s < 2; s++) {
        uint32_t out = 5;
        API(s, svg_particle_system_destroy, NULL);
        API(s, svg_particle_emitter_destroy, NULL);
        API(s, svg_particle_emitter_start, NULL);
        API(s, svg_particle_emitter_stop, NULL);
        API(s, svg_particle_emitter_burst, NULL, 3);
        API(s, svg_particle_emitter_set_position, NULL, 1.0f, 2.0f, 3.0f);
        API(s, svg_particle_system_update, NULL, 0.5f);
        r[s][0] = API(s, svg_particle_emitter_get_active_count, NULL);
        r[s][1] = API(s, svg_particle_emitter_get_particles, NULL, &out) != NULL;
        r[s][2] = out * 2 + API(s, svg_particle_system_add_emitter, NULL, NULL);
    }
    for (int k = 0; k < 3; k++) same_i(r[0][k], r[1][k], "null result");
}

int main(void) {
    null_args();
    for (int seed = 1; seed <= SEEDS; seed++) run_seed(seed);
    printf("svg_particle_system parity: %d seeds x %d ops, %lu checks, %lu mismatches\n", SEEDS, OPS,
           g_checks, g_mismatches);
    if (g_mismatches && !PARITY_REPORT_ONLY) return 1;
    return 0;
}
