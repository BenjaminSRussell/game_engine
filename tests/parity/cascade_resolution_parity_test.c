/*
 * cascade_resolution_parity_test.c
 *
 * Runs the original cascade resolution helpers
 * (src/engine/lighting/cascades/cascade_resolution.c, built with its three
 * exports renamed to c_ref_*) and the Rust port
 * (rust/engine_lighting_cascade_resolution) side by side on the same inputs:
 *   - cascade_calculate_resolution over a grid of edge values (zero, signed
 *     zero, denormals, the 256/8192 limits and their neighbours, 2^31, 2^32,
 *     2^63, huge, infinities, NaN) crossed with itself, then random
 *     realistic sizes and densities, then random bit patterns. The uint32_t
 *     results must be equal.
 *   - cascade_calculate_texel_density over edge and random resolutions
 *     crossed with edge sizes, then random pairs. Results compare by bits
 *     (any NaN equals any NaN).
 *   - cascade_apply_quality_preset for every preset from -2 to 6, INT_MIN,
 *     INT_MAX and random ints, counts 0..40, into a 48-entry buffer seeded
 *     with the same random words on both sides: the whole buffer must match,
 *     so writes past count are caught too. A NULL buffer must not crash.
 * The C reference is built with -ffp-contract=off.
 */

#include "lighting/cascades/cascade_resolution.h"

#include <limits.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

#ifndef PARITY_REPORT_ONLY
#define PARITY_REPORT_ONLY 0
#endif

uint32_t c_ref_cascade_calculate_resolution(float frustum_diagonal_size, float texel_density_target);
float c_ref_cascade_calculate_texel_density(uint32_t resolution, float world_diagonal_size);
void c_ref_cascade_apply_quality_preset(cascade_quality_preset_t preset, uint32_t* out_resolutions,
                                        uint32_t count);

#define RANDOM_PAIRS 2000000
#define BUF 48

static uint64_t g_rng = 0x9E3779B97F4A7C15ull;
static long g_checks;
static long g_mismatches;

static uint32_t next_u32(void) {
    g_rng ^= g_rng << 13;
    g_rng ^= g_rng >> 7;
    g_rng ^= g_rng << 17;
    return (uint32_t)(g_rng >> 32);
}

static float from_bits(uint32_t b) {
    float f;
    memcpy(&f, &b, sizeof f);
    return f;
}

static uint32_t to_bits(float f) {
    uint32_t b;
    memcpy(&b, &f, sizeof b);
    return b;
}

static int is_nan_bits(uint32_t b) { return (b & 0x7F800000u) == 0x7F800000u && (b & 0x007FFFFFu); }

static float rand_unit(void) { return (float)(next_u32() >> 8) / 16777216.0f; }

static void fail(const char* what, uint32_t a, uint32_t b, uint32_t want, uint32_t got) {
    g_mismatches++;
    if (g_mismatches <= 20)
        printf("MISMATCH %s(0x%08x, 0x%08x): C 0x%08x, Rust 0x%08x\n", what, a, b, want, got);
}

static void check_resolution(float size, float density) {
    uint32_t want = c_ref_cascade_calculate_resolution(size, density);
    uint32_t got = cascade_calculate_resolution(size, density);
    g_checks++;
    if (want != got) fail("cascade_calculate_resolution", to_bits(size), to_bits(density), want, got);
}

static void check_density(uint32_t resolution, float size) {
    uint32_t want = to_bits(c_ref_cascade_calculate_texel_density(resolution, size));
    uint32_t got = to_bits(cascade_calculate_texel_density(resolution, size));
    g_checks++;
    if (want != got && !(is_nan_bits(want) && is_nan_bits(got)))
        fail("cascade_calculate_texel_density", resolution, to_bits(size), want, got);
}

static void check_preset(int preset, uint32_t count) {
    uint32_t a[BUF], b[BUF];
    for (int i = 0; i < BUF; i++) a[i] = b[i] = next_u32();
    c_ref_cascade_apply_quality_preset((cascade_quality_preset_t)preset, a, count);
    cascade_apply_quality_preset((cascade_quality_preset_t)preset, b, count);
    g_checks++;
    for (int i = 0; i < BUF; i++) {
        if (a[i] != b[i]) {
            fail("cascade_apply_quality_preset", (uint32_t)preset, count, a[i], b[i]);
            break;
        }
    }
}

static const float k_edges[] = {
    0.0f, -0.0f, 1e-45f, -1e-45f, 1.17549435e-38f, 0.0005f, 0.001f, 0.0010001f, 0.0011f,
    0.25f, 0.5f, 0.999f, 1.0f, 1.0001f, 1.5f, 2.0f, 3.0f, 10.0f, 64.0f, 100.0f, 180.0f,
    255.0f, 255.5f, 256.0f, 256.001f, 257.0f, 300.2f, 511.0f, 1023.9f, 1024.0f, 4095.0f,
    4096.0f, 4097.0f, 8191.0f, 8192.0f, 8193.0f, 16384.0f, 100000.0f, 1048576.0f,
    2147483520.0f, 2147483648.0f, 2147483904.0f, 4294967040.0f, 4294967296.0f,
    4999999488.0f, 5e9f, 1e10f, 1e12f, 9.2233715e18f, 9.223372e18f, 1e19f, 1e30f,
    3.4028235e38f, -0.5f, -0.999f, -1.0f, -1.5f, -5.0f, -256.0f, -3e9f, -5e9f, -1e19f,
    -1e30f, -3.4028235e38f};


int main(void) {
    const int n_edges = (int)(sizeof k_edges / sizeof k_edges[0]);
    float specials[] = {0, 0, 0};
    specials[0] = from_bits(0x7F800000u);  /* +inf */
    specials[1] = from_bits(0xFF800000u);  /* -inf */
    specials[2] = from_bits(0x7FC00000u);  /* NaN */
    float all[128];
    int n_all = 0;
    for (int i = 0; i < n_edges; i++) all[n_all++] = k_edges[i];
    for (int i = 0; i < 3; i++) all[n_all++] = specials[i];
    all[n_all++] = from_bits(0xFFC00001u);  /* negative NaN with payload */

    long start;

    /* calculate_resolution */
    start = g_checks;
    for (int i = 0; i < n_all; i++)
        for (int j = 0; j < n_all; j++) check_resolution(all[i], all[j]);
    for (long i = 0; i < RANDOM_PAIRS; i++)
        check_resolution(rand_unit() * 20000.0f, rand_unit() * 16.0f);
    for (long i = 0; i < RANDOM_PAIRS; i++) check_resolution(from_bits(next_u32()), from_bits(next_u32()));
    printf("cascade_calculate_resolution: %ld checks\n", g_checks - start);

    /* calculate_texel_density */
    start = g_checks;
    {
        uint32_t res[] = {0, 1, 255, 256, 512, 1024, 2048, 4096, 8192, 16777216u, 16777217u,
                          2147483647u, 2147483648u, 4294967295u};
        for (unsigned i = 0; i < sizeof res / sizeof res[0]; i++)
            for (int j = 0; j < n_all; j++) check_density(res[i], all[j]);
        for (long i = 0; i < 2000; i++)
            for (int j = 0; j < n_all; j++) check_density(next_u32(), all[j]);
    }
    for (long i = 0; i < RANDOM_PAIRS; i++) check_density(256u << (next_u32() % 6), rand_unit() * 20000.0f);
    for (long i = 0; i < RANDOM_PAIRS; i++) check_density(next_u32(), from_bits(next_u32()));
    printf("cascade_calculate_texel_density: %ld checks\n", g_checks - start);

    /* apply_quality_preset */
    start = g_checks;
    {
        int presets[16];
        int n_p = 0;
        for (int p = -2; p <= 6; p++) presets[n_p++] = p;
        presets[n_p++] = INT_MIN;
        presets[n_p++] = INT_MAX;
        for (int rep = 0; rep < 200; rep++) {
            for (int k = 0; k < n_p; k++)
                for (uint32_t c = 0; c <= 40; c++) check_preset(presets[k], c);
            for (uint32_t c = 0; c <= 40; c++) check_preset((int)next_u32(), c);
        }
        for (int k = 0; k < n_p; k++) {
            c_ref_cascade_apply_quality_preset((cascade_quality_preset_t)presets[k], NULL, 4);
            cascade_apply_quality_preset((cascade_quality_preset_t)presets[k], NULL, 4);
            g_checks++;
        }
    }
    printf("cascade_apply_quality_preset: %ld checks\n", g_checks - start);

    printf("cascade_resolution parity: %ld checks, %ld mismatches\n", g_checks, g_mismatches);
    if (g_mismatches && !PARITY_REPORT_ONLY) return 1;
    return 0;
}
