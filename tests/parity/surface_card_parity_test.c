/*
 * surface_card_parity_test.c
 *
 * Runs the original Lumen surface card pool
 * (src/engine/lighting/lumen/surface_cache/surface_card.c, built with its
 * fourteen exports renamed to c_ref_*) and the Rust port
 * (rust/engine_lighting_surface_card) side by side. Both keep their state in
 * statics, so each side is a separate pool driven with the same calls.
 *
 * Per seed both sides start shut down and go through random init, shutdown,
 * create (random descriptors with NaNs, infinities and random bits in every
 * lane, padding lane included; NULL handle or descriptor), destroy (handed
 * out, random and out-of-range ids), generate_for_mesh (NULL arguments, and
 * near a full pool so the rollback runs), bulk fills up to and past the 1024
 * slots, is_valid, get_info (NULL and random handles), update, mark_dirty,
 * process_pending, get_count, get_memory_usage and debug_print. After every
 * operation the driver compares:
 *   - the return value;
 *   - every byte of the handles, counts and info structs the call may write,
 *     each prefilled with the same sentinel on both sides, so writes that
 *     should not happen (padding, handles past a failure) are caught too;
 *   - the text each side wrote to stdout (captured into one temp file);
 *   - the whole pool through the public API: get_count, is_valid on all
 *     1024 slots and ids just past them, and get_info (all 48 bytes, floats
 *     by bits) for every valid slot.
 * The descriptor's normal, extent and mesh_id are not readable through the
 * API; the crate's unit tests check them.
 */

#include "lighting/lumen/surface_cache/surface_card.h"

#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#ifdef _WIN32
#include <io.h>
#else
#include <unistd.h>
#endif

#ifndef PARITY_REPORT_ONLY
#define PARITY_REPORT_ONLY 0
#endif

#define SEEDS 200
#define OPS 300
#define SLOTS 1024u

_Static_assert(sizeof(vec3_t) == 16 && _Alignof(vec3_t) == 16, "vec3 layout");
_Static_assert(sizeof(lumen_surface_atlas_region_t) == 32, "atlas region layout");
_Static_assert(sizeof(lumen_surface_card_t) == 96, "card layout");
_Static_assert(offsetof(lumen_surface_card_t, normal) == 16, "card layout");
_Static_assert(offsetof(lumen_surface_card_t, extent) == 32, "card layout");
_Static_assert(offsetof(lumen_surface_card_t, atlas_region) == 48, "card layout");
_Static_assert(offsetof(lumen_surface_card_t, mesh_id) == 80, "card layout");
_Static_assert(offsetof(lumen_surface_card_t, active) == 84, "card layout");
_Static_assert(sizeof(lumen_surface_card_handle_t) == 4, "handle layout");
_Static_assert(sizeof(lumen_surface_card_desc_t) == 64, "desc layout");
_Static_assert(offsetof(lumen_surface_card_desc_t, mesh_id) == 48, "desc layout");
_Static_assert(offsetof(lumen_surface_card_desc_t, flags) == 52, "desc layout");
_Static_assert(sizeof(lumen_surface_card_info_t) == 48, "info layout");
_Static_assert(offsetof(lumen_surface_card_info_t, position) == 16, "info layout");
_Static_assert(offsetof(lumen_surface_card_info_t, active) == 32, "info layout");
_Static_assert(offsetof(lumen_surface_card_info_t, initialized) == 33, "info layout");

int c_ref_lumen_surface_card_init(void);
void c_ref_lumen_surface_card_shutdown(void);
int c_ref_lumen_surface_card_create(lumen_surface_card_handle_t *out_handle,
                                    const lumen_surface_card_desc_t *desc);
void c_ref_lumen_surface_card_destroy(lumen_surface_card_handle_t handle);
int c_ref_lumen_surface_card_generate_for_mesh(
    uint32_t mesh_id, lumen_surface_card_handle_t *out_handles,
    uint32_t *out_count);
int c_ref_lumen_surface_card_update(lumen_surface_card_handle_t handle,
                                    const void *data, size_t size);
bool c_ref_lumen_surface_card_is_valid(lumen_surface_card_handle_t handle);
int c_ref_lumen_surface_card_get_info(lumen_surface_card_handle_t handle,
                                      lumen_surface_card_info_t *out_info);
void c_ref_lumen_surface_card_mark_dirty(lumen_surface_card_handle_t handle);
int c_ref_lumen_surface_card_process_pending(void);
uint32_t c_ref_lumen_surface_card_get_count(void);
size_t c_ref_lumen_surface_card_get_memory_usage(void);
void c_ref_lumen_surface_card_debug_print(void);

/* ---------------------------------------------------------------- report */

static FILE *g_out; /* the real stdout; fd 1 goes to the capture file */
static unsigned long long g_checks, g_mismatches;
static unsigned g_seed, g_step;
static const char *g_op = "";

static void fail(const char *what, unsigned long long c, unsigned long long r) {
  g_mismatches++;
  if (g_mismatches <= 20)
    fprintf(stderr, "MISMATCH seed %u step %u op %s: %s: C %llu, Rust %llu\n",
            g_seed, g_step, g_op, what, c, r);
}

static void check_u64(const char *what, unsigned long long c,
                      unsigned long long r) {
  g_checks++;
  if (c != r) fail(what, c, r);
}

/* Byte-for-byte; reports the first differing 32-bit word. */
static void check_bytes(const char *what, const void *c, const void *r,
                        size_t n) {
  g_checks++;
  const unsigned char *x = c, *y = r;
  for (size_t i = 0; i < n; i++) {
    if (x[i] != y[i]) {
      uint32_t cw = 0, rw = 0;
      size_t at = i & ~(size_t)3;
      memcpy(&cw, x + at, n - at < 4 ? n - at : 4);
      memcpy(&rw, y + at, n - at < 4 ? n - at : 4);
      char label[96];
      snprintf(label, sizeof label, "%s byte %zu (word at %zu)", what, i, at);
      fail(label, cw, rw);
      return;
    }
  }
}

/* ------------------------------------------------------- stdout capture */

static int g_cap_fd;
static long g_cap_pos;

static void capture_init(void) {
  fflush(stdout);
  int saved = dup(1);
  g_out = fdopen(saved, "w");
  FILE *tmp = tmpfile();
  if (!g_out || !tmp) {
    fprintf(stderr, "capture setup failed\n");
    exit(2);
  }
  dup2(fileno(tmp), 1);
  g_cap_fd = 1;
  g_cap_pos = 0;
}

/* Everything written to stdout since the last call, NUL-terminated. */
static void capture_take(char *buf, size_t cap) {
  fflush(stdout);
  long end = lseek(g_cap_fd, 0, SEEK_CUR);
  long n = end - g_cap_pos;
  if (n < 0) n = 0;
  if ((size_t)n > cap - 1) n = (long)(cap - 1);
  lseek(g_cap_fd, g_cap_pos, SEEK_SET);
  long got = n > 0 ? (long)read(g_cap_fd, buf, (unsigned)n) : 0;
  if (got < 0) got = 0;
  buf[got] = '\0';
  lseek(g_cap_fd, end, SEEK_SET);
  g_cap_pos = end;
}

static char g_text[2][1 << 12];

static void check_text(void) {
  g_checks++;
  if (strcmp(g_text[0], g_text[1]) != 0) {
    g_mismatches++;
    if (g_mismatches <= 20)
      fprintf(stderr,
              "MISMATCH seed %u step %u op %s: stdout\n  C:    \"%s\"\n"
              "  Rust: \"%s\"\n",
              g_seed, g_step, g_op, g_text[0], g_text[1]);
  }
}

/* Runs one side's call, then the other's, capturing each side's output. */
#define BOTH(c_stmt, r_stmt)                                                   \
  do {                                                                         \
    capture_take(g_text[0], sizeof g_text[0]);                                 \
    c_stmt;                                                                    \
    capture_take(g_text[0], sizeof g_text[0]);                                 \
    r_stmt;                                                                    \
    capture_take(g_text[1], sizeof g_text[1]);                                 \
    check_text();                                                              \
  } while (0)

/* ------------------------------------------------------------------- rng */

static uint64_t g_rng;

static uint32_t rnd(void) {
  g_rng ^= g_rng << 13;
  g_rng ^= g_rng >> 7;
  g_rng ^= g_rng << 17;
  return (uint32_t)(g_rng >> 16);
}

static uint32_t below(uint32_t n) { return n ? rnd() % n : 0; }

static float rnd_float(void) {
  static const float nice[] = {0.0f, -0.0f, 1.0f, -1.0f, 0.5f, 10.0f, 1e-30f,
                               3.4e38f};
  uint32_t bits;
  float f;
  switch (below(4)) {
  case 0:
    return nice[below(8)];
  case 1:
    bits = 0x7FC00000u | below(0x400000u) | (below(2) << 31); /* NaNs */
    break;
  case 2:
    bits = below(2) ? 0x7F800000u : 0xFF800000u; /* infinities */
    break;
  default:
    bits = rnd() ^ (rnd() << 16);
    break;
  }
  memcpy(&f, &bits, sizeof f);
  return f;
}

static void rnd_vec(vec3_t *v) {
  for (int i = 0; i < 4; i++) v->e[i] = rnd_float(); /* padding lane too */
}

static void rnd_desc(lumen_surface_card_desc_t *d) {
  memset(d, 0, sizeof *d);
  rnd_vec(&d->position);
  rnd_vec(&d->normal);
  rnd_vec(&d->extent);
  d->mesh_id = rnd() ^ (rnd() << 16);
  d->flags = rnd();
}

/* Mostly slot ids, sometimes ids just past the table or random. */
static uint32_t rnd_id(void) {
  switch (below(8)) {
  case 0:
    return SLOTS + below(4);
  case 1:
    return rnd() ^ (rnd() << 16);
  case 2:
    return below(8);
  default:
    return below(SLOTS);
  }
}

static uint8_t g_sentinel;

/* ----------------------------------------------------------- comparisons */

static void check_state(void) {
  check_u64("get_count", c_ref_lumen_surface_card_get_count(),
            lumen_surface_card_get_count());
  for (uint32_t i = 0; i < SLOTS + 2; i++) {
    lumen_surface_card_handle_t h = {i};
    bool c = c_ref_lumen_surface_card_is_valid(h);
    bool r = lumen_surface_card_is_valid(h);
    check_u64("is_valid", c, r);
    if (!c && !r) continue;
    lumen_surface_card_info_t ci, ri;
    memset(&ci, g_sentinel, sizeof ci);
    memset(&ri, g_sentinel, sizeof ri);
    int crc = c_ref_lumen_surface_card_get_info(h, &ci);
    int rrc = lumen_surface_card_get_info(h, &ri);
    check_u64("state get_info rc", (unsigned)crc, (unsigned)rrc);
    check_bytes("state get_info", &ci, &ri, sizeof ci);
  }
}

/* -------------------------------------------------------------- one step */

static void op_create(void) {
  g_op = "create";
  lumen_surface_card_desc_t d;
  rnd_desc(&d);
  lumen_surface_card_handle_t ch, rh;
  memset(&ch, g_sentinel, sizeof ch);
  memset(&rh, g_sentinel, sizeof rh);
  uint32_t mode = below(16);
  lumen_surface_card_handle_t *cp = mode == 0 ? NULL : &ch;
  lumen_surface_card_handle_t *rp = mode == 0 ? NULL : &rh;
  const lumen_surface_card_desc_t *dp = mode == 1 ? NULL : &d;
  int c, r;
  BOTH(c = c_ref_lumen_surface_card_create(cp, dp),
       r = lumen_surface_card_create(rp, dp));
  check_u64("create rc", (unsigned)c, (unsigned)r);
  check_bytes("create handle", &ch, &rh, sizeof ch);
}

static void op_fill(void) {
  g_op = "fill";
  uint32_t n = below(4) == 0 ? SLOTS + 8 : 1 + below(SLOTS / 2);
  for (uint32_t i = 0; i < n; i++) op_create();
  g_op = "fill";
}

static void op_generate(void) {
  g_op = "generate_for_mesh";
  lumen_surface_card_handle_t ch[6], rh[6];
  uint32_t cc, rc_;
  memset(ch, g_sentinel, sizeof ch);
  memset(rh, g_sentinel, sizeof rh);
  memset(&cc, g_sentinel, sizeof cc);
  memset(&rc_, g_sentinel, sizeof rc_);
  uint32_t mode = below(16);
  uint32_t mesh = rnd() ^ (rnd() << 16);
  int c, r;
  BOTH(c = c_ref_lumen_surface_card_generate_for_mesh(
           mesh, mode == 0 ? NULL : ch, mode == 1 ? NULL : &cc),
       r = lumen_surface_card_generate_for_mesh(mesh, mode == 0 ? NULL : rh,
                                                mode == 1 ? NULL : &rc_));
  check_u64("generate rc", (unsigned)c, (unsigned)r);
  check_bytes("generate handles", ch, rh, sizeof ch);
  check_u64("generate count", cc, rc_);
}

static void step(void) {
  uint32_t k = below(100);
  lumen_surface_card_handle_t h = {rnd_id()};
  if (k < 3) {
    int c, r;
    g_op = "init";
    BOTH(c = c_ref_lumen_surface_card_init(), r = lumen_surface_card_init());
    check_u64("init rc", (unsigned)c, (unsigned)r);
  } else if (k < 5) {
    g_op = "shutdown";
    BOTH(c_ref_lumen_surface_card_shutdown(), lumen_surface_card_shutdown());
  } else if (k < 35) {
    op_create();
  } else if (k < 40) {
    op_fill();
  } else if (k < 60) {
    g_op = "destroy";
    BOTH(c_ref_lumen_surface_card_destroy(h), lumen_surface_card_destroy(h));
  } else if (k < 75) {
    op_generate();
  } else if (k < 82) {
    g_op = "get_info";
    lumen_surface_card_info_t ci, ri;
    memset(&ci, g_sentinel, sizeof ci);
    memset(&ri, g_sentinel, sizeof ri);
    bool null_out = below(8) == 0;
    int c, r;
    BOTH(c = c_ref_lumen_surface_card_get_info(h, null_out ? NULL : &ci),
         r = lumen_surface_card_get_info(h, null_out ? NULL : &ri));
    check_u64("get_info rc", (unsigned)c, (unsigned)r);
    check_bytes("get_info", &ci, &ri, sizeof ci);
  } else if (k < 86) {
    g_op = "update";
    char buf[8] = {0};
    size_t n = below(9);
    const void *data = below(2) ? buf : NULL;
    int c, r;
    BOTH(c = c_ref_lumen_surface_card_update(h, data, n),
         r = lumen_surface_card_update(h, data, n));
    check_u64("update rc", (unsigned)c, (unsigned)r);
  } else if (k < 89) {
    g_op = "mark_dirty";
    BOTH(c_ref_lumen_surface_card_mark_dirty(h),
         lumen_surface_card_mark_dirty(h));
  } else if (k < 92) {
    g_op = "process_pending";
    int c, r;
    BOTH(c = c_ref_lumen_surface_card_process_pending(),
         r = lumen_surface_card_process_pending());
    check_u64("process_pending rc", (unsigned)c, (unsigned)r);
  } else if (k < 95) {
    g_op = "get_memory_usage";
    size_t c, r;
    BOTH(c = c_ref_lumen_surface_card_get_memory_usage(),
         r = lumen_surface_card_get_memory_usage());
    check_u64("get_memory_usage", c, r);
  } else {
    g_op = "debug_print";
    BOTH(c_ref_lumen_surface_card_debug_print(),
         lumen_surface_card_debug_print());
  }
  check_state();
}

int main(void) {
  capture_init();
  for (g_seed = 0; g_seed < SEEDS; g_seed++) {
    g_rng = 0x9E3779B97F4A7C15ull ^ ((uint64_t)(g_seed + 1) * 0xD1B54A32D192ED03ull);
    g_sentinel = (uint8_t)rnd();
    g_step = 0;
    g_op = "reset";
    BOTH(c_ref_lumen_surface_card_shutdown(), lumen_surface_card_shutdown());
    if (g_seed % 4 != 3) {
      int c, r;
      g_op = "init";
      BOTH(c = c_ref_lumen_surface_card_init(), r = lumen_surface_card_init());
      check_u64("init rc", (unsigned)c, (unsigned)r);
    }
    check_state();
    for (g_step = 1; g_step <= OPS; g_step++) step();
  }
  fprintf(g_out,
          "surface_card parity: %llu checks, %llu mismatches (%u seeds x %u "
          "ops)\n",
          g_checks, g_mismatches, SEEDS, OPS);
  fflush(g_out);
  if (g_mismatches && !PARITY_REPORT_ONLY) return 1;
  return 0;
}
