/*
 * script_system_parity_test.c
 *
 * Runs the original script system (src/engine/scripting/script_system.c,
 * built with its exported names renamed to c_ref_*) and the Rust port
 * (rust/engine_scripting_script_system) on the same operation sequences and
 * compares what each does to the outside, operation by operation:
 *   - every return value (Init, RunString, RegisterCommand, GetVar bits);
 *   - every byte written to stdout (help, print, get), captured at the file
 *     descriptor so C's printf and Rust's puts land in the same place;
 *   - every unified_logger_log call (level, category, function with any
 *     c_ref_ prefix removed, format and formatted message);
 *   - every registered-command callback (which one, its argument string and
 *     how many stdout bytes came before it), including callbacks that
 *     re-enter the system (SetVar, RunString, RegisterCommand, Init);
 *   - whether ScriptSystem.state is NULL afterwards;
 *   - after every operation, GetVar of every pooled name (the variable
 *     table), and every 8th operation `help` (the command table).
 *
 * The two sides keep separate globals, so each operation runs on the C side,
 * then on the Rust side, and the two streams are compared.
 *
 * Phase 1 runs every entry of a float corpus through `set` and `get` (glibc
 * %f and %g edge cases). Phase 2 runs seeded random sequences: lines built
 * from command words (built-in, registered, unknown, 63/64/70-byte and
 * mixed-case words), C-locale whitespace (including \v, \f, \r), names,
 * floats, high bytes and long tokens; registrations up to and past 128,
 * variables up to and past 256 (70-byte names never match their own
 * entry), NULL systems and NULL lines.
 *
 * Not exercised because C crashes on them: NULL name/desc to
 * RegisterCommand, NULL name to SetVar/GetVar, and running a command
 * registered with a NULL function.
 *
 * Inputs whose C output depends on the C library (the C file uses sscanf
 * and printf) are run only where the reference is glibc; elsewhere they are
 * counted as skipped. See GLIBC_ONLY below.
 */

#define _POSIX_C_SOURCE 200809L

#include "core/logging/unified_logger.h"
#include "scripting/script_system.h"

#include <fcntl.h>
#include <stdarg.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifdef _WIN32
#include <io.h>
#include <process.h>
#define cap_open _open
#define cap_dup _dup
#define cap_dup2 _dup2
#define cap_lseek _lseek
#define cap_read _read
#define cap_close _close
#define cap_truncate(fd) _chsize(fd, 0)
#define cap_getpid _getpid
#define CAP_FLAGS (_O_RDWR | _O_CREAT | _O_TRUNC | _O_APPEND | _O_BINARY)
#else
#include <unistd.h>
#define cap_open open
#define cap_dup dup
#define cap_dup2 dup2
#define cap_lseek lseek
#define cap_read read
#define cap_close close
#define cap_truncate(fd) ftruncate(fd, 0)
#define cap_getpid getpid
#define CAP_FLAGS (O_RDWR | O_CREAT | O_TRUNC | O_APPEND)
#endif

#ifndef PARITY_REPORT_ONLY
#define PARITY_REPORT_ONLY 0
#endif

#if defined(__GLIBC__)
#define REF_IS_GLIBC 1
#else
#define REF_IS_GLIBC 0
#endif

#define SEEDS 160
#define OPS 300
#define MAX_EVENTS 8192
#define FNV_BASIS 1469598103934665603ull
#define FNV_PRIME 1099511628211ull

typedef void (*CommandFunc)(const char *args);

/* ---- the C reference (renamed) and the port ---- */
bool c_ref_ScriptSystem_Init(ScriptSystem *system);
void c_ref_ScriptSystem_Shutdown(ScriptSystem *system);
void c_ref_ScriptSystem_Update(ScriptSystem *system, float deltaTime);
bool c_ref_ScriptSystem_RunString(ScriptSystem *system, const char *script);
bool c_ref_ScriptSystem_RegisterCommand(const char *name, CommandFunc func, const char *desc);
float c_ref_ScriptSystem_GetVar(const char *name, float default_val);
void c_ref_ScriptSystem_SetVar(const char *name, float value);

bool ScriptSystem_RegisterCommand(const char *name, CommandFunc func, const char *desc);
float ScriptSystem_GetVar(const char *name, float default_val);
void ScriptSystem_SetVar(const char *name, float value);

typedef struct {
  const char *label;
  bool (*init)(ScriptSystem *);
  void (*shutdown)(ScriptSystem *);
  void (*update)(ScriptSystem *, float);
  bool (*run)(ScriptSystem *, const char *);
  bool (*reg)(const char *, CommandFunc, const char *);
  float (*get)(const char *, float);
  void (*set)(const char *, float);
} Api;

static const Api API_C = {"C",
                          c_ref_ScriptSystem_Init,
                          c_ref_ScriptSystem_Shutdown,
                          c_ref_ScriptSystem_Update,
                          c_ref_ScriptSystem_RunString,
                          c_ref_ScriptSystem_RegisterCommand,
                          c_ref_ScriptSystem_GetVar,
                          c_ref_ScriptSystem_SetVar};
static const Api API_RS = {"Rust",
                           ScriptSystem_Init,
                           ScriptSystem_Shutdown,
                           ScriptSystem_Update,
                           ScriptSystem_RunString,
                           ScriptSystem_RegisterCommand,
                           ScriptSystem_GetVar,
                           ScriptSystem_SetVar};

static const Api *g_api;
static ScriptSystem g_sys[2];
static ScriptSystem *g_cur_sys;

/* ---- event streams ---- */
typedef struct {
  uint64_t hash;
  char desc[120];
} ParityEvent;

typedef struct {
  ParityEvent ev[MAX_EVENTS];
  int n;
  int overflow;
} Stream;

static Stream g_streams[2];
static Stream *g_cur;

static unsigned long long g_n_ret, g_n_out_bytes, g_n_out, g_n_log, g_n_cb, g_n_var, g_n_help;

static uint64_t fnv(uint64_t h, const void *data, size_t len) {
  const unsigned char *p = (const unsigned char *)data;
  for (size_t i = 0; i < len; i++) {
    h ^= p[i];
    h *= FNV_PRIME;
  }
  return h;
}

static uint64_t fnv_str(uint64_t h, const char *s) {
  size_t len = s ? strlen(s) : 0;
  h = fnv(h, &len, sizeof len);
  return s ? fnv(h, s, len) : fnv(h, "\x01NULL", 5);
}

static void emit(uint64_t hash, const char *fmt, ...) {
  if (g_cur->n >= MAX_EVENTS) {
    g_cur->overflow = 1;
    return;
  }
  ParityEvent *e = &g_cur->ev[g_cur->n++];
  e->hash = hash;
  va_list ap;
  va_start(ap, fmt);
  vsnprintf(e->desc, sizeof e->desc, fmt, ap);
  va_end(ap);
}

static void emit_ret(const char *what, uint64_t value) {
  uint64_t h = fnv(FNV_BASIS, "ret", 3);
  h = fnv_str(h, what);
  h = fnv(h, &value, sizeof value);
  emit(h, "%s -> %llx", what, (unsigned long long)value);
  g_n_ret++;
}

static uint32_t fbits(float f) {
  uint32_t b;
  memcpy(&b, &f, sizeof b);
  return b;
}

static float bits_f(uint32_t b) {
  float f;
  memcpy(&f, &b, sizeof f);
  return f;
}

/* ---- stdout capture ---- */
static int g_cap_fd = -1;
static int g_saved_stdout = -1;
static char g_cap_path[512];

static void capture_start(void) {
  const char *dir = getenv("TMPDIR");
  if (!dir || !*dir)
    dir = getenv("TEMP");
  if (!dir || !*dir)
    dir = ".";
  snprintf(g_cap_path, sizeof g_cap_path, "%s/script_system_parity_%d.out", dir, (int)cap_getpid());
  fflush(stdout);
  g_cap_fd = cap_open(g_cap_path, CAP_FLAGS, 0600);
  if (g_cap_fd < 0) {
    fprintf(stderr, "cannot open capture file %s\n", g_cap_path);
    exit(2);
  }
  g_saved_stdout = cap_dup(1);
  cap_dup2(g_cap_fd, 1);
}

static void capture_stop(void) {
  fflush(stdout);
  cap_dup2(g_saved_stdout, 1);
  cap_close(g_saved_stdout);
  cap_close(g_cap_fd);
  remove(g_cap_path);
}

/* Empties the capture file. */
static void capture_reset(void) {
  fflush(stdout);
  cap_truncate(1);
  cap_lseek(1, 0, SEEK_SET);
}

/* Bytes written so far since the last reset. */
static long capture_size(void) {
  fflush(stdout);
  return (long)cap_lseek(1, 0, SEEK_END);
}

/* Hashes everything written since the last reset into one event. */
static void emit_output(void) {
  long size = capture_size();
  cap_lseek(1, 0, SEEK_SET);
  uint64_t h = fnv(FNV_BASIS, "out", 3);
  h = fnv(h, &size, sizeof size);
  char head[64] = {0};
  char buf[65536];
  long done = 0;
  while (done < size) {
    long want = size - done < (long)sizeof buf ? size - done : (long)sizeof buf;
    int got = cap_read(1, buf, (unsigned)want);
    if (got <= 0)
      break;
    if (done < (long)sizeof head - 1) {
      long n = got < (long)sizeof head - 1 - done ? got : (long)sizeof head - 1 - done;
      memcpy(head + done, buf, (size_t)n);
    }
    h = fnv(h, buf, (size_t)got);
    done += got;
  }
  for (char *p = head; *p; p++) {
    if (*p == '\n' || *p == '\r')
      *p = '|';
  }
  emit(h, "stdout %ld bytes: %.50s", size, head);
  g_n_out++;
  g_n_out_bytes += (unsigned long long)size;
}

/* ---- the logger, shared by both sides ---- */
void unified_logger_log(LogLevel level, LogCategory category, const char *file, int line,
                        const char *function, const char *format, ...) {
  (void)file;
  (void)line;
  va_list ap;
  va_start(ap, format);
  char msg[512];
  vsnprintf(msg, sizeof msg, format, ap);
  va_end(ap);
  const char *fn = function ? function : "";
  if (strncmp(fn, "c_ref_", 6) == 0)
    fn += 6;
  uint64_t h = fnv(FNV_BASIS, "log", 3);
  h = fnv(h, &level, sizeof level);
  h = fnv(h, &category, sizeof category);
  h = fnv_str(h, fn);
  h = fnv_str(h, format);
  h = fnv_str(h, msg);
  emit(h, "log lvl=%d cat=%d fn=%s msg=%.50s", (int)level, (int)category, fn, msg);
  g_n_log++;
}

/* ---- command callbacks, shared by both sides ---- */
static int g_depth;

static void record_cb(const char *which, const char *args) {
  long at = capture_size();
  uint64_t h = fnv(FNV_BASIS, "cb", 2);
  h = fnv_str(h, which);
  h = fnv_str(h, args);
  h = fnv(h, &at, sizeof at);
  emit(h, "cb %s at=%ld args=%.40s", which, at, args ? args : "(null)");
  g_n_cb++;
}

static void cb_a(const char *args) { record_cb("a", args); }
static void cb_b(const char *args) { record_cb("b", args); }

/* Re-enters: variables, a nested line, a registration. */
static void cb_reenter(const char *args) {
  record_cb("reenter", args);
  if (g_depth >= 2)
    return;
  g_depth++;
  g_api->set("reent", (float)strlen(args));
  emit_ret("reenter.run", g_api->run(g_cur_sys, args));
  emit_ret("reenter.reg", g_api->reg("reent_cmd", cb_a, "added while running"));
  emit_ret("reenter.get", fbits(g_api->get("reent", -3.0f)));
  g_depth--;
}

/* Re-enters Init (the table is rebuilt while a command runs), then runs. */
static void cb_reinit(const char *args) {
  record_cb("reinit", args);
  if (g_depth >= 2)
    return;
  g_depth++;
  emit_ret("reinit.init", g_api->init(g_cur_sys));
  emit_ret("reinit.run", g_api->run(g_cur_sys, args));
  g_depth--;
}

static const CommandFunc CALLBACKS[] = {cb_a, cb_b, cb_reenter, cb_reinit};

/* ---- inputs ---- */
static uint64_t g_rng;

static uint32_t rnd(void) {
  g_rng ^= g_rng << 13;
  g_rng ^= g_rng >> 7;
  g_rng ^= g_rng << 17;
  return (uint32_t)(g_rng >> 11);
}

static uint32_t below(uint32_t n) { return rnd() % n; }

/* Float spellings. The first group is decided by the C standard; the second
 * depends on how the C library's sscanf / printf treat edge cases (glibc
 * 2.39+ fails "1e", "0x.", "0x1p", "nan(" and "infinite" outright and puts a
 * nan(n-char-sequence) into the payload; the Windows CRT
 * prints the default NaN as "-nan(ind)", and its sscanf reads "nan" as
 * 0x7fffffff where glibc gives 0x7fc00000). */
static const char *const FLOATS_STD[] = {
    "0", "1", "-1", "2.5", "4", "-0", "+7", "0.1", "123456", "1234565", "1234575", "999999.5",
    "1e6", "1E6", "0.0001", "0.00001", "1e-5", "3.4028235e38", "3.4028236e38", "1e39", "1e-45",
    "1.4e-45", "7e-46", "1e-50", "1.17549435e-38", ".5", "-.25", "5.", "1.2.3", "0012.50",
    "123456789012345678901234567890", "0.000000000000000000000000000000000000000001", "1e+10",
    "1e-10", "-1.5e-7", "6.02214076e23", "65504", "16777217", "33554435", "0.3333333333",
    "inf", "INF", "-inf", "infinity", "-Infinity", "abc", "-", "+", ".", "e5",
    "-x", "0x1.8p3", "0X1P-1", "0x1p-149", "0x1.fffffep127", "0x10", "0x.8", "0x1p+4",
    "0x1.000001p0", "0x1.000003p0", "0x3p-150"};
static const char *const FLOATS_LIBC[] = {
    "1e", "1e+", "1e-", "100ergs", "0x", "0xg", "0xp1", "0x.", "-0x.", "0x1p", "0x1.ffffffp127",
    "0x1p-150", "0x1.8p-150", "infinite", "infi", "infx", "in", "na", "nan", "NAN", "nan(1)", "nan(", "-nan",
    "+-1", "--1", "1e5e5", "1.5e+-3", "0e", "0x1e", "0x1ep3", "0x1.p", "0x1.0000010000000000000001p0",
    "nan()", "nan(1", "-nan(1)", "nan(0x1f)", "nan(010)", "nan(08)", "nan(abc)", "nan(1-2)",
    "nan(99999999999999999999999)", "0x1.p1", "1e-x", "0x1p+", "1.000000059604644775390625", "1.00000005960464477539062500000001", "0x1p-126", "0x0.fffffep-126"};

#define NSTD (sizeof FLOATS_STD / sizeof *FLOATS_STD)
#define NLIBC (sizeof FLOATS_LIBC / sizeof *FLOATS_LIBC)

static const char *const BUILTIN_WORDS[] = {"print", "help", "set",  "get",    "spawn",
                                            "teleport", "give", "time", "weather"};
static const char *const USER_WORDS[] = {"ping", "u1", "u2", "reent_cmd", "rx", "ry", "Help", "SET",
                                         "", "nosuch"};
static const char *const VAR_NAMES[] = {"speed", "gravity", "x", "reent", "reent_cmd", "fv",
                                        "a_b", "\xe9t\xe9", "LongName", "v0", "v1", "v2"};

#define NBUILTIN (sizeof BUILTIN_WORDS / sizeof *BUILTIN_WORDS)
#define NUSER (sizeof USER_WORDS / sizeof *USER_WORDS)
#define NVARS (sizeof VAR_NAMES / sizeof *VAR_NAMES)

static const char SPACES[] = {' ', '\t', '\n', '\v', '\f', '\r'};

static unsigned long long g_skipped_libc;

static const char *pick_float(void) {
  if (below(4) == 0) {
    const char *s = FLOATS_LIBC[below(NLIBC)];
    if (!REF_IS_GLIBC) {
      g_skipped_libc++;
      return FLOATS_STD[below(NSTD)];
    }
    return s;
  }
  return FLOATS_STD[below(NSTD)];
}

/* A word of 63, 64 or 70 bytes, optionally starting with a known word. */
static void long_word(char *out, const char *prefix) {
  static const int LENS[] = {62, 63, 64, 70};
  int len = LENS[below(4)];
  int p = (int)strlen(prefix);
  memcpy(out, prefix, (size_t)p);
  for (int i = p; i < len; i++)
    out[i] = (char)('a' + below(3));
  out[len] = '\0';
}

static void append_spaces(char *line, size_t *len, int min) {
  int n = min + (int)below(3);
  for (int i = 0; i < n; i++)
    line[(*len)++] = SPACES[below(sizeof SPACES)];
}

static void append(char *line, size_t *len, const char *s) {
  size_t l = strlen(s);
  memcpy(line + *len, s, l);
  *len += l;
}

/* A random command line (at most ~600 bytes). */
static void make_line(char *line) {
  size_t len = 0;
  char word[128];
  if (below(4) == 0)
    append_spaces(line, &len, 0);
  switch (below(6)) {
  case 0:
  case 1:
  case 2:
    append(line, &len, BUILTIN_WORDS[below(NBUILTIN)]);
    break;
  case 3:
    append(line, &len, USER_WORDS[below(NUSER)]);
    break;
  case 4:
    long_word(word, below(2) ? BUILTIN_WORDS[below(NBUILTIN)] : "");
    append(line, &len, word);
    break;
  default:
    append(line, &len, below(2) ? "set" : "get");
    break;
  }
  int nargs = (int)below(5);
  for (int i = 0; i < nargs; i++) {
    append_spaces(line, &len, below(8) == 0 ? 0 : 1);
    switch (below(7)) {
    case 0:
    case 1:
      append(line, &len, VAR_NAMES[below(NVARS)]);
      break;
    case 2:
    case 3:
      append(line, &len, pick_float());
      break;
    case 4:
      long_word(word, below(2) ? VAR_NAMES[below(NVARS)] : "");
      if (below(2))
        append(line, &len, pick_float());
      append(line, &len, word);
      break;
    case 5: {
      char hi[4] = {(char)(0x80 + below(128)), (char)('a' + below(26)), 0, 0};
      append(line, &len, hi);
      break;
    }
    default:
      append(line, &len, USER_WORDS[below(NUSER)]);
      break;
    }
  }
  if (below(5) == 0)
    append_spaces(line, &len, 1);
  line[len] = '\0';
}

static float random_float(void) {
  switch (below(6)) {
  case 0:
    return bits_f(rnd() ^ (rnd() << 16));
  case 1:
    return (float)((int)below(2001) - 1000) / 8.0f;
  case 2: {
    /* Rarely a NaN: the default positive one prints the same everywhere. */
    static const uint32_t SPECIAL[] = {0x7f800000u, 0xff800000u, 0x80000000u, 0x00000001u,
                                       0x7f7fffffu, 0x00800000u, 0x7fc00000u, 0x3f800001u};
    return bits_f(SPECIAL[below(8)]);
  }
  default:
    return (float)rnd() / 1024.0f;
  }
}

static void make_name(char *out) {
  if (below(5) == 0)
    long_word(out, below(2) ? VAR_NAMES[below(NVARS)] : "");
  else
    strcpy(out, VAR_NAMES[below(NVARS)]);
}

static void make_cmd_name(char *out) {
  switch (below(5)) {
  case 0:
    long_word(out, below(2) ? USER_WORDS[below(NUSER)] : "");
    break;
  case 1:
    strcpy(out, BUILTIN_WORDS[below(NBUILTIN)]);
    break;
  default:
    strcpy(out, USER_WORDS[below(NUSER)]);
    break;
  }
}

static void make_desc(char *out) {
  int len = below(4) == 0 ? 120 + (int)below(30) : (int)below(40);
  for (int i = 0; i < len; i++)
    out[i] = (char)(' ' + below(95));
  out[len] = '\0';
}

/* ---- operations ---- */
enum {
  OP_INIT,
  OP_SHUTDOWN,
  OP_UPDATE,
  OP_RUN,
  OP_REGISTER,
  OP_REGISTER_BURST,
  OP_GETVAR,
  OP_SETVAR,
  OP_SETVAR_BURST,
  OP_COUNT
};

static const char *const OP_NAMES[OP_COUNT] = {"init",   "shutdown",       "update",
                                               "run",    "register",       "register_burst",
                                               "getvar", "setvar",         "setvar_burst"};

typedef struct {
  int kind;
  int null_sys;
  int null_line;
  char line[1024];
  char name[128];
  char desc[160];
  int cb;
  float value;
  int burst;
  uint64_t burst_seed;
  int probe_help;
} Op;

static void make_op(Op *op, int index) {
  memset(op, 0, sizeof *op);
  uint32_t r = below(100);
  op->kind = r < 6    ? OP_INIT
             : r < 9  ? OP_SHUTDOWN
             : r < 11 ? OP_UPDATE
             : r < 58 ? OP_RUN
             : r < 72 ? OP_REGISTER
             : r < 74 ? OP_REGISTER_BURST
             : r < 82 ? OP_GETVAR
             : r < 98 ? OP_SETVAR
                      : OP_SETVAR_BURST;
  op->null_sys = below(25) == 0;
  op->null_line = below(30) == 0;
  make_line(op->line);
  make_name(op->name);
  if (op->kind == OP_REGISTER)
    make_cmd_name(op->name);
  make_desc(op->desc);
  op->cb = (int)below(4);
  op->value = random_float();
  op->burst = 20 + (int)below(60);
  op->burst_seed = ((uint64_t)rnd() << 32) | rnd() | 1;
  op->probe_help = (index % 8) == 7;
}

static void run_op(const Op *op) {
  ScriptSystem *sys = op->null_sys ? NULL : g_cur_sys;
  if (g_cur_sys->state == NULL)
    g_cur_sys->state = (struct lua_State *)(uintptr_t)0x40;
  switch (op->kind) {
  case OP_INIT:
    emit_ret("init", g_api->init(sys));
    break;
  case OP_SHUTDOWN:
    g_api->shutdown(sys);
    break;
  case OP_UPDATE:
    g_api->update(sys, op->value);
    break;
  case OP_RUN:
    emit_ret("run", g_api->run(sys, op->null_line ? NULL : op->line));
    break;
  case OP_REGISTER:
    emit_ret("register", g_api->reg(op->name, CALLBACKS[op->cb], op->desc));
    break;
  case OP_REGISTER_BURST: {
    uint64_t saved = g_rng;
    g_rng = op->burst_seed;
    int ok = 0;
    for (int i = 0; i < op->burst; i++) {
      char name[128], desc[160];
      make_cmd_name(name);
      if (below(2))
        snprintf(name, sizeof name, "r%u", below(200));
      make_desc(desc);
      ok += g_api->reg(name, CALLBACKS[below(2)], desc);
    }
    g_rng = saved;
    emit_ret("register_burst.ok", (uint64_t)ok);
    break;
  }
  case OP_GETVAR:
    emit_ret("getvar", fbits(g_api->get(op->name, op->value)));
    break;
  case OP_SETVAR:
    g_api->set(op->name, op->value);
    break;
  case OP_SETVAR_BURST: {
    uint64_t saved = g_rng;
    g_rng = op->burst_seed;
    for (int i = 0; i < op->burst; i++) {
      char name[128];
      make_name(name);
      if (below(2))
        snprintf(name, sizeof name, "w%u", below(400));
      g_api->set(name, random_float());
    }
    g_rng = saved;
    break;
  }
  }
  emit_ret("state_is_null", g_cur_sys->state == NULL);
}

/* Probes after every operation: stdout so far, the variable table, and
 * every 8th operation the command table through `help`. */
static void probe(int help) {
  emit_output();
  for (size_t i = 0; i < NVARS; i++) {
    uint32_t b = fbits(g_api->get(VAR_NAMES[i], -12345.0f));
    uint64_t h = fnv(FNV_BASIS, "var", 3);
    h = fnv_str(h, VAR_NAMES[i]);
    h = fnv(h, &b, sizeof b);
    emit(h, "var %s = %08x", VAR_NAMES[i], b);
    g_n_var++;
  }
  if (help) {
    capture_reset();
    emit_ret("help", g_api->run(g_cur_sys, "help"));
    emit_output();
    g_n_help++;
  }
}

static int g_printed;
static unsigned long long g_ops, g_events, g_op_mismatches, g_event_mismatches, g_count_mismatches;
static unsigned long long g_op_kinds[OP_COUNT];

static int compare(const char *phase, int seed, int index, const char *what) {
  Stream *c = &g_streams[0], *r = &g_streams[1];
  if (c->overflow || r->overflow) {
    capture_stop();
    fprintf(stderr, "event overflow %s %d op %d\n", phase, seed, index);
    exit(2);
  }
  int bad = 0;
  if (c->n != r->n) {
    g_count_mismatches++;
    bad = 1;
  }
  int n = c->n < r->n ? c->n : r->n;
  for (int k = 0; k < n; k++) {
    g_events++;
    if (c->ev[k].hash != r->ev[k].hash) {
      g_event_mismatches++;
      if (!bad && g_printed < 12) {
        fprintf(stderr, "MISMATCH %s %d op %d (%s) event %d\n  C:    %s\n  Rust: %s\n", phase, seed,
                index, what, k, c->ev[k].desc, r->ev[k].desc);
        g_printed++;
      }
      bad = 1;
    }
  }
  if (c->n != r->n && g_printed < 12) {
    fprintf(stderr, "MISMATCH %s %d op %d (%s): %d C events, %d Rust events\n", phase, seed, index,
            what, c->n, r->n);
    g_printed++;
  }
  g_ops++;
  g_op_mismatches += (unsigned long long)bad;
  return bad;
}

static void select_side(int side) {
  g_api = side ? &API_RS : &API_C;
  g_cur = &g_streams[side];
  g_cur->n = 0;
  g_cur->overflow = 0;
  g_cur_sys = &g_sys[side];
  capture_reset();
}

/* Phase 1: each corpus float through `set fv <f>`, GetVar and `get fv`. */
static void float_phase(const char *const *list, size_t n, int libc) {
  for (size_t i = 0; i < n; i++) {
    if (libc && !REF_IS_GLIBC) {
      g_skipped_libc++;
      continue;
    }
    for (int side = 0; side < 2; side++) {
      select_side(side);
      g_api->shutdown(g_cur_sys);
      g_api->init(g_cur_sys);
      char line[256];
      snprintf(line, sizeof line, "set fv %s", list[i]);
      emit_ret("set", g_api->run(g_cur_sys, line));
      emit_ret("fv", fbits(g_api->get("fv", -12345.0f)));
      emit_ret("get", g_api->run(g_cur_sys, "get fv"));
      emit_output();
    }
    compare(libc ? "float-libc" : "float", (int)i, 0, list[i]);
  }
}

int main(void) {
  capture_start();

  float_phase(FLOATS_STD, NSTD, 0);
  float_phase(FLOATS_LIBC, NLIBC, 1);
  unsigned long long float_ops = g_ops;

  for (int seed = 0; seed < SEEDS; seed++) {
    for (int side = 0; side < 2; side++) {
      select_side(side);
      g_api->shutdown(g_cur_sys);
      if (seed % 4 != 3)
        g_api->init(g_cur_sys);
    }
    g_rng = 0x9E3779B97F4A7C15ull ^ ((uint64_t)seed * 0x100000001B3ull);
    for (int i = 0; i < OPS; i++) {
      Op op;
      make_op(&op, i);
      g_op_kinds[op.kind]++;
      for (int side = 0; side < 2; side++) {
        select_side(side);
        g_depth = 0;
        run_op(&op);
        probe(op.probe_help);
      }
      compare("seed", seed, i, OP_NAMES[op.kind]);
    }
  }

  capture_stop();

  printf("script_system parity: %llu float-corpus ops + %d seeds x %d ops = %llu ops, %llu events "
         "compared\n",
         float_ops, SEEDS, OPS, g_ops, g_events);
  printf("  ops by kind:");
  for (int k = 0; k < OP_COUNT; k++)
    printf(" %s=%llu", OP_NAMES[k], g_op_kinds[k]);
  printf("\n  both sides: %llu return values, %llu stdout captures (%llu bytes), %llu logger "
         "calls, %llu callbacks, %llu variable probes, %llu help probes\n",
         g_n_ret, g_n_out, g_n_out_bytes, g_n_log, g_n_cb, g_n_var, g_n_help);
  printf("  C library of the reference: %s; libc-dependent float inputs skipped: %llu\n",
         REF_IS_GLIBC ? "glibc" : "not glibc", g_skipped_libc);
  printf("  op mismatches: %llu, event mismatches: %llu, event-count mismatches: %llu\n",
         g_op_mismatches, g_event_mismatches, g_count_mismatches);
  if (g_op_mismatches && !PARITY_REPORT_ONLY) {
    printf("FAIL\n");
    return 1;
  }
  printf("PASS\n");
  return 0;
}
