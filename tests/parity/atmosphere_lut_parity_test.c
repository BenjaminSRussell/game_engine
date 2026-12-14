/*
 * atmosphere_lut_parity_test.c
 *
 * Runs the original CPU atmosphere lookup tables
 * (src/engine/environment/atmosphere/sky/atmosphere_lut.c, built with its
 * twelve exports renamed to c_ref_*) and the Rust port
 * (rust/engine_env_atmosphere_lut) side by side. Both sides call the same,
 * real C scattering and parameterization code (atmosphere_scattering.c and
 * atmosphere_lut_parameterization.c, linked once, not renamed), so any
 * difference in the arguments the port passes shows up in the results.
 *
 * Checks, floats by bits (any NaN matches any NaN: see fkey):
 *  - the state before init: version, memory size, NULL tables, samples that
 *    clear to zero, NULL output pointers, the size getters with NULL
 *    arguments, and generate calls that must do nothing;
 *  - init (twice) and its version, memory size and zeroed tables;
 *  - every texel of the generated transmittance table;
 *  - every texel of the sky-view table for several sun positions (above and
 *    below the horizon, and NaN / infinite angles);
 *  - random single samples of both tables, with u and v inside and outside
 *    [0, 1] and NaN / infinite inputs;
 *  - the version after each step, shutdown (twice), and init again.
 * The driver also counts how many transmittance texels hit each branch
 * (ground, already outside, integrated) on the C side, to show they are all
 * reached.
 */

#include "environment/atmosphere/sky/atmosphere_lut.h"

#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifndef PARITY_REPORT_ONLY
#define PARITY_REPORT_ONLY 0
#endif

#define T_W 256
#define T_H 64
#define S_W 192
#define S_H 108
#define T_FLOATS (T_W * T_H * 4)
#define S_FLOATS (S_W * S_H * 4)

void c_ref_atmosphere_lut_init(void);
void c_ref_atmosphere_lut_shutdown(void);
void c_ref_atmosphere_lut_generate_transmittance(void);
void c_ref_atmosphere_lut_generate_sky_view(float sun_phi, float sun_theta);
uint32_t c_ref_atmosphere_lut_version(void);
size_t c_ref_atmosphere_lut_memory_bytes(void);
void c_ref_atmosphere_lut_transmittance_size(int *out_width, int *out_height);
void c_ref_atmosphere_lut_sky_view_size(int *out_width, int *out_height);
const float *c_ref_atmosphere_lut_transmittance_data(void);
const float *c_ref_atmosphere_lut_sky_view_data(void);
void c_ref_atmosphere_lut_sample_transmittance(float u, float v,
                                               float out_rgba[4]);
void c_ref_atmosphere_lut_sample_sky_view(float u, float v, float sun_phi,
                                          float sun_theta, float out_rgba[4]);

/* ---- comparison ---- */
static unsigned long g_checks, g_mismatches;
static const char *g_op = "";

static uint32_t fbits(float f) {
  uint32_t b;
  memcpy(&b, &f, sizeof b);
  return b;
}
static uint32_t fkey(float f) { return isnan(f) ? 0x7fc00000u : fbits(f); }

static void cmp_ll(const char *what, long long c, long long r) {
  g_checks++;
  if (c != r) {
    g_mismatches++;
    if (g_mismatches <= 40)
      fprintf(stderr, "MISMATCH op %s: %s: C %lld, Rust %lld\n", g_op, what, c,
              r);
  }
}

static void cmp_f(const char *what, long idx, float c, float r) {
  g_checks++;
  if (fkey(c) != fkey(r)) {
    g_mismatches++;
    if (g_mismatches <= 40)
      fprintf(stderr,
              "MISMATCH op %s: %s[%ld]: C %.9g (0x%08x), Rust %.9g (0x%08x)\n",
              g_op, what, idx, c, fbits(c), r, fbits(r));
  }
}

static void cmp_rgba(const char *what, long idx, const float *c,
                     const float *r) {
  for (int i = 0; i < 4; i++)
    cmp_f(what, idx * 4 + i, c[i], r[i]);
}

static void cmp_state(void) {
  cmp_ll("version", c_ref_atmosphere_lut_version(), atmosphere_lut_version());
  cmp_ll("memory_bytes", (long long)c_ref_atmosphere_lut_memory_bytes(),
         (long long)atmosphere_lut_memory_bytes());
  cmp_ll("transmittance_data NULL",
         c_ref_atmosphere_lut_transmittance_data() == NULL,
         atmosphere_lut_transmittance_data() == NULL);
  cmp_ll("sky_view_data NULL", c_ref_atmosphere_lut_sky_view_data() == NULL,
         atmosphere_lut_sky_view_data() == NULL);
}

static void cmp_tables(void) {
  const float *ct = c_ref_atmosphere_lut_transmittance_data();
  const float *rt = atmosphere_lut_transmittance_data();
  const float *cs = c_ref_atmosphere_lut_sky_view_data();
  const float *rs = atmosphere_lut_sky_view_data();
  if (ct && rt)
    for (long i = 0; i < T_FLOATS; i++)
      cmp_f("transmittance", i, ct[i], rt[i]);
  if (cs && rs)
    for (long i = 0; i < S_FLOATS; i++)
      cmp_f("sky_view", i, cs[i], rs[i]);
}

/* ---- inputs ---- */
static uint64_t g_rng = 0x243f6a8885a308d3ull;
static uint32_t rnd(void) {
  g_rng ^= g_rng << 13;
  g_rng ^= g_rng >> 7;
  g_rng ^= g_rng << 17;
  return (uint32_t)(g_rng >> 16);
}
static float unit(void) { return (float)(rnd() & 0xffffff) / 16777215.0f; }

/* Mostly [0, 1], sometimes just outside, sometimes special. */
static float coord(void) {
  uint32_t k = rnd() % 100;
  if (k < 70)
    return unit();
  if (k < 80)
    return unit() * 4.0f - 2.0f;
  if (k < 85)
    return (rnd() & 1) ? 0.0f : 1.0f;
  if (k < 88)
    return NAN;
  if (k < 91)
    return (rnd() & 1) ? INFINITY : -INFINITY;
  if (k < 95)
    return -0.0f;
  {
    /* Any bit pattern. */
    uint32_t b = rnd() ^ (rnd() << 16);
    float f;
    memcpy(&f, &b, sizeof f);
    return f;
  }
}

static float angle(void) {
  uint32_t k = rnd() % 100;
  if (k < 85)
    return unit() * 8.0f - 4.0f;
  if (k < 90)
    return NAN;
  if (k < 93)
    return (rnd() & 1) ? INFINITY : -INFINITY;
  return unit() * 2000.0f - 1000.0f;
}

int main(void) {
  float c[4], r[4];
  int cw, ch, rw, rh;

  /* ---- before init ---- */
  g_op = "pre-init";
  c_ref_atmosphere_lut_shutdown();
  atmosphere_lut_shutdown();
  cmp_state();
  for (int i = 0; i < 4; i++)
    c[i] = r[i] = 7.0f;
  c_ref_atmosphere_lut_sample_transmittance(0.5f, 0.5f, c);
  atmosphere_lut_sample_transmittance(0.5f, 0.5f, r);
  cmp_rgba("pre-init transmittance", 0, c, r);
  for (int i = 0; i < 4; i++)
    c[i] = r[i] = 7.0f;
  c_ref_atmosphere_lut_sample_sky_view(0.5f, 0.5f, 0.1f, 0.2f, c);
  atmosphere_lut_sample_sky_view(0.5f, 0.5f, 0.1f, 0.2f, r);
  cmp_rgba("pre-init sky_view", 0, c, r);
  c_ref_atmosphere_lut_sample_transmittance(0.5f, 0.5f, NULL);
  atmosphere_lut_sample_transmittance(0.5f, 0.5f, NULL);
  c_ref_atmosphere_lut_sample_sky_view(0.5f, 0.5f, 0.1f, 0.2f, NULL);
  atmosphere_lut_sample_sky_view(0.5f, 0.5f, 0.1f, 0.2f, NULL);
  c_ref_atmosphere_lut_generate_transmittance();
  atmosphere_lut_generate_transmittance();
  c_ref_atmosphere_lut_generate_sky_view(0.1f, 0.2f);
  atmosphere_lut_generate_sky_view(0.1f, 0.2f);
  cmp_state();

  g_op = "sizes";
  cw = ch = rw = rh = -1;
  c_ref_atmosphere_lut_transmittance_size(&cw, &ch);
  atmosphere_lut_transmittance_size(&rw, &rh);
  cmp_ll("transmittance w", cw, rw);
  cmp_ll("transmittance h", ch, rh);
  cw = ch = rw = rh = -1;
  c_ref_atmosphere_lut_sky_view_size(&cw, &ch);
  atmosphere_lut_sky_view_size(&rw, &rh);
  cmp_ll("sky_view w", cw, rw);
  cmp_ll("sky_view h", ch, rh);
  cw = ch = rw = rh = -1;
  c_ref_atmosphere_lut_transmittance_size(NULL, &ch);
  atmosphere_lut_transmittance_size(NULL, &rh);
  c_ref_atmosphere_lut_sky_view_size(&cw, NULL);
  atmosphere_lut_sky_view_size(&rw, NULL);
  cmp_ll("null-w h", ch, rh);
  cmp_ll("null-h w", cw, rw);
  c_ref_atmosphere_lut_transmittance_size(NULL, NULL);
  atmosphere_lut_transmittance_size(NULL, NULL);
  c_ref_atmosphere_lut_sky_view_size(NULL, NULL);
  atmosphere_lut_sky_view_size(NULL, NULL);

  /* ---- init ---- */
  g_op = "init";
  c_ref_atmosphere_lut_init();
  atmosphere_lut_init();
  cmp_state();
  cmp_tables();
  c_ref_atmosphere_lut_init();
  atmosphere_lut_init();
  cmp_state();
  cmp_tables();

  /* ---- full transmittance table ---- */
  g_op = "generate_transmittance";
  c_ref_atmosphere_lut_generate_transmittance();
  atmosphere_lut_generate_transmittance();
  cmp_state();
  cmp_tables();
  {
    const float *t = c_ref_atmosphere_lut_transmittance_data();
    long ground = 0, outside = 0, integrated = 0;
    for (long i = 0; i < T_W * T_H; i++) {
      const float *p = t + i * 4;
      if (p[0] == 0.0f && p[1] == 0.0f && p[2] == 0.0f)
        ground++;
      else if (p[0] == 1.0f && p[1] == 1.0f && p[2] == 1.0f)
        outside++;
      else
        integrated++;
    }
    printf("transmittance texels (C): ground %ld, outside %ld, integrated "
           "%ld\n",
           ground, outside, integrated);
  }

  /* ---- full sky-view tables ---- */
  {
    static const float suns[][2] = {
        {0.0f, 0.0f},         /* sun at zenith */
        {0.3f, 0.8f},         /* morning */
        {2.1f, 1.45f},        /* near the horizon */
        {-1.2f, 1.62f},       /* just below the horizon */
        {3.0f, 2.8f},         /* night */
        {NAN, 0.5f},          /* NaN azimuth */
        {0.5f, INFINITY},     /* infinite zenith angle */
    };
    for (size_t k = 0; k < sizeof suns / sizeof suns[0]; k++) {
      g_op = "generate_sky_view";
      c_ref_atmosphere_lut_generate_sky_view(suns[k][0], suns[k][1]);
      atmosphere_lut_generate_sky_view(suns[k][0], suns[k][1]);
      cmp_state();
      cmp_tables();
    }
  }

  /* ---- random samples ---- */
  g_op = "sample_transmittance";
  for (long i = 0; i < 20000; i++) {
    float u = coord(), v = coord();
    for (int j = 0; j < 4; j++)
      c[j] = r[j] = 7.0f;
    c_ref_atmosphere_lut_sample_transmittance(u, v, c);
    atmosphere_lut_sample_transmittance(u, v, r);
    cmp_rgba("sample_transmittance", i, c, r);
  }
  g_op = "sample_sky_view";
  for (long i = 0; i < 4000; i++) {
    float u = coord(), v = coord(), phi = angle(), theta = angle();
    for (int j = 0; j < 4; j++)
      c[j] = r[j] = 7.0f;
    c_ref_atmosphere_lut_sample_sky_view(u, v, phi, theta, c);
    atmosphere_lut_sample_sky_view(u, v, phi, theta, r);
    cmp_rgba("sample_sky_view", i, c, r);
  }
  c_ref_atmosphere_lut_sample_transmittance(0.5f, 0.5f, NULL);
  atmosphere_lut_sample_transmittance(0.5f, 0.5f, NULL);
  c_ref_atmosphere_lut_sample_sky_view(0.5f, 0.5f, 0.1f, 0.2f, NULL);
  atmosphere_lut_sample_sky_view(0.5f, 0.5f, 0.1f, 0.2f, NULL);
  cmp_state();

  /* ---- shutdown and init again ---- */
  g_op = "shutdown";
  c_ref_atmosphere_lut_shutdown();
  atmosphere_lut_shutdown();
  cmp_state();
  c_ref_atmosphere_lut_shutdown();
  atmosphere_lut_shutdown();
  cmp_state();
  for (int i = 0; i < 4; i++)
    c[i] = r[i] = 7.0f;
  c_ref_atmosphere_lut_sample_sky_view(0.5f, 0.2f, 0.1f, 0.2f, c);
  atmosphere_lut_sample_sky_view(0.5f, 0.2f, 0.1f, 0.2f, r);
  cmp_rgba("post-shutdown sky_view", 0, c, r);

  g_op = "re-init";
  c_ref_atmosphere_lut_init();
  atmosphere_lut_init();
  cmp_state();
  c_ref_atmosphere_lut_generate_sky_view(0.7f, 1.0f);
  atmosphere_lut_generate_sky_view(0.7f, 1.0f);
  c_ref_atmosphere_lut_generate_transmittance();
  atmosphere_lut_generate_transmittance();
  cmp_state();
  cmp_tables();
  c_ref_atmosphere_lut_shutdown();
  atmosphere_lut_shutdown();
  cmp_state();

  printf("atmosphere_lut parity: %lu checks, %lu mismatches\n", g_checks,
         g_mismatches);
  if (g_mismatches && !PARITY_REPORT_ONLY)
    return 1;
  return 0;
}
