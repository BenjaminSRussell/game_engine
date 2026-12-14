/*
 * hot_reload_parity_test.c
 *
 * Runs the original hot-reload system (src/engine/core/hot_reload.c, built
 * with its exported names renamed to c_ref_*) and the Rust port
 * (rust/engine_core_hot_reload) on the same seeded operation sequences and
 * compares what each side does, operation by operation.
 *
 * Both sides call the same operating-system functions, which this driver
 * defines itself, so both see identical scripted results and every call is
 * recorded:
 *   - stat: a scripted table of paths, each with an mtime (including 0 and
 *     negative values) and a success flag; unknown and NULL paths fail;
 *   - dlopen: succeeds for paths marked loadable, handing out deterministic
 *     fake handles; dlerror returns a numbered message; dlclose, dlsym and
 *     usleep are recorded (dlsym returns a value derived from its inputs);
 *   - unified_logger_log: level, category, C function name (any c_ref_
 *     prefix removed) and the fully formatted message.
 * The scripted world (mtimes, flags, handle and dlerror counters) is copied
 * before each operation, the C side runs, the world is put back, the Rust
 * side runs, and the event streams, return values, resulting worlds and the
 * fields of every module the operation touched (name and path text, handle,
 * last_modified) are compared. The maps are the engine_core_hashmap ones on
 * both sides.
 *
 * Each seed starts with a random init and ends with shutdown; before the
 * seeds, a short phase calls everything with no init at all (NULL maps).
 *
 * Not generated, because C is undefined there (see the crate docs):
 *   - hot_reload_save_state on a path already saved, and
 *     hot_reload_restore_state on a saved path (C reads past the map's 8-byte
 *     value block); restores here are always misses or NULL paths;
 *   - register/save/restore after shutdown and before the next init (C uses
 *     the destroyed maps);
 *   - NULL names for register and NULL paths for save (C strdup(NULL));
 *   - names of 8 or more characters (the map stores the first 8 bytes of the
 *     text as the key, so later compares read past it). Every name lives in a
 *     zero-padded 16-byte buffer, so the 8-byte key copy stays in bounds.
 */

#include "core/hot_reload.h"
#include "core/logging/unified_logger.h"

#include <dlfcn.h>
#include <errno.h>
#include <stdarg.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <time.h>
#include <unistd.h>

#ifndef PARITY_REPORT_ONLY
#define PARITY_REPORT_ONLY 0
#endif

#define SEEDS 400
#define OPS 160
#define EVBUF 8192
#define NPATHS 6
#define NNAMES 8
#define MAXMODS 512

/* ---- the C reference (renamed) and the Rust exports the header lacks ---- */
bool c_ref_hot_reload_init(HotReloadConfig config);
void c_ref_hot_reload_shutdown(void);
void c_ref_hot_reload_update(void);
HotReloadModule *c_ref_hot_reload_register_module(const char *, const char *);
bool c_ref_hot_reload_check_module(HotReloadModule *);
void *c_ref_hot_reload_get_symbol(HotReloadModule *, const char *);
bool c_ref_hot_reload_save_state(const char *, void *, size_t);
bool c_ref_hot_reload_restore_state(const char *, void *, size_t);

HotReloadModule *hot_reload_register_module(const char *, const char *);
bool hot_reload_check_module(HotReloadModule *);
void *hot_reload_get_symbol(HotReloadModule *, const char *);

typedef struct {
  bool (*init)(HotReloadConfig);
  void (*shutdown)(void);
  void (*update)(void);
  HotReloadModule *(*reg)(const char *, const char *);
  bool (*check)(HotReloadModule *);
  void *(*sym)(HotReloadModule *, const char *);
  bool (*save)(const char *, void *, size_t);
  bool (*restore)(const char *, void *, size_t);
} Api;

static const Api APIS[2] = {
    {c_ref_hot_reload_init, c_ref_hot_reload_shutdown, c_ref_hot_reload_update,
     c_ref_hot_reload_register_module, c_ref_hot_reload_check_module,
     c_ref_hot_reload_get_symbol, c_ref_hot_reload_save_state,
     c_ref_hot_reload_restore_state},
    {hot_reload_init, hot_reload_shutdown, hot_reload_update,
     hot_reload_register_module, hot_reload_check_module, hot_reload_get_symbol,
     hot_reload_save_state, hot_reload_restore_state}};

/* The C file's private module layout. */
typedef struct {
  char *name;
  char *path;
  void *handle;
  time_t last_modified;
} ModView;

/* ---- deterministic RNG ---- */
static uint64_t rng_next(uint64_t *s) {
  uint64_t x = *s += 0x9E3779B97F4A7C15ull;
  x = (x ^ (x >> 30)) * 0xBF58476D1CE4E5B9ull;
  x = (x ^ (x >> 27)) * 0x94D049BB133111EBull;
  return x ^ (x >> 31);
}
static uint32_t rng_below(uint64_t *s, uint32_t n) {
  return (uint32_t)(rng_next(s) % n);
}

/* ---- scripted world ---- */
static const char *const PATHS[NPATHS] = {
    "lib/a.so", "lib/b.so", "lib/c.so", "x.dylib", "", "/abs/path/libgame.so"};

typedef struct {
  time_t mtime[NPATHS];
  int stat_ok[NPATHS];
  int loadable[NPATHS];
  unsigned handles;
  unsigned errors;
} World;

static World g_world;
static char g_ev[EVBUF];
static size_t g_evlen;
static char g_dlerror[64];

static void ev(const char *fmt, ...) {
  va_list ap;
  va_start(ap, fmt);
  if (g_evlen < EVBUF) {
    int n = vsnprintf(g_ev + g_evlen, EVBUF - g_evlen, fmt, ap);
    if (n > 0)
      g_evlen += (size_t)n < EVBUF - g_evlen ? (size_t)n : EVBUF - g_evlen;
  }
  va_end(ap);
}

static int path_index(const char *p) {
  if (!p)
    return -1;
  for (int i = 0; i < NPATHS; i++)
    if (strcmp(p, PATHS[i]) == 0)
      return i;
  return -1;
}

int stat(const char *restrict path, struct stat *restrict buf) {
  int i = path_index(path);
  if (i < 0 || !g_world.stat_ok[i]) {
    ev("stat(%s)=-1;", path ? path : "NULL");
    errno = ENOENT;
    return -1;
  }
  memset(buf, 0, sizeof *buf);
  buf->st_mtime = g_world.mtime[i];
  ev("stat(%s)=%lld;", path, (long long)g_world.mtime[i]);
  return 0;
}

#ifdef _WIN32
/* mingw: the C reference's stat() is stat64i32 (the definition above); the
   Rust libc crate calls _stat64, with its own struct. Same script, same
   event text. */
int _stat64(const char *path, struct _stat64 *buf) {
  int i = path_index(path);
  if (i < 0 || !g_world.stat_ok[i]) {
    ev("stat(%s)=-1;", path ? path : "NULL");
    errno = ENOENT;
    return -1;
  }
  memset(buf, 0, sizeof *buf);
  buf->st_mtime = g_world.mtime[i];
  ev("stat(%s)=%lld;", path, (long long)g_world.mtime[i]);
  return 0;
}
#endif

void *dlopen(const char *file, int mode) {
  int i = path_index(file);
  ev("dlopen(%s,%d)", file ? file : "NULL", mode);
  if (i < 0 || !g_world.loadable[i]) {
    ev("=NULL;");
    return NULL;
  }
  g_world.handles++;
  uintptr_t h = 0x100000u + (uintptr_t)g_world.handles * 0x100u;
  ev("=%#llx;", (unsigned long long)h);
  return (void *)h;
}

char *dlerror(void) {
  g_world.errors++;
  snprintf(g_dlerror, sizeof g_dlerror, "stub dlerror %u", g_world.errors);
  ev("dlerror;");
  return g_dlerror;
}

int dlclose(void *handle) {
  ev("dlclose(%#llx);", (unsigned long long)(uintptr_t)handle);
  return 0;
}

void *dlsym(void *restrict handle, const char *restrict name) {
  uint32_t h = 2166136261u;
  for (const char *p = name; p && *p; p++)
    h = (h ^ (unsigned char)*p) * 16777619u;
  ev("dlsym(%#llx,%s);", (unsigned long long)(uintptr_t)handle, name ? name : "NULL");
  return (void *)((uintptr_t)handle + (h & 0xff0u));
}

int usleep(useconds_t usec) {
  ev("usleep(%u);", (unsigned)usec);
  return 0;
}

void unified_logger_log(LogLevel level, LogCategory category, const char *file,
                        int line, const char *function, const char *format,
                        ...) {
  char msg[512];
  va_list ap;
  (void)file;
  (void)line;
  va_start(ap, format);
  vsnprintf(msg, sizeof msg, format, ap);
  va_end(ap);
  if (function && strncmp(function, "c_ref_", 6) == 0)
    function += 6;
  ev("log(%d,%d,%s,%s);", (int)level, (int)category,
     function ? function : "NULL", msg);
}

/* ---- per-side state ---- */
static char NAMES[NNAMES][16] = {"a",  "mod", "render", "physics",
                                 "ui", "",    "zz",     "mod"};
static const char *const SYMS[] = {"init", "update_game", "", "x"};

static HotReloadModule *g_mods[2][MAXMODS];
static int g_nmods;  /* identical on both sides (checked) */
static int g_inited; /* 0 never, 1 initialized, 2 shut down */
static int g_saved[NNAMES];

static long g_ops, g_checks, g_mismatch;
/* Coverage: operations and non-zero C returns per kind, and stub events. */
static long g_kind_ops[8], g_kind_hits[8], g_logs, g_reloads, g_events;
static uint64_t g_seed;
static int g_op;

static void fail(const char *what, const char *c, const char *r) {
  g_mismatch++;
  if (g_mismatch <= 20)
    fprintf(stderr, "MISMATCH seed %llu op %d %s\n  C:    %s\n  Rust: %s\n",
            (unsigned long long)g_seed, g_op, what, c, r);
}

static void check_str(const char *what, const char *c, const char *r) {
  g_checks++;
  if (strcmp(c, r) != 0)
    fail(what, c, r);
}

static void check_i(const char *what, long long c, long long r) {
  char a[32], b[32];
  g_checks++;
  if (c != r) {
    snprintf(a, sizeof a, "%lld", c);
    snprintf(b, sizeof b, "%lld", r);
    fail(what, a, b);
  }
}

static void view(char *out, size_t n, HotReloadModule *m) {
  if (!m) {
    snprintf(out, n, "NULL");
    return;
  }
  ModView *v = (ModView *)m;
  snprintf(out, n, "name=%s path=%s handle=%#llx mtime=%lld",
           v->name ? v->name : "NULL", v->path ? v->path : "NULL",
           (unsigned long long)(uintptr_t)v->handle, (long long)v->last_modified);
}

static void check_module(int k) {
  char a[256], b[256];
  view(a, sizeof a, g_mods[0][k]);
  view(b, sizeof b, g_mods[1][k]);
  check_str("module fields", a, b);
}

/* One operation's arguments, chosen once and replayed on both sides. */
typedef struct {
  int kind;
  HotReloadConfig cfg;
  int name, path, mod, sym;
  unsigned char data[64];
  size_t size;
  bool null_data, null_key;
} Op;

typedef struct {
  long long ret;
  char ev[EVBUF];
  World world;
} Outcome;

static const char *path_arg(int p) {
  if (p == NPATHS)
    return NULL;
  if (p == NPATHS + 1)
    return "missing.so";
  return PATHS[p];
}

static void run_side(int side, const Op *op, Outcome *out) {
  const Api *api = &APIS[side];
  unsigned char buf[64];
  g_evlen = 0;
  g_ev[0] = 0;
  out->ret = 0;
  switch (op->kind) {
  case 0:
    out->ret = api->init(op->cfg);
    break;
  case 1:
    api->shutdown();
    break;
  case 2:
    api->update();
    break;
  case 3: {
    HotReloadModule *m = api->reg(NAMES[op->name], path_arg(op->path));
    out->ret = m != NULL;
    if (m)
      g_mods[side][g_nmods] = m;
    break;
  }
  case 4:
    out->ret = api->check(op->mod < 0 ? NULL : g_mods[side][op->mod]);
    break;
  case 5:
    out->ret = (long long)(uintptr_t)api->sym(
        op->mod < 0 ? NULL : g_mods[side][op->mod], SYMS[op->sym]);
    break;
  case 6:
    out->ret = api->save(NAMES[op->name],
                         op->null_data ? NULL : (void *)op->data, op->size);
    break;
  case 7:
    memset(buf, 0xA5, sizeof buf);
    out->ret = api->restore(op->null_key ? NULL : NAMES[op->name],
                            op->null_data ? NULL : buf, op->size);
    /* A miss must leave the buffer alone. */
    for (size_t i = 0; i < sizeof buf; i++)
      if (buf[i] != 0xA5)
        out->ret += 1000;
    break;
  }
  memcpy(out->ev, g_ev, g_evlen + 1);
  out->world = g_world;
}

static Outcome g_out[2];

static void run_op(const Op *op) {
  World before = g_world;
  char what[64];
  g_ops++;
  run_side(0, op, &g_out[0]);
  g_world = before;
  run_side(1, op, &g_out[1]);
  g_kind_ops[op->kind]++;
  g_kind_hits[op->kind] += g_out[0].ret != 0;
  for (const char *p = g_out[0].ev; (p = strchr(p, ';')); p++)
    g_events++;
  for (const char *p = g_out[0].ev; (p = strstr(p, "log(")); p++)
    g_logs++;
  for (const char *p = g_out[0].ev; (p = strstr(p, "usleep(")); p++)
    g_reloads++;
  snprintf(what, sizeof what, "op kind %d events", op->kind);
  check_str(what, g_out[0].ev, g_out[1].ev);
  snprintf(what, sizeof what, "op kind %d return", op->kind);
  check_i(what, g_out[0].ret, g_out[1].ret);
  g_checks++;
  if (memcmp(&g_out[0].world, &g_out[1].world, sizeof(World)) != 0)
    fail("world after op", "(C world)", "(Rust world)");
  if (op->kind == 3 && g_out[0].ret && g_out[1].ret && g_nmods < MAXMODS) {
    check_module(g_nmods);
    g_nmods++;
  }
  if (op->kind == 4 && op->mod >= 0)
    check_module(op->mod);
}

static void world_init(uint64_t *s) {
  for (int i = 0; i < NPATHS; i++) {
    g_world.mtime[i] = (time_t)rng_below(s, 1000) - 100;
    g_world.stat_ok[i] = rng_below(s, 5) != 0;
    g_world.loadable[i] = rng_below(s, 4) != 0;
  }
}

static void random_op(uint64_t *s, Op *op) {
  memset(op, 0, sizeof *op);
  op->mod = -1;
  uint32_t r = rng_below(s, 100);
  if (r < 4)
    op->kind = 0;
  else if (r < 7)
    op->kind = 1;
  else if (r < 10)
    op->kind = 2;
  else if (r < 30)
    op->kind = 3;
  else if (r < 50)
    op->kind = 4;
  else if (r < 58)
    op->kind = 5;
  else if (r < 66)
    op->kind = 6;
  else if (r < 74)
    op->kind = 7;
  else
    op->kind = 8 + (int)rng_below(s, 3);

  op->cfg.enable_code_hot_reload = rng_below(s, 2);
  op->cfg.enable_asset_hot_reload = rng_below(s, 2);
  op->cfg.watch_path = rng_below(s, 2) ? "assets" : NULL;
  op->name = (int)rng_below(s, NNAMES);
  op->path = (int)rng_below(s, NPATHS + 2);
  if (g_nmods > 0 && rng_below(s, 8) != 0)
    op->mod = (int)rng_below(s, (uint32_t)g_nmods);
  op->sym = (int)rng_below(s, 4);
  op->size = rng_below(s, 65);
  for (size_t i = 0; i < sizeof op->data; i++)
    op->data[i] = (unsigned char)rng_next(s);
  op->null_data = rng_below(s, 6) == 0;
  op->null_key = rng_below(s, 6) == 0;
}

/* Applies a generated operation, skipping what is undefined in C. */
static void step(uint64_t *s, Op *op) {
  int p = (int)rng_below(s, NPATHS);
  switch (op->kind) {
  case 0:
    run_op(op);
    if (g_inited != 1)
      memset(g_saved, 0, sizeof g_saved);
    g_inited = 1;
    return;
  case 1:
    run_op(op);
    if (g_inited == 1)
      g_inited = 2;
    return;
  case 3:
    if (g_inited == 2)
      return;
    run_op(op);
    return;
  case 6:
    if (g_inited == 2 || g_saved[op->name])
      return;
    if (op->null_data)
      op->size = 0;
    run_op(op);
    if (g_inited == 1) {
      /* NAMES[1] and NAMES[7] hold the same text. */
      for (int i = 0; i < NNAMES; i++)
        if (strcmp(NAMES[i], NAMES[op->name]) == 0)
          g_saved[i] = 1;
    }
    return;
  case 7:
    if (g_inited == 2 || (!op->null_key && g_saved[op->name]))
      return;
    run_op(op);
    return;
  case 8: {
    uint32_t how = rng_below(s, 5);
    time_t t = g_world.mtime[p];
    g_world.mtime[p] = how == 0   ? t + 1
                       : how == 1 ? t - 1
                       : how == 2 ? 0
                       : how == 3 ? (time_t)rng_below(s, 2000000000u)
                                  : -(time_t)rng_below(s, 1000);
    return;
  }
  case 9:
    g_world.stat_ok[p] ^= 1;
    return;
  case 10:
    g_world.loadable[p] ^= 1;
    return;
  default:
    run_op(op);
    return;
  }
}

int main(void) {
  Op op;
  uint64_t s = 12345;

  /* Phase 0: no init yet, so both maps are NULL. */
  g_seed = 0;
  world_init(&s);
  for (g_op = 0; g_op < 200; g_op++) {
    random_op(&s, &op);
    if (op.kind == 0 || op.kind == 1)
      op.kind = 2;
    step(&s, &op);
  }

  for (g_seed = 1; g_seed <= SEEDS; g_seed++) {
    s = g_seed * 0x2545F4914F6CDD1Dull;
    world_init(&s);
    random_op(&s, &op);
    op.kind = 0;
    g_op = 0;
    step(&s, &op);
    for (g_op = 1; g_op < OPS; g_op++) {
      random_op(&s, &op);
      step(&s, &op);
    }
    op.kind = 1;
    step(&s, &op);
    /* Modules stay valid after shutdown (both sides leak them, as C);
       drop them from the pool so the pool stays small. */
    g_nmods = 0;
  }

  static const char *const KINDS[8] = {"init",     "shutdown", "update",
                                       "register", "check",    "get_symbol",
                                       "save",     "restore"};
  for (int k = 0; k < 8; k++)
    printf("  %-10s %6ld ops, %6ld non-zero C returns\n", KINDS[k],
           g_kind_ops[k], g_kind_hits[k]);
  printf("  %ld stub events, %ld log lines, %ld reload attempts\n", g_events,
         g_logs, g_reloads);
  printf("hot_reload parity: %ld operations, %ld checks, %ld mismatches\n",
         g_ops, g_checks, g_mismatch);
  if (g_mismatch && !PARITY_REPORT_ONLY)
    return 1;
  return 0;
}
