/*
 * surface_atlas_parity_test.c
 * Parity: rust/engine_lighting_surface_atlas against the C reference
 * src/engine/lighting/lumen/surface_cache/surface_atlas.c, built with every
 * export renamed c_ref_<name>.
 *
 * Both sides run the same pseudo-random sequences of init / shutdown /
 * allocate in lockstep. After every call the driver compares the return
 * value, both outputs (prefilled with a sentinel so untouched outputs are
 * checked too), the lightmap packer init/shutdown calls, and every logger
 * call (level, category and formatted text). The packer and logger are
 * defined here and shared by both sides; g_side says whose call it is.
 */

#include "core/logging/unified_logger.h"
#include "lighting/lumen/surface_cache/surface_atlas.h"

#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

#ifndef PARITY_REPORT_ONLY
#define PARITY_REPORT_ONLY 0
#endif

int c_ref_surface_atlas_init(uint32_t size);
void c_ref_surface_atlas_shutdown(void);
bool c_ref_surface_atlas_allocate(uint32_t w, uint32_t h, uint32_t *out_x,
                                  uint32_t *out_y);

/* ---- shared stand-ins for the C functions the atlas calls ---- */

typedef struct {
  uint32_t packer_inits;
  uint32_t packer_shutdowns;
  uint32_t logs;
  uint64_t log_hash;
} Record;

static Record g_rec[2];
static int g_side;
static int g_packer_result; /* what the packer init returns; ignored by C */

static uint64_t fnv(uint64_t h, const void *data, size_t n) {
  const unsigned char *p = (const unsigned char *)data;
  for (size_t i = 0; i < n; i++) {
    h ^= p[i];
    h *= 1099511628211ull;
  }
  return h;
}

int lighting_lightmap_packer_init(void) {
  g_rec[g_side].packer_inits++;
  return g_packer_result;
}

void lighting_lightmap_packer_shutdown(void) {
  g_rec[g_side].packer_shutdowns++;
}

void unified_logger_log(LogLevel level, LogCategory category, const char *file,
                        int line, const char *function, const char *format,
                        ...) {
  (void)file;
  (void)line;
  (void)function;
  char text[256];
  va_list ap;
  va_start(ap, format);
  vsnprintf(text, sizeof text, format, ap);
  va_end(ap);
  Record *rec = &g_rec[g_side];
  int fields[2] = {(int)level, (int)category};
  rec->log_hash = fnv(rec->log_hash, fields, sizeof fields);
  rec->log_hash = fnv(rec->log_hash, text, strlen(text) + 1);
  rec->logs++;
}

/* ---- comparison ---- */

static unsigned long g_checks;
static unsigned long g_mismatches;
static unsigned long g_alloc_ok;
static unsigned long g_alloc_fail;

static void check_u64(const char *what, uint64_t c, uint64_t r,
                      unsigned seed, int step) {
  g_checks++;
  if (c != r) {
    g_mismatches++;
    if (g_mismatches <= 20)
      fprintf(stderr, "MISMATCH seed %u step %d %s: C %llu Rust %llu\n", seed,
              step, what, (unsigned long long)c, (unsigned long long)r);
  }
}

static void check_records(unsigned seed, int step) {
  check_u64("packer inits", g_rec[0].packer_inits, g_rec[1].packer_inits,
            seed, step);
  check_u64("packer shutdowns", g_rec[0].packer_shutdowns,
            g_rec[1].packer_shutdowns, seed, step);
  check_u64("log count", g_rec[0].logs, g_rec[1].logs, seed, step);
  check_u64("log hash", g_rec[0].log_hash, g_rec[1].log_hash, seed, step);
}

/* ---- inputs ---- */

static uint32_t g_rng;

static uint32_t next(void) {
  g_rng ^= g_rng << 13;
  g_rng ^= g_rng >> 17;
  g_rng ^= g_rng << 5;
  return g_rng;
}

static const uint32_t k_sizes[] = {0u,          1u,          2u,
                                   7u,          16u,         64u,
                                   100u,        256u,        1024u,
                                   4096u,       0x7FFFFFFFu, 0x80000000u,
                                   0xFFFFFFFEu, 0xFFFFFFFFu};
#define N_SIZES (sizeof k_sizes / sizeof k_sizes[0])

static uint32_t g_cur_size; /* last requested init size, to aim dims */

static uint32_t pick_dim(void) {
  uint32_t r = next() % 10;
  switch (r) {
  case 0:
    return 0;
  case 1:
    return k_sizes[next() % N_SIZES];
  case 2:
    return g_cur_size;
  case 3:
    return g_cur_size + (next() % 3) - 1; /* size-1, size, size+1 (wraps) */
  case 4:
    return g_cur_size ? next() % g_cur_size + 1 : 1;
  case 5:
    return g_cur_size / (1 + next() % 4);
  default:
    return 1 + next() % 40;
  }
}

/* ---- driver ---- */

static void run_seed(unsigned seed, int steps) {
  g_rng = seed * 2654435761u + 1u;
  if (!g_rng)
    g_rng = 1;

  for (int step = 0; step < steps; step++) {
    uint32_t op = next() % 100;
    if (op < 6) {
      uint32_t size = k_sizes[next() % N_SIZES];
      if (next() % 3 == 0)
        size = 1 + next() % 200;
      g_cur_size = size;
      g_packer_result = (int)(next() % 3) - 1;
      g_side = 0;
      int rc = c_ref_surface_atlas_init(size);
      g_side = 1;
      int rr = surface_atlas_init(size);
      check_u64("init rc", (uint64_t)(int64_t)rc, (uint64_t)(int64_t)rr,
                seed, step);
    } else if (op < 10) {
      g_side = 0;
      c_ref_surface_atlas_shutdown();
      g_side = 1;
      surface_atlas_shutdown();
    } else {
      uint32_t w = pick_dim();
      uint32_t h = pick_dim();
      int null_mode = (int)(next() % 8); /* 0: x NULL, 1: y NULL, 2: both */
      uint32_t cx = 0xDEADBEEFu, cy = 0xFEEDFACEu;
      uint32_t rx = 0xDEADBEEFu, ry = 0xFEEDFACEu;
      g_side = 0;
      bool cb = c_ref_surface_atlas_allocate(
          w, h, (null_mode == 0 || null_mode == 2) ? NULL : &cx,
          (null_mode == 1 || null_mode == 2) ? NULL : &cy);
      g_side = 1;
      bool rb = surface_atlas_allocate(
          w, h, (null_mode == 0 || null_mode == 2) ? NULL : &rx,
          (null_mode == 1 || null_mode == 2) ? NULL : &ry);
      if (cb)
        g_alloc_ok++;
      else
        g_alloc_fail++;
      check_u64("allocate rc", cb, rb, seed, step);
      check_u64("out_x", cx, rx, seed, step);
      check_u64("out_y", cy, ry, seed, step);
    }
    check_records(seed, step);
  }
  /* Leave both sides shut down for the next seed. */
  g_side = 0;
  c_ref_surface_atlas_shutdown();
  g_side = 1;
  surface_atlas_shutdown();
  check_records(seed, steps);
}

int main(void) {
  /* Directed: the scenario of tests/surface_atlas_test.c. */
  static const struct {
    uint32_t w, h;
  } k_directed[] = {{0, 1},  {1, 0},  {65, 1},  {1, 65}, {32, 16}, {32, 16},
                    {16, 32}, {16, 8}, {48, 8}, {64, 8}, {1, 1}};
  g_side = 0;
  c_ref_surface_atlas_init(64);
  g_side = 1;
  surface_atlas_init(64);
  for (size_t i = 0; i < sizeof k_directed / sizeof k_directed[0]; i++) {
    uint32_t cx = 7, cy = 9, rx = 7, ry = 9;
    g_side = 0;
    bool cb = c_ref_surface_atlas_allocate(k_directed[i].w, k_directed[i].h,
                                           &cx, &cy);
    g_side = 1;
    bool rb =
        surface_atlas_allocate(k_directed[i].w, k_directed[i].h, &rx, &ry);
    check_u64("directed rc", cb, rb, 0, (int)i);
    check_u64("directed x", cx, rx, 0, (int)i);
    check_u64("directed y", cy, ry, 0, (int)i);
  }
  g_side = 0;
  c_ref_surface_atlas_shutdown();
  g_side = 1;
  surface_atlas_shutdown();
  check_records(0, -1);

  /* Randomised sequences. */
  const unsigned seeds = 400;
  const int steps = 2000;
  for (unsigned seed = 1; seed <= seeds; seed++)
    run_seed(seed, steps);

  printf("surface_atlas parity: %u seeds x %d steps, %lu checks, %lu "
         "mismatches; allocations %lu ok / %lu rejected; packer inits %u "
         "shutdowns %u, logs %u (C side)\n",
         seeds, steps, g_checks, g_mismatches, g_alloc_ok, g_alloc_fail,
         g_rec[0].packer_inits,
         g_rec[0].packer_shutdowns, g_rec[0].logs);
  if (g_mismatches && !PARITY_REPORT_ONLY) {
    printf("FAIL\n");
    return 1;
  }
  printf("PASS\n");
  return 0;
}
