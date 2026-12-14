/*
 * config_parity_test.c
 *
 * Runs the original C game configuration (src/engine/core/config.c, built
 * with every config_* function renamed to c_ref_*) and the Rust port
 * (libengine_rs, rust/engine_core_config) on the same inputs:
 *  - config_set_defaults, then config_validate and config_merge on random
 *    configs with values below, inside and above every range, NaN of both
 *    signs, infinities, -0 and subnormals;
 *  - config_save of random configs: the two files must match byte for byte,
 *    and a path in a missing directory must create nothing on either side;
 *  - config_load of random INI files: known and unknown keys, padded keys,
 *    spaces and tabs before values, decimal, hexadecimal, huge and malformed
 *    numbers, inf/nan spellings, lines over 255 bytes, CR, NUL bytes and
 *    lines without '=' or value;
 *  - a save on one side loaded by the other, both ways;
 *  - config_reload_if_modified against stamps around the file's mtime, a
 *    missing file and NULL arguments.
 * After each call every field must match (floats bit for bit, NaN by sign),
 * and the warnings each side logged must match as formatted text.
 */

#include "include/core/config.h"
#include "core/logging/unified_logger.h"

#include <math.h>
#include <stddef.h>
#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#ifdef _WIN32
#include <direct.h>
#include <process.h>
#define getpid _getpid
#define mkdir_dir(p) _mkdir(p)
#define rmdir _rmdir
#else
#include <unistd.h>
#define mkdir_dir(p) mkdir(p, 0700)
#endif

#ifndef PARITY_REPORT_ONLY
#define PARITY_REPORT_ONLY 0
#endif

#define SEEDS 60
#define ROUNDS 250

void c_ref_config_set_defaults(GameConfig *config);
void c_ref_config_validate(GameConfig *config);
void c_ref_config_load(GameConfig *config, const char *filename);
void c_ref_config_save(const GameConfig *config, const char *filename);
bool c_ref_config_reload_if_modified(GameConfig *config, const char *filename,
                                     u64 *last_modified);
void c_ref_config_merge(GameConfig *base, const GameConfig *overrides);

_Static_assert(sizeof(GameConfig) == 136, "GameConfig size changed");
_Static_assert(offsetof(GameConfig, world_seed) == 52, "world_seed offset");
_Static_assert(offsetof(GameConfig, controller_vibration) == 132,
               "controller_vibration offset");

/* ---- the warnings each call logs, formatted ---- */
static char g_log[16384];
static size_t g_log_len;

void unified_logger_log(LogLevel level, LogCategory category, const char *file,
                        int line, const char *function, const char *format,
                        ...) {
  (void)file;
  (void)line;
  char text[512];
  va_list ap;
  va_start(ap, format);
  vsnprintf(text, sizeof text, format, ap);
  va_end(ap);
  int n = snprintf(g_log + g_log_len, sizeof g_log - g_log_len, "%d|%d|%s|%s\n",
                   (int)level, (int)category, function, text);
  if (n > 0 && g_log_len + (size_t)n < sizeof g_log)
    g_log_len += (size_t)n;
}

static void log_take(char *out, size_t cap) {
  snprintf(out, cap, "%s", g_log);
  g_log_len = 0;
  g_log[0] = 0;
}

/* ---- random numbers ---- */
static uint64_t g_rng;
static unsigned long g_checks, g_mismatches;
static int g_seed, g_round;
static const char *g_op = "";

static uint32_t next_u32(void) {
  g_rng ^= g_rng << 13;
  g_rng ^= g_rng >> 7;
  g_rng ^= g_rng << 17;
  return (uint32_t)(g_rng >> 16);
}

static uint32_t below(uint32_t n) { return n ? next_u32() % n : 0; }

static void mismatch(const char *what, const char *c, const char *r) {
  g_mismatches++;
  if (g_mismatches <= 40)
    fprintf(stderr, "MISMATCH seed %d round %d op %s: %s:\n  C:    %s\n  Rust: %s\n",
            g_seed, g_round, g_op, what, c, r);
}

static void same_u(unsigned long long c, unsigned long long r,
                   const char *what) {
  g_checks++;
  if (c != r) {
    char a[32], b[32];
    snprintf(a, sizeof a, "%llu", c);
    snprintf(b, sizeof b, "%llu", r);
    mismatch(what, a, b);
  }
}

static void same_f(float c, float r, const char *what) {
  g_checks++;
  uint32_t bc, br;
  memcpy(&bc, &c, 4);
  memcpy(&br, &r, 4);
  /* NaN payloads come from strtod's "nan(...)" text; only the sign is
   * reproduced. */
  bool ok = (isnan(c) && isnan(r)) ? (signbit(c) == signbit(r)) : bc == br;
  if (!ok) {
    char a[48], b[48];
    snprintf(a, sizeof a, "%.9g (%08x)", c, bc);
    snprintf(b, sizeof b, "%.9g (%08x)", r, br);
    mismatch(what, a, b);
  }
}

static void same_s(const char *c, const char *r, const char *what) {
  g_checks++;
  if (strcmp(c, r) != 0)
    mismatch(what, c, r);
}

#define U(f) same_u(c->f, r->f, #f)
#define B(f) same_u((unsigned)c->f, (unsigned)r->f, #f)
#define F(f) same_f(c->f, r->f, #f)

static void same_config(const GameConfig *c, const GameConfig *r) {
  U(window_width); U(window_height); B(vsync); U(max_fps); F(fov);
  B(fullscreen); U(render_distance); B(fancy_graphics); B(smooth_lighting);
  B(ambient_occlusion); B(shadows); B(ray_tracing); U(max_chunks_loaded);
  U(chunk_generation_threads); U(mesh_generation_threads); B(multithreading);
  U(world_seed); B(generate_structures); B(generate_caves); B(generate_ores);
  F(master_volume); F(music_volume); F(sfx_volume); F(mouse_sensitivity);
  F(mouse_smoothing); B(invert_mouse_y); B(toggle_sprint); B(toggle_crouch);
  F(movement_speed); F(sprint_multiplier); F(crouch_multiplier);
  F(jump_force); F(fly_speed); F(air_control); F(gravity);
  F(ground_check_distance); F(reach_distance_survival);
  F(reach_distance_creative); F(controller_deadzone);
  F(controller_sensitivity); F(controller_vibration);
}

/* ---- random configs ---- */
static u32 rand_u32_field(u32 lo, u32 hi) {
  switch (below(7)) {
  case 0: return 0;
  case 1: return UINT32_MAX;
  case 2: return lo ? lo - 1 : lo;
  case 3: return hi + 1;
  case 4: return lo + below(hi - lo + 1);
  case 5: return next_u32();
  default: return below(2) ? lo : hi;
  }
}

static float from_bits(uint32_t b) {
  float f;
  memcpy(&f, &b, 4);
  return f;
}

static float rand_f32_field(float lo, float hi) {
  switch (below(12)) {
  case 0: return from_bits(0x7fc00000u);              /* NaN */
  case 1: return from_bits(0xffc00000u);              /* -NaN */
  case 2: return INFINITY;
  case 3: return -INFINITY;
  case 4: return -0.0f;
  case 5: return from_bits(1 + below(0x007fffffu));   /* subnormal */
  case 6: return lo;
  case 7: return hi;
  case 8: return lo - (float)below(1000) / 100.0f - 0.001f;
  case 9: return hi + (float)below(1000) / 100.0f + 0.001f;
  case 10: return from_bits(next_u32());
  default: return lo + (hi - lo) * ((float)below(10001) / 10000.0f);
  }
}

static bool rand_bool(void) { return below(2) != 0; }

static void rand_config(GameConfig *g) {
  memset(g, 0, sizeof *g);
  g->window_width = rand_u32_field(640, 7680);
  g->window_height = rand_u32_field(480, 4320);
  g->vsync = rand_bool();
  g->max_fps = rand_u32_field(30, 300);
  g->fov = rand_f32_field(30, 120);
  g->fullscreen = rand_bool();
  g->render_distance = rand_u32_field(2, 32);
  g->fancy_graphics = rand_bool();
  g->smooth_lighting = rand_bool();
  g->ambient_occlusion = rand_bool();
  g->shadows = rand_bool();
  g->ray_tracing = rand_bool();
  g->max_chunks_loaded = rand_u32_field(64, 4096);
  g->chunk_generation_threads = rand_u32_field(1, 16);
  g->mesh_generation_threads = rand_u32_field(1, 16);
  g->multithreading = rand_bool();
  g->world_seed = next_u32();
  g->generate_structures = rand_bool();
  g->generate_caves = rand_bool();
  g->generate_ores = rand_bool();
  g->master_volume = rand_f32_field(0, 1);
  g->music_volume = rand_f32_field(0, 1);
  g->sfx_volume = rand_f32_field(0, 1);
  g->mouse_sensitivity = rand_f32_field(0.01f, 5);
  g->mouse_smoothing = rand_f32_field(0, 1);
  g->invert_mouse_y = rand_bool();
  g->toggle_sprint = rand_bool();
  g->toggle_crouch = rand_bool();
  g->movement_speed = rand_f32_field(1, 20);
  g->sprint_multiplier = rand_f32_field(1, 3);
  g->crouch_multiplier = rand_f32_field(0.1f, 1);
  g->jump_force = rand_f32_field(1, 20);
  g->fly_speed = rand_f32_field(1, 50);
  g->air_control = rand_f32_field(0, 1);
  g->gravity = below(2) ? rand_f32_field(-50, -1) : rand_f32_field(1, 50);
  g->ground_check_distance = rand_f32_field(0.05f, 1);
  g->reach_distance_survival = rand_f32_field(3, 6);
  g->reach_distance_creative = rand_f32_field(5, 12);
  g->controller_deadzone = rand_f32_field(0, 0.5f);
  g->controller_sensitivity = rand_f32_field(0.1f, 5);
  g->controller_vibration = rand_f32_field(0, 1);
}

/* ---- random INI text ---- */
static const char *const KEYS[] = {
    "window_width", "window_height", "vsync", "max_fps", "fov", "fullscreen",
    "fancy_graphics", "smooth_lighting", "ambient_occlusion", "shadows",
    "ray_tracing", "render_distance", "max_chunks_loaded",
    "chunk_generation_threads", "mesh_generation_threads", "multithreading",
    "world_seed", "generate_structures", "generate_caves", "generate_ores",
    "master_volume", "music_volume", "sfx_volume", "mouse_sensitivity",
    "mouse_smoothing", "invert_mouse_y", "toggle_sprint", "toggle_crouch",
    "movement_speed", "sprint_multiplier", "crouch_multiplier", "jump_force",
    "fly_speed", "air_control", "gravity", "ground_check_distance",
    "reach_distance_survival", "reach_distance_creative",
    "controller_deadzone", "controller_sensitivity", "controller_vibration",
    "unknown_key", "Fov", "vsync ", ""};
#define KEY_COUNT (sizeof KEYS / sizeof KEYS[0])

static const char *const TOKENS[] = {
    "true", "false", "TRUE", "yes", "1", "0", "-1", "+7", "007", "12abc",
    "-", "+", ".", "-.", ".5", "5.", "-0", "0.0", "1e", "1e+", "2E-1x",
    "1e400", "-1e400", "1e-400", "4.9e-324", "3.4028236e38", "1.17549435e-38",
    "inf", "-INF", "Infinity", "infinit", "nan", "-nan", "NaN(123)",
    "nan(", "0x", "0x.", "0x.8p1", "0X1P-1074", "0x1.fffffep127",
    "0x1.000001p0", "0x1.0000018p0", "0x1p", "0x1p+", "0xg",
    "2147483647", "2147483648", "-2147483649", "4294967295", "4294967296",
    "99999999999999999999999", "-99999999999999999999999",
    "9223372036854775807", "9223372036854775808",
    "0.1000000000000000055511151231257827021181583404541015625",
    "100000000000000000000000000000000000000000000000000000000000000000000",
};
#define TOKEN_COUNT (sizeof TOKENS / sizeof TOKENS[0])

static size_t rand_value(char *out, size_t cap) {
  switch (below(6)) {
  case 0:
    return (size_t)snprintf(out, cap, "%s", TOKENS[below(TOKEN_COUNT)]);
  case 1:
    return (size_t)snprintf(out, cap, "%d", (int32_t)next_u32() >> below(31));
  case 2: {
    double d = ((double)next_u32() / 4294967296.0 - 0.5) * pow(10.0, (int)below(12) - 4);
    switch (below(4)) {
    case 0: return (size_t)snprintf(out, cap, "%.*f", (int)below(10), d);
    case 1: return (size_t)snprintf(out, cap, "%.*e", (int)below(20), d);
    case 2: return (size_t)snprintf(out, cap, "%a", d);
    default: return (size_t)snprintf(out, cap, "%.17g", d);
    }
  }
  case 3: {
    /* a long digit run, over the 63-byte %s width sometimes */
    size_t n = 1 + below(90);
    if (n >= cap) n = cap - 1;
    for (size_t i = 0; i < n; i++)
      out[i] = (char)(i == 3 && below(3) == 0 ? '.' : '0' + below(10));
    out[n] = 0;
    return n;
  }
  case 4: {
    size_t n = 1 + below(12);
    for (size_t i = 0; i < n; i++)
      out[i] = (char)(33 + below(94));
    out[n] = 0;
    return n;
  }
  default: {
    float f = rand_f32_field(-60, 60);
    return (size_t)snprintf(out, cap, "%.*g", (int)below(12), (double)f);
  }
  }
}

/* Writes a random INI file and returns its length. */
static size_t write_random_ini(const char *path) {
  static unsigned char buf[16384];
  size_t len = 0;
  int lines = (int)below(60);
  for (int i = 0; i < lines && len < sizeof buf - 600; i++) {
    char value[160];
    rand_value(value, sizeof value);
    const char *key = KEYS[below(KEY_COUNT)];
    const char *pad[] = {"", "", "", " ", "\t", "  \t "};
    int kind = (int)below(20);
    int n;
    if (kind == 0)
      n = snprintf((char *)buf + len, sizeof buf - len, "# %s\n", value);
    else if (kind == 1)
      n = snprintf((char *)buf + len, sizeof buf - len, "%s\n", key);
    else if (kind == 2)
      n = snprintf((char *)buf + len, sizeof buf - len, "%s=\n", key);
    else if (kind == 3)
      n = snprintf((char *)buf + len, sizeof buf - len, " %s=%s\n", key, value);
    else if (kind == 4) {
      /* a line over 255 bytes: its tail is read as the next line */
      int fill = 200 + (int)below(120);
      n = snprintf((char *)buf + len, sizeof buf - len, "%*s%s=%s\n", fill, "",
                   key, value);
    } else if (kind == 5)
      n = snprintf((char *)buf + len, sizeof buf - len, "%s=%s\r\n", key, value);
    else if (kind == 6)
      n = snprintf((char *)buf + len, sizeof buf - len, "%s==%s\n", key, value);
    else if (kind == 7) {
      n = snprintf((char *)buf + len, sizeof buf - len, "%s=%s x\n", key, value);
      if (n > 2)
        buf[len + below((uint32_t)n - 1)] = 0; /* an embedded NUL */
    } else
      n = snprintf((char *)buf + len, sizeof buf - len, "%s=%s%s%s",
                   key, pad[below(6)], value, below(10) ? "\n" : "");
    if (n > 0)
      len += (size_t)n < sizeof buf - len ? (size_t)n : 0;
  }
  FILE *f = fopen(path, "wb");
  if (!f)
    return 0;
  fwrite(buf, 1, len, f);
  fclose(f);
  return len;
}

/* ---- files ---- */
static char g_dir[512], g_path_a[600], g_path_b[600], g_missing[600],
    g_nodir[600];

static unsigned char *slurp(const char *path, size_t *len) {
  FILE *f = fopen(path, "rb");
  *len = 0;
  if (!f)
    return NULL;
  static unsigned char bufs[2][8192];
  static int which;
  unsigned char *b = bufs[which ^= 1];
  *len = fread(b, 1, sizeof bufs[0], f);
  fclose(f);
  return b;
}

static void same_file(const char *pc, const char *pr, const char *what) {
  size_t lc, lr;
  unsigned char *c = slurp(pc, &lc);
  unsigned char *r = slurp(pr, &lr);
  same_u(c != NULL, r != NULL, what);
  same_u(lc, lr, what);
  g_checks++;
  if (c && r && lc == lr && memcmp(c, r, lc) != 0) {
    mismatch(what, "(file bytes)", "(differ)");
  }
}

/* ---- one round ---- */
static char g_log_c[16384], g_log_r[16384];

static void run_round(void) {
  GameConfig c, r, src, over;
  switch (below(7)) {
  case 0:
    g_op = "set_defaults";
    rand_config(&c);
    rand_config(&r);
    c_ref_config_set_defaults(&c);
    log_take(g_log_c, sizeof g_log_c);
    config_set_defaults(&r);
    log_take(g_log_r, sizeof g_log_r);
    break;
  case 1:
    g_op = "validate";
    rand_config(&src);
    c = src;
    r = src;
    c_ref_config_validate(&c);
    log_take(g_log_c, sizeof g_log_c);
    config_validate(&r);
    log_take(g_log_r, sizeof g_log_r);
    break;
  case 2:
    g_op = "merge";
    rand_config(&src);
    rand_config(&over);
    c = src;
    r = src;
    c_ref_config_merge(&c, &over);
    log_take(g_log_c, sizeof g_log_c);
    config_merge(&r, &over);
    log_take(g_log_r, sizeof g_log_r);
    c_ref_config_merge(NULL, &over);
    config_merge(NULL, &over);
    c_ref_config_merge(&c, NULL);
    config_merge(&r, NULL);
    break;
  case 3:
    g_op = "save";
    rand_config(&src);
    remove(g_path_a);
    remove(g_path_b);
    c_ref_config_save(&src, g_path_a);
    config_save(&src, g_path_b);
    same_file(g_path_a, g_path_b, "saved file");
    c_ref_config_save(&src, g_nodir);
    config_save(&src, g_nodir);
    {
      size_t n;
      same_u(slurp(g_nodir, &n) != NULL, 0, "save into a missing directory");
    }
    /* each side loads the other's file */
    c_ref_config_load(&c, g_path_b);
    log_take(g_log_c, sizeof g_log_c);
    config_load(&r, g_path_a);
    log_take(g_log_r, sizeof g_log_r);
    break;
  case 4:
  case 5:
    g_op = "load";
    write_random_ini(g_path_a);
    rand_config(&c);
    rand_config(&r);
    c_ref_config_load(&c, g_path_a);
    log_take(g_log_c, sizeof g_log_c);
    config_load(&r, g_path_a);
    log_take(g_log_r, sizeof g_log_r);
    break;
  default: {
    g_op = "reload_if_modified";
    write_random_ini(g_path_a);
    struct stat st;
    u64 mt = stat(g_path_a, &st) == 0 ? (u64)st.st_mtime : 0;
    u64 stamps[] = {0, mt - 1, mt, mt + 1, UINT64_MAX};
    u64 sc = stamps[below(5)], sr = sc;
    const char *path = below(6) ? g_path_a : g_missing;
    rand_config(&c);
    r = c;
    bool bc = c_ref_config_reload_if_modified(&c, path, &sc);
    log_take(g_log_c, sizeof g_log_c);
    bool br = config_reload_if_modified(&r, path, &sr);
    log_take(g_log_r, sizeof g_log_r);
    same_u(bc, br, "reload result");
    same_u(sc, sr, "reload stamp");
    same_u(c_ref_config_reload_if_modified(NULL, path, &sc),
           config_reload_if_modified(NULL, path, &sr), "reload NULL config");
    same_u(c_ref_config_reload_if_modified(&c, NULL, &sc),
           config_reload_if_modified(&r, NULL, &sr), "reload NULL path");
    same_u(c_ref_config_reload_if_modified(&c, path, NULL),
           config_reload_if_modified(&r, path, NULL), "reload NULL stamp");
    break;
  }
  }
  same_config(&c, &r);
  same_s(g_log_c, g_log_r, "logged warnings");
}

int main(void) {
  const char *tmp = getenv("TMPDIR");
  if (!tmp || !*tmp)
    tmp = getenv("TEMP");
  if (!tmp || !*tmp)
    tmp = "/tmp";
  snprintf(g_dir, sizeof g_dir, "%s/config_parity_%d", tmp, (int)getpid());
  mkdir_dir(g_dir);
  snprintf(g_path_a, sizeof g_path_a, "%s/a.cfg", g_dir);
  snprintf(g_path_b, sizeof g_path_b, "%s/b.cfg", g_dir);
  snprintf(g_missing, sizeof g_missing, "%s/missing.cfg", g_dir);
  snprintf(g_nodir, sizeof g_nodir, "%s/no/such/dir.cfg", g_dir);

  for (g_seed = 0; g_seed < SEEDS; g_seed++) {
    g_rng = 0x9E3779B97F4A7C15ull ^ ((uint64_t)g_seed * 0xD1B54A32D192ED03ull);
    if (!g_rng)
      g_rng = 1;
    for (g_round = 0; g_round < ROUNDS; g_round++)
      run_round();
  }
  remove(g_path_a);
  remove(g_path_b);
  rmdir(g_dir);

  printf("config parity: %d seeds x %d rounds, %lu checks, %lu mismatches\n",
         SEEDS, ROUNDS, g_checks, g_mismatches);
  if (g_mismatches && !PARITY_REPORT_ONLY) {
    printf("FAIL\n");
    return 1;
  }
  printf("PASS\n");
  return 0;
}
