/*
 * light_system_parity_test.c
 *
 * Runs the original light registry (src/engine/lighting/light_system.c,
 * built with its eight exports renamed to c_ref_*) and the Rust port
 * (rust/engine_lighting_light_system) side by side. Both keep their state in
 * statics, so each side is a separate registry driven with the same calls.
 *
 * Per seed both sides start shut down and go through random init, shutdown,
 * update, create (valid and out-of-range light types), destroy (handed-out
 * ids, 0, unknown and random ids), get_light (with random writes through the
 * returned pointer to every field, the id included, so later lookups hit
 * changed and duplicate ids), get_all_lights (with and without a count
 * pointer), prune, and filling the table past its 1024 slots. After every
 * operation the driver compares:
 *   - the return value (ids, bools, NULL-ness; get_light pointers as slot
 *     indices; the packed array pointer must stay the same on each side);
 *   - the text each side wrote to stdout (captured into one temp file);
 *   - the whole active set, through get_all_lights on both sides: the count
 *     and every byte of every packed light except the padding bytes no
 *     member covers (10..15 and 120..127), so floats compare by bits.
 * The explicit get_all_lights operation also compares all 1024 packed slots,
 * including the stale entries past the count.
 */

#include "lighting/light_system.h"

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
#define SLOTS 1024

_Static_assert(sizeof(Vec3) == 16 && _Alignof(Vec3) == 16, "Vec3 layout");
_Static_assert(sizeof(LightBase) == 48, "LightBase layout");
_Static_assert(offsetof(LightBase, type) == 4, "LightBase layout");
_Static_assert(offsetof(LightBase, enabled) == 8, "LightBase layout");
_Static_assert(offsetof(LightBase, cast_shadows) == 9, "LightBase layout");
_Static_assert(offsetof(LightBase, color) == 16, "LightBase layout");
_Static_assert(offsetof(LightBase, intensity) == 32, "LightBase layout");
_Static_assert(offsetof(LightBase, shadow_bias) == 36, "LightBase layout");
_Static_assert(offsetof(LightBase, shadow_normal_bias) == 40, "LightBase layout");
_Static_assert(offsetof(LightBase, shadow_map_resolution) == 44, "LightBase layout");
_Static_assert(sizeof(DirectionalLight) == 64, "DirectionalLight layout");
_Static_assert(offsetof(DirectionalLight, direction) == 48, "DirectionalLight layout");
_Static_assert(sizeof(PointLight) == 96, "PointLight layout");
_Static_assert(offsetof(PointLight, position) == 48, "PointLight layout");
_Static_assert(offsetof(PointLight, range) == 64, "PointLight layout");
_Static_assert(offsetof(PointLight, quadratic_attenuation) == 76, "PointLight layout");
_Static_assert(offsetof(PointLight, ies_texture_id) == 80, "PointLight layout");
_Static_assert(offsetof(PointLight, use_ies_profile) == 84, "PointLight layout");
_Static_assert(offsetof(PointLight, source_radius) == 88, "PointLight layout");
_Static_assert(offsetof(PointLight, source_length) == 92, "PointLight layout");
_Static_assert(sizeof(SpotLight) == 128, "SpotLight layout");
_Static_assert(offsetof(SpotLight, direction) == 64, "SpotLight layout");
_Static_assert(offsetof(SpotLight, range) == 80, "SpotLight layout");
_Static_assert(offsetof(SpotLight, inner_cone_angle) == 84, "SpotLight layout");
_Static_assert(offsetof(SpotLight, outer_cone_angle) == 88, "SpotLight layout");
_Static_assert(offsetof(SpotLight, constant_attenuation) == 92, "SpotLight layout");
_Static_assert(offsetof(SpotLight, quadratic_attenuation) == 100, "SpotLight layout");
_Static_assert(offsetof(SpotLight, ies_texture_id) == 104, "SpotLight layout");
_Static_assert(offsetof(SpotLight, use_ies_profile) == 108, "SpotLight layout");
_Static_assert(offsetof(SpotLight, source_radius) == 112, "SpotLight layout");
_Static_assert(offsetof(SpotLight, cookie_texture_id) == 116, "SpotLight layout");
_Static_assert(sizeof(SkyLight) == 96, "SkyLight layout");
_Static_assert(offsetof(SkyLight, cubemap_texture_id) == 48, "SkyLight layout");
_Static_assert(offsetof(SkyLight, tint_color) == 64, "SkyLight layout");
_Static_assert(offsetof(SkyLight, rotation) == 80, "SkyLight layout");
_Static_assert(offsetof(SkyLight, contrast) == 84, "SkyLight layout");
_Static_assert(offsetof(SkyLight, real_time_capture) == 88, "SkyLight layout");
_Static_assert(sizeof(Light) == 128 && _Alignof(Light) == 16, "Light layout");

bool c_ref_light_system_init(void);
void c_ref_light_system_shutdown(void);
void c_ref_light_system_update(float delta_time);
uint32_t c_ref_light_system_create_light(LightType type);
void c_ref_light_system_destroy_light(uint32_t id);
Light *c_ref_light_system_get_light(uint32_t id);
const Light *c_ref_light_system_get_all_lights(uint32_t *out_count);
void c_ref_light_system_prune(void);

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

static char g_text[2][1 << 16];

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

/* ----------------------------------------------------------- comparisons */

/* Bytes of a Light that some member covers: all but 10..15 and 120..127. */
static int light_diff(const Light *a, const Light *b) {
  const unsigned char *x = (const unsigned char *)a;
  const unsigned char *y = (const unsigned char *)b;
  for (int i = 0; i < 120; i++) {
    if (i >= 10 && i < 16) continue;
    if (x[i] != y[i]) return i;
  }
  return -1;
}

static void check_light(const char *what, const Light *c, const Light *r) {
  g_checks++;
  int at = light_diff(c, r);
  if (at >= 0) {
    uint32_t cw, rw;
    memcpy(&cw, (const char *)c + (at & ~3), 4);
    memcpy(&rw, (const char *)r + (at & ~3), 4);
    char label[96];
    snprintf(label, sizeof label, "%s byte %d (word at %d)", what, at, at & ~3);
    fail(label, cw, rw);
  }
}

static const Light *g_packed[2];
static Light *g_slot0[2];

static void check_packed_ptr(const Light *c, const Light *r) {
  if (c) {
    if (!g_packed[0]) g_packed[0] = c;
    check_u64("packed pointer stable (C)", 1, c == g_packed[0]);
  }
  if (r) {
    if (!g_packed[1]) g_packed[1] = r;
    check_u64("packed pointer stable (Rust)", 1, r == g_packed[1]);
  }
}

/* The whole active set, through get_all_lights. */
static void check_state(int all_slots) {
  uint32_t cn = 0xDEADBEEF, rn = 0xFEEDFACE;
  const Light *c, *r;
  BOTH(c = c_ref_light_system_get_all_lights(&cn),
       r = light_system_get_all_lights(&rn));
  check_u64("get_all_lights NULL", c == NULL, r == NULL);
  check_u64("get_all_lights count", cn, rn);
  check_packed_ptr(c, r);
  if (!c || !r) return;
  uint32_t n = all_slots ? SLOTS : (cn < rn ? cn : rn);
  for (uint32_t i = 0; i < n; i++) {
    char what[48];
    snprintf(what, sizeof what, "packed[%u]", i);
    check_light(what, &c[i], &r[i]);
  }
}

/* --------------------------------------------------------------- the ops */

#define MAX_IDS 4096
static uint32_t g_ids[MAX_IDS];
static unsigned g_nids;

static void remember(uint32_t id) {
  if (id && g_nids < MAX_IDS) g_ids[g_nids++] = id;
}

static uint32_t pick_id(void) {
  switch (below(8)) {
  case 0:
    return 0;
  case 1:
    return rnd() ^ (rnd() << 16);
  case 2:
    return 1 + below(g_nids + 4);
  default:
    return g_nids ? g_ids[below(g_nids)] : 1 + below(4);
  }
}

static LightType pick_type(void) {
  if (below(8) == 0) {
    static const int odd[] = {-1, 5, 6, 1000, -2147483647 - 1, 2147483647};
    return (LightType)odd[below(6)];
  }
  return (LightType)below(5);
}

/* Writable fields of a Light: offset, size, kind (0 int, 1 float, 2 bool). */
static const struct {
  unsigned off, size, kind;
} k_fields[] = {
    {0, 4, 0},   {4, 4, 0},   {8, 1, 2},   {9, 1, 2},   {16, 4, 1},
    {20, 4, 1},  {24, 4, 1},  {28, 4, 1},  {32, 4, 1},  {36, 4, 1},
    {40, 4, 1},  {44, 4, 0},  {48, 4, 1},  {52, 4, 1},  {56, 4, 1},
    {60, 4, 1},  {64, 4, 1},  {68, 4, 1},  {72, 4, 1},  {76, 4, 1},
    {80, 4, 0},  {84, 1, 2},  {84, 4, 1},  {88, 4, 1},  {88, 1, 2},
    {92, 4, 1},  {96, 4, 1},  {100, 4, 1}, {104, 4, 0}, {108, 1, 2},
    {112, 4, 1}, {116, 4, 0},
};

static void mutate(Light *c, Light *r) {
  unsigned k = below(sizeof k_fields / sizeof k_fields[0]);
  unsigned char bytes[4];
  if (k_fields[k].kind == 2) {
    bytes[0] = (unsigned char)below(2);
  } else if (k_fields[k].kind == 1) {
    float f = rnd_float();
    memcpy(bytes, &f, 4);
  } else {
    uint32_t v = k_fields[k].off == 0 ? pick_id() : rnd() ^ (rnd() << 16);
    memcpy(bytes, &v, 4);
  }
  memcpy((char *)c + k_fields[k].off, bytes, k_fields[k].size);
  memcpy((char *)r + k_fields[k].off, bytes, k_fields[k].size);
}

static void op_get_light(uint32_t id, int may_mutate) {
  Light *c, *r;
  BOTH(c = c_ref_light_system_get_light(id), r = light_system_get_light(id));
  check_u64("get_light NULL", c == NULL, r == NULL);
  if (!c || !r) return;
  check_u64("get_light slot", (unsigned long long)(c - g_slot0[0]),
            (unsigned long long)(r - g_slot0[1]));
  check_light("get_light", c, r);
  if (may_mutate) {
    unsigned n = 1 + below(3);
    for (unsigned i = 0; i < n; i++) mutate(c, r);
  }
}

static void op_fill(void) {
  for (unsigned i = 0; i < SLOTS + 2; i++) {
    LightType t = pick_type();
    uint32_t c, r;
    BOTH(c = c_ref_light_system_create_light(t),
         r = light_system_create_light(t));
    check_u64("create (fill)", c, r);
    remember(c);
  }
}

static void step(void) {
  unsigned op = below(100);
  if (op < 6) {
    g_op = "init";
    bool c, r;
    BOTH(c = c_ref_light_system_init(), r = light_system_init());
    check_u64("init", c, r);
  } else if (op < 9) {
    g_op = "shutdown";
    BOTH(c_ref_light_system_shutdown(), light_system_shutdown());
    g_nids = 0;
  } else if (op < 13) {
    g_op = "update";
    float dt = rnd_float();
    BOTH(c_ref_light_system_update(dt), light_system_update(dt));
  } else if (op < 43) {
    g_op = "create";
    LightType t = pick_type();
    uint32_t c, r;
    BOTH(c = c_ref_light_system_create_light(t),
         r = light_system_create_light(t));
    check_u64("create", c, r);
    remember(c);
  } else if (op < 58) {
    g_op = "destroy";
    uint32_t id = pick_id();
    BOTH(c_ref_light_system_destroy_light(id), light_system_destroy_light(id));
  } else if (op < 80) {
    g_op = "get_light";
    op_get_light(pick_id(), below(2));
  } else if (op < 88) {
    g_op = "get_all_lights";
    if (below(3) == 0) {
      const Light *c, *r;
      BOTH(c = c_ref_light_system_get_all_lights(NULL),
           r = light_system_get_all_lights(NULL));
      check_u64("get_all_lights(NULL) NULL", c == NULL, r == NULL);
      check_packed_ptr(c, r);
    }
    check_state(1);
    return;
  } else if (op < 94) {
    g_op = "prune";
    BOTH(c_ref_light_system_prune(), light_system_prune());
  } else if (op < 95 && (g_seed % 8) == 0) {
    g_op = "fill";
    op_fill();
  } else {
    g_op = "get_light(no write)";
    op_get_light(pick_id(), 0);
  }
  check_state(0);
}

/* Slot 0 of each side's table, for turning get_light pointers into slots. */
static void find_slot0(void) {
  g_op = "setup";
  BOTH(c_ref_light_system_shutdown(), light_system_shutdown());
  BOTH(c_ref_light_system_init(), light_system_init());
  uint32_t c, r;
  BOTH(c = c_ref_light_system_create_light(LIGHT_TYPE_POINT),
       r = light_system_create_light(LIGHT_TYPE_POINT));
  check_u64("setup create", c, r);
  g_slot0[0] = c_ref_light_system_get_light(c);
  g_slot0[1] = light_system_get_light(r);
  if (!g_slot0[0] || !g_slot0[1]) {
    fprintf(stderr, "setup: no slot 0\n");
    exit(2);
  }
}

int main(void) {
  capture_init();
  find_slot0();
  for (g_seed = 0; g_seed < SEEDS; g_seed++) {
    g_rng = 0x9E3779B97F4A7C15ull ^ ((uint64_t)(g_seed + 1) * 0xD1B54A32D192ED03ull);
    g_step = 0;
    g_op = "reset";
    BOTH(c_ref_light_system_shutdown(), light_system_shutdown());
    g_nids = 0;
    if (g_seed % 4 != 3) {
      bool c, r;
      BOTH(c = c_ref_light_system_init(), r = light_system_init());
      check_u64("init", c, r);
    }
    check_state(1);
    for (g_step = 1; g_step <= OPS; g_step++) step();
  }
  fprintf(g_out,
          "light_system parity: %llu checks, %llu mismatches (%u seeds x %u "
          "ops)\n",
          g_checks, g_mismatches, SEEDS, OPS);
  fflush(g_out);
  if (g_mismatches && !PARITY_REPORT_ONLY) return 1;
  return 0;
}
