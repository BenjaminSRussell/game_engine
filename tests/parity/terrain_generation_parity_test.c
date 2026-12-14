/*
 * terrain_generation_parity_test.c
 *
 * Runs the original heightmap generator
 * (src/engine/environment/landscape/terrain/landscape/procedural/terrain_generation.c,
 * built with its two exports renamed to c_ref_*) and the Rust port
 * (rust/engine_env_terrain_generation) side by side. The C code calls only
 * sqrt (on constants), so there is nothing to stub.
 *
 * First both sides generate with the built-in defaults (seed 12345, scale
 * 0.01) before any terrain_set_params call. Then, per case, both sides get the
 * same terrain_set_params(seed, scale) and terrain_generate_heightmap(buf, w,
 * h, ox, oy), and the driver compares every float of the output buffer by
 * bits (any NaN matches any NaN: see fkey), including guard floats before and
 * after the w * h region, so writes outside it are caught too. Cases cover:
 * random seeds below 2147483584, random and special scales (0, -0, negative,
 * tiny, large, NaN, +-inf), random offsets (large, fractional, negative,
 * NaN, +-inf), sizes 0..17 and negative sizes, and a NULL buffer.
 *
 * Not covered on purpose (C is undefined there, see the crate docs): seeds of
 * 2147483584 and above, whose float value overflows C's (int) cast, and
 * finite noise coordinates of 2^31 or more.
 */

#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifndef PARITY_REPORT_ONLY
#define PARITY_REPORT_ONLY 0
#endif

#define CASES 3000
#define MAXW 17
#define GUARD 4

void c_ref_terrain_set_params(uint32_t seed, float scale);
void c_ref_terrain_generate_heightmap(float *out_heights, int width, int height, float ox,
                                      float oy);
void terrain_set_params(uint32_t seed, float scale);
void terrain_generate_heightmap(float *out_heights, int width, int height, float ox, float oy);

static uint32_t fbits(float f) {
    uint32_t u;
    memcpy(&u, &f, sizeof u);
    return u;
}
static uint32_t fkey(float f) { return isnan(f) ? 0x7fc00000u : fbits(f); }

static unsigned long g_checks, g_mismatches;
static int g_case;

static uint64_t g_rng = 0x9E3779B97F4A7C15ull;
static uint32_t rnd(void) {
    g_rng ^= g_rng << 13;
    g_rng ^= g_rng >> 7;
    g_rng ^= g_rng << 17;
    return (uint32_t)(g_rng >> 16);
}
static float frand(float lo, float hi) { return lo + (hi - lo) * (float)(rnd() % 1000001u) / 1e6f; }

static float g_buf[2][GUARD + MAXW * MAXW + GUARD];

static void run_case(uint32_t seed, float scale, int set, int w, int h, float ox, float oy) {
    for (int s = 0; s < 2; s++)
        for (size_t k = 0; k < sizeof g_buf[s] / sizeof(float); k++)
            g_buf[s][k] = (float)k * -0.25f - 3.0f;
    if (set) {
        c_ref_terrain_set_params(seed, scale);
        terrain_set_params(seed, scale);
    }
    c_ref_terrain_generate_heightmap(g_buf[0] + GUARD, w, h, ox, oy);
    terrain_generate_heightmap(g_buf[1] + GUARD, w, h, ox, oy);
    for (size_t k = 0; k < sizeof g_buf[0] / sizeof(float); k++) {
        g_checks++;
        if (fkey(g_buf[0][k]) != fkey(g_buf[1][k])) {
            g_mismatches++;
            if (g_mismatches <= 40)
                fprintf(stderr,
                        "MISMATCH case %d seed %u scale %a w %d h %d ox %a oy %a slot %zu: "
                        "C %a (%08x), Rust %a (%08x)\n",
                        g_case, seed, scale, w, h, ox, oy, k, g_buf[0][k], fbits(g_buf[0][k]),
                        g_buf[1][k], fbits(g_buf[1][k]));
        }
    }
}

static float pick_scale(void) {
    static const float special[] = {0.0f, -0.0f, 0.01f, 1.0f, -0.37f, 1e-7f, 3.5f, 100.0f};
    switch (rnd() % 10) {
    case 0: return special[rnd() % 8];
    case 1: {
        uint32_t r = rnd() % 3;
        return r == 0 ? NAN : r == 1 ? INFINITY : -INFINITY;
    }
    case 2: return frand(-2.0f, 2.0f);
    default: return frand(-0.2f, 0.2f);
    }
}

static float pick_offset(void) {
    switch (rnd() % 12) {
    case 0: return 0.0f;
    case 1: {
        uint32_t r = rnd() % 3;
        return r == 0 ? NAN : r == 1 ? INFINITY : -INFINITY;
    }
    case 2: return (float)((int)(rnd() % 20001u) - 10000);
    default: return frand(-5000.0f, 5000.0f);
    }
}

static uint32_t pick_seed(void) {
    switch (rnd() % 6) {
    case 0: return rnd() % 300u;
    case 1: return 2147483583u - rnd() % 1000u; /* last seeds below the C UB */
    default: return rnd() % 2147483584u;
    }
}

int main(void) {
    /* Defaults, before any terrain_set_params. */
    g_case = -1;
    run_case(0, 0, 0, MAXW, MAXW, 0.0f, 0.0f);
    run_case(0, 0, 0, 9, 5, -123.5f, 4567.25f);

    /* NULL buffer: both return without writing. */
    c_ref_terrain_generate_heightmap(NULL, 3, 3, 0.0f, 0.0f);
    terrain_generate_heightmap(NULL, 3, 3, 0.0f, 0.0f);

    for (g_case = 0; g_case < CASES; g_case++) {
        uint32_t seed = pick_seed();
        float scale = pick_scale();
        int w = (int)(rnd() % (MAXW + 1));
        int h = (int)(rnd() % (MAXW + 1));
        if (rnd() % 25 == 0) w = -w - 1;
        if (rnd() % 25 == 0) h = -h - 1;
        float ox = pick_offset(), oy = pick_offset();
        /* Keep finite noise coordinates far below 2^31 (C UB above). */
        if (isfinite(scale) && isfinite(ox) && isfinite(oy) &&
            (fabsf(scale) * (fabsf(ox) + fabsf(oy) + 2.0f * MAXW) * 128.0f > 1e9f))
            scale = 0.01f;
        run_case(seed, scale, 1, w, h, ox, oy);
    }

    printf("terrain_generation parity: %d cases, %lu checks, %lu mismatches\n", CASES + 2,
           g_checks, g_mismatches);
    if (g_mismatches && !PARITY_REPORT_ONLY) return 1;
    return 0;
}
