/*
 * console_parity_test.c
 *
 * Runs the original developer console (src/engine/scripting/console.c, built
 * with its exported names renamed to c_ref_*) and the Rust port
 * (rust/engine_scripting_console) on the same seeded operation sequences and
 * compares the recorded call streams operation by operation.
 *
 * The console keeps its state private, so everything is compared through what
 * it does to the outside:
 *   - every unified_logger_log call (level, category, C function name with
 *     any c_ref_ prefix removed, and the fully formatted message);
 *   - every command callback invocation (which callback, argc and each argv
 *     string, in order), including callbacks that re-enter the console
 *     (print, execute, register, clear, toggle, init from inside a command);
 *   - console_is_visible after every operation;
 *   - with CONSOLE_PARITY_IMGUI (the C file's ENABLE_IMGUI and the crate's
 *     `imgui` feature): every cimgui call console_render makes, with its
 *     arguments, every drawn log line and its colour, and lines submitted
 *     through the input box. A probe render after every operation draws the
 *     whole log, so history order, the 50-line shift and the 1023-byte
 *     truncation are compared after each step.
 *
 * The two sides keep separate globals, so each operation runs on the C side,
 * then on the Rust side, and the two streams are compared.
 *
 * Inputs: NULL and empty lines, whitespace-only lines, tabs and quotes (which
 * the parser does not treat specially), more than 32 tokens, unknown commands,
 * names of 63, 64 and 70 bytes (stored as 63), duplicate and empty names,
 * NULL callbacks and help texts, more than 256 registrations, log text up to
 * 3000 bytes, and lines up to 3000 bytes.
 *
 * Lines of 1023 bytes or more: console.c copies 1023 bytes into an
 * uninitialised buffer and never terminates it, so strtok reads past the copy
 * once it reaches the end (undefined behaviour). Such lines are generated only
 * with at least 34 short tokens up front, so C's tokenizer stops (after the
 * 33rd strtok call) long before the end of the copy and its result is defined.
 * The port terminates the copy instead (see the crate docs).
 *
 * console.c has no unregister function, so there is no unregister operation.
 */

#include "core/logging/unified_logger.h"
#include "scripting/console.h"
#ifdef CONSOLE_PARITY_IMGUI
#include "scripting/console_cimgui.h"
#endif

#include <stdarg.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifndef PARITY_REPORT_ONLY
#define PARITY_REPORT_ONLY 0
#endif

#define SEEDS 300
#define OPS 400
#define MAX_EVENTS 16384
#define FNV_BASIS 1469598103934665603ull
#define FNV_PRIME 1099511628211ull

/* ---- the C reference (renamed) ---- */
void c_ref_console_init(void);
void c_ref_console_shutdown(void);
void c_ref_console_update(void);
void c_ref_console_render(void);
void c_ref_console_register_command(const char *name, ConsoleCommandCallback callback,
                                    const char *help);
void c_ref_console_execute(const char *command_line);
void c_ref_console_print(const char *text);
void c_ref_console_print_error(const char *text);
void c_ref_console_clear(void);
bool c_ref_console_is_visible(void);
void c_ref_console_toggle(void);

typedef struct {
  const char *label;
  void (*init)(void);
  void (*shutdown)(void);
  void (*update)(void);
  void (*render)(void);
  void (*reg)(const char *, ConsoleCommandCallback, const char *);
  void (*execute)(const char *);
  void (*print)(const char *);
  void (*print_error)(const char *);
  void (*clear)(void);
  bool (*is_visible)(void);
  void (*toggle)(void);
} Api;

static const Api API_C = {"C",
                          c_ref_console_init,
                          c_ref_console_shutdown,
                          c_ref_console_update,
                          c_ref_console_render,
                          c_ref_console_register_command,
                          c_ref_console_execute,
                          c_ref_console_print,
                          c_ref_console_print_error,
                          c_ref_console_clear,
                          c_ref_console_is_visible,
                          c_ref_console_toggle};
static const Api API_RS = {"Rust",
                           console_init,
                           console_shutdown,
                           console_update,
                           console_render,
                           console_register_command,
                           console_execute,
                           console_print,
                           console_print_error,
                           console_clear,
                           console_is_visible,
                           console_toggle};

static const Api *g_api;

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

/* Totals of compared events by kind. */
static unsigned long long g_n_log, g_n_cb, g_n_vis, g_n_ig, g_n_text;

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

/* ---- the logger, shared by both sides ---- */
void unified_logger_log(LogLevel level, LogCategory category, const char *file, int line,
                        const char *function, const char *format, ...) {
  (void)file;
  (void)line;
  va_list ap;
  va_start(ap, format);
  va_list ap2;
  va_copy(ap2, ap);
  int len = vsnprintf(NULL, 0, format, ap);
  va_end(ap);
  char *msg = (char *)malloc((size_t)len + 1);
  vsnprintf(msg, (size_t)len + 1, format, ap2);
  va_end(ap2);
  const char *fn = function ? function : "";
  if (strncmp(fn, "c_ref_", 6) == 0) {
    fn += 6;
  }
  uint64_t h = fnv(FNV_BASIS, "log", 3);
  h = fnv(h, &level, sizeof level);
  h = fnv(h, &category, sizeof category);
  h = fnv_str(h, fn);
  h = fnv_str(h, format);
  h = fnv_str(h, msg);
  emit(h, "log lvl=%d cat=%d fn=%s len=%d msg=%.40s", (int)level, (int)category, fn, len, msg);
  g_n_log++;
  free(msg);
}

/* ---- command callbacks, shared by both sides ---- */
static int g_depth;
static char g_line_scratch[8][4096];

static void record_cb(const char *name, int argc, char **argv) {
  uint64_t h = fnv(FNV_BASIS, "cb", 2);
  h = fnv_str(h, name);
  h = fnv(h, &argc, sizeof argc);
  for (int i = 0; i < argc; i++) {
    h = fnv_str(h, argv[i]);
  }
  emit(h, "cb %s argc=%d argv0=%.30s argvlast=%.30s", name, argc, argc > 0 ? argv[0] : "",
       argc > 0 ? argv[argc - 1] : "");
  g_n_cb++;
}

static void record_visible(const char *where) {
  bool v = g_api->is_visible();
  uint64_t h = fnv(FNV_BASIS, "vis", 3);
  h = fnv_str(h, where);
  h = fnv(h, &v, sizeof v);
  emit(h, "visible(%s)=%d", where, (int)v);
  g_n_vis++;
}

static void cb_rec_a(int argc, char **argv) { record_cb("rec_a", argc, argv); }

static void cb_rec_b(int argc, char **argv) {
  record_cb("rec_b", argc, argv);
  /* argv strings are writable copies; scribbling must not leak anywhere. */
  if (argc > 0 && argv[0][0]) {
    argv[0][0] = 'Z';
  }
}

static void cb_print(int argc, char **argv) {
  record_cb("print", argc, argv);
  g_api->print(argv[argc - 1]);
  g_api->print_error(argv[0]);
}

static void cb_exec(int argc, char **argv) {
  record_cb("exec", argc, argv);
  if (g_depth >= 2) {
    return;
  }
  char *line = g_line_scratch[g_depth];
  line[0] = '\0';
  if (argc == 1) {
    strcpy(line, "help");
  } else {
    size_t len = 0;
    for (int i = 1; i < argc; i++) {
      size_t l = strlen(argv[i]);
      if (len + l + 2 >= sizeof g_line_scratch[0]) {
        break;
      }
      if (i > 1) {
        line[len++] = ' ';
      }
      memcpy(line + len, argv[i], l);
      len += l;
      line[len] = '\0';
    }
  }
  g_depth++;
  g_api->execute(line);
  g_depth--;
}

static void cb_register(int argc, char **argv) {
  record_cb("register", argc, argv);
  char name[32];
  snprintf(name, sizeof name, "dyn%d", argc);
  g_api->reg(name, cb_rec_a, argv[argc - 1]);
}

static void cb_clear(int argc, char **argv) {
  record_cb("clear", argc, argv);
  g_api->clear();
}

static void cb_toggle(int argc, char **argv) {
  record_cb("toggle", argc, argv);
  g_api->toggle();
  record_visible("in toggle cb");
}

static void cb_init(int argc, char **argv) {
  record_cb("init", argc, argv);
  g_api->init();
}

#define N_CALLBACKS 9
static ConsoleCommandCallback const CALLBACKS[N_CALLBACKS] = {
    NULL, cb_rec_a, cb_rec_b, cb_print, cb_exec, cb_register, cb_clear, cb_toggle, cb_init};

/* ---- cimgui recording stubs, shared by both sides ---- */
#ifdef CONSOLE_PARITY_IMGUI
static int g_begin_ret = 1, g_child_ret = 1, g_close = 0;
static const char *g_submit;

static uint32_t fbits(float f) {
  uint32_t u;
  memcpy(&u, &f, sizeof u);
  return u;
}

bool igBegin(const char *name, bool *p_open, ImGuiWindowFlags flags) {
  int open = p_open ? (*p_open ? 1 : 0) : -1;
  uint64_t h = fnv(FNV_BASIS, "begin", 5);
  h = fnv_str(h, name);
  h = fnv(h, &flags, sizeof flags);
  h = fnv(h, &open, sizeof open);
  emit(h, "igBegin %s flags=%d open=%d", name, flags, open);
  g_n_ig++;
  if (g_close && p_open) {
    *p_open = false;
  }
  return g_begin_ret != 0;
}

void igEnd(void) {
  emit(fnv(FNV_BASIS, "end", 3), "igEnd");
  g_n_ig++;
}

bool igBeginChild_Str(const char *str_id, const ImVec2_c size, ImGuiChildFlags child_flags,
                      ImGuiWindowFlags window_flags) {
  uint32_t bx = fbits(size.x), by = fbits(size.y);
  uint64_t h = fnv(FNV_BASIS, "child", 5);
  h = fnv_str(h, str_id);
  h = fnv(h, &bx, sizeof bx);
  h = fnv(h, &by, sizeof by);
  h = fnv(h, &child_flags, sizeof child_flags);
  h = fnv(h, &window_flags, sizeof window_flags);
  emit(h, "igBeginChild %s %g,%g cf=%d wf=%d", str_id, size.x, size.y, child_flags, window_flags);
  g_n_ig++;
  return g_child_ret != 0;
}

void igEndChild(void) {
  emit(fnv(FNV_BASIS, "end_child", 9), "igEndChild");
  g_n_ig++;
}

static void record_text(const char *kind, const uint32_t *col, const char *fmt, va_list ap) {
  char buf[2048];
  int len = vsnprintf(buf, sizeof buf, fmt, ap);
  uint64_t h = fnv(FNV_BASIS, kind, strlen(kind));
  h = fnv_str(h, fmt);
  h = fnv(h, &len, sizeof len);
  h = fnv_str(h, buf);
  if (col) {
    h = fnv(h, col, 4 * sizeof *col);
  }
  emit(h, "%s len=%d text=%.40s", kind, len, buf);
  g_n_ig++;
  g_n_text++;
}

void igText(const char *fmt, ...) {
  va_list ap;
  va_start(ap, fmt);
  record_text("igText", NULL, fmt, ap);
  va_end(ap);
}

void igTextColored(const ImVec4_c col, const char *fmt, ...) {
  uint32_t c[4] = {fbits(col.x), fbits(col.y), fbits(col.z), fbits(col.w)};
  va_list ap;
  va_start(ap, fmt);
  record_text("igTextColored", c, fmt, ap);
  va_end(ap);
}

bool igInputText(const char *label, char *buf, size_t buf_size, ImGuiInputTextFlags flags,
                 ImGuiInputTextCallback callback, void *user_data) {
  int nulls = (callback == NULL) * 2 + (user_data == NULL);
  uint64_t h = fnv(FNV_BASIS, "input", 5);
  h = fnv_str(h, label);
  h = fnv(h, &buf_size, sizeof buf_size);
  h = fnv(h, &flags, sizeof flags);
  h = fnv(h, &nulls, sizeof nulls);
  h = fnv_str(h, buf);
  emit(h, "igInputText %s size=%zu flags=%d nulls=%d buf=%.30s", label, buf_size, flags, nulls,
       buf);
  g_n_ig++;
  if (!g_submit) {
    return false;
  }
  snprintf(buf, buf_size, "%s", g_submit);
  g_submit = NULL;
  return true;
}

void igSetKeyboardFocusHere(int offset) {
  uint64_t h = fnv(FNV_BASIS, "focus", 5);
  h = fnv(h, &offset, sizeof offset);
  emit(h, "igSetKeyboardFocusHere %d", offset);
  g_n_ig++;
}
#endif

/* ---- random inputs ---- */
static uint64_t g_rng;

static uint64_t rnd(void) {
  g_rng ^= g_rng >> 12;
  g_rng ^= g_rng << 25;
  g_rng ^= g_rng >> 27;
  return g_rng * 2685821657736338717ull;
}

static int below(int n) { return (int)(rnd() % (uint64_t)n); }

static char g_n63[64], g_n64[65], g_n70[71], g_h200[201];

#define N_NAMES 19
static const char *NAMES[N_NAMES];

static void init_names(void) {
  memset(g_n63, 'n', 63);
  memset(g_n64, 'n', 64);
  memset(g_n70, 'n', 70);
  memset(g_h200, 'h', 200);
  const char *names[N_NAMES] = {"help", "clear",      "a",          "b",     "go",
                                "say",  "dup",        "x1",         "",      "with space",
                                "tab\tname", "\"q\"", g_n63,        g_n64,   g_n70,
                                "re",   "init",       "tog",        "%s%n"};
  memcpy(NAMES, names, sizeof names);
}

static const char ARGCHARS[] = "abcXYZ019_-.\"'%\\\t/=";

static size_t gen_token(char *out, int maxlen) {
  int len = 1 + below(maxlen);
  for (int i = 0; i < len; i++) {
    int r = below(40);
    if (r == 0) {
      out[i] = (char)(0x80 + below(0x7f)); /* high byte */
    } else {
      out[i] = ARGCHARS[below((int)sizeof ARGCHARS - 1)];
    }
  }
  out[len] = '\0';
  return (size_t)len;
}

static size_t append(char *buf, size_t len, size_t cap, const char *s) {
  size_t l = strlen(s);
  if (len + l >= cap) {
    l = cap - 1 - len;
  }
  memcpy(buf + len, s, l);
  buf[len + l] = '\0';
  return len + l;
}

static size_t append_spaces(char *buf, size_t len, size_t cap, int n) {
  while (n-- > 0 && len + 1 < cap) {
    buf[len++] = ' ';
  }
  buf[len] = '\0';
  return len;
}

static const char *pick_command_name(char *tmp) {
  int r = below(10);
  if (r < 6) {
    return NAMES[below(N_NAMES)];
  }
  if (r < 7) {
    snprintf(tmp, 32, "b%d", below(80));
    return tmp;
  }
  if (r < 8) {
    snprintf(tmp, 32, "dyn%d", 1 + below(4));
    return tmp;
  }
  gen_token(tmp, 8);
  return tmp;
}

/* Builds a command line into buf (cap 4096). Returns NULL for a NULL line. */
static const char *gen_line(char *buf, int allow_null) {
  char tok[80];
  char name_tmp[80];
  size_t len = 0;
  const size_t cap = 4096;
  buf[0] = '\0';
  int kind = below(20);
  if (kind == 0 && allow_null) {
    return NULL;
  }
  if (kind <= 1) {
    return buf; /* empty */
  }
  if (kind == 2) { /* whitespace only */
    int n = 1 + below(40);
    for (int i = 0; i < n; i++) {
      buf[len++] = below(4) ? ' ' : '\t';
    }
    buf[len] = '\0';
    return buf;
  }
  if (kind == 3) { /* more than 32 tokens */
    len = append(buf, len, cap, pick_command_name(name_tmp));
    int n = 28 + below(14);
    for (int i = 0; i < n; i++) {
      len = append_spaces(buf, len, cap, 1 + below(2));
      gen_token(tok, 6);
      len = append(buf, len, cap, tok);
    }
    return buf;
  }
  if (kind == 4) { /* long, up to 1022 bytes */
    size_t target = 900 + (size_t)below(123);
    len = append_spaces(buf, len, cap, below(3));
    len = append(buf, len, cap, pick_command_name(name_tmp));
    while (len < target) {
      if (below(3) == 0) {
        len = append_spaces(buf, len, target + 1, 1 + below(3));
        continue;
      }
      gen_token(tok, 60);
      len = append(buf, len, target + 1, tok);
    }
    return buf;
  }
  if (kind == 5) { /* 1023..3000 bytes, 34+ short tokens first (see top) */
    size_t target = 1023 + (size_t)below(1978);
    len = append(buf, len, cap, pick_command_name(name_tmp));
    while (len > 60) { /* keep the prefix short */
      buf[--len] = '\0';
    }
    for (int i = 0; i < 36; i++) {
      len = append_spaces(buf, len, cap, 1 + below(2));
      gen_token(tok, 6);
      for (char *p = tok; *p; p++) {
        if (*p == '\t') {
          *p = 't'; /* keep it simple: tabs are not separators anyway */
        }
      }
      len = append(buf, len, cap, tok);
    }
    len = append_spaces(buf, len, cap, 1);
    while (len < target) {
      int r = below(10);
      if (r == 0) {
        len = append_spaces(buf, len, target + 1, 1 + below(4));
      } else {
        gen_token(tok, 70);
        len = append(buf, len, target + 1, tok);
      }
    }
    return buf;
  }
  if (kind == 6) {
    return below(2) ? "help" : "clear";
  }
  if (kind == 7) { /* unknown command */
    snprintf(buf, cap, "zz%d %s", below(1000), below(2) ? "arg" : "");
    return buf;
  }
  /* ordinary: optional leading spaces, name, 0..6 args, odd spacing */
  len = append_spaces(buf, len, cap, below(4) == 0 ? 1 + below(3) : 0);
  len = append(buf, len, cap, pick_command_name(name_tmp));
  int nargs = below(7);
  for (int i = 0; i < nargs; i++) {
    len = append_spaces(buf, len, cap, 1 + (below(4) == 0 ? below(3) : 0));
    if (below(8) == 0) {
      len = append(buf, len, cap, below(2) ? "\"quoted arg\"" : "'single q'");
    } else {
      gen_token(tok, 12);
      len = append(buf, len, cap, tok);
    }
  }
  len = append_spaces(buf, len, cap, below(4) == 0 ? 1 + below(3) : 0);
  return buf;
}

static const char *gen_text(char *buf) {
  char tok[80];
  int kind = below(10);
  size_t len = 0;
  buf[0] = '\0';
  if (kind == 0) {
    return buf; /* empty: stored, but not drawn */
  }
  if (kind == 1) { /* long: truncated to 1023 in the log, whole in the logger */
    size_t target = 1000 + (size_t)below(2000);
    while (len < target) {
      gen_token(tok, 60);
      len = append(buf, len, target + 1, tok);
    }
    return buf;
  }
  if (kind == 2) {
    return "%s %d %n %%";
  }
  int n = 1 + below(5);
  for (int i = 0; i < n; i++) {
    if (i) {
      len = append_spaces(buf, len, 4096, 1);
    }
    gen_token(tok, 16);
    len = append(buf, len, 4096, tok);
  }
  return buf;
}

static const char *gen_help(char *buf) {
  switch (below(6)) {
  case 0:
    return NULL;
  case 1:
    return "";
  case 2:
    return "Say hello";
  case 3:
    return g_h200;
  case 4:
    return "%d %s";
  default:
    gen_token(buf, 20);
    return buf;
  }
}

/* ---- operations ---- */
enum {
  OP_INIT,
  OP_REGISTER,
  OP_REGISTER_BURST,
  OP_EXECUTE,
  OP_PRINT,
  OP_PRINT_ERROR,
  OP_CLEAR,
  OP_TOGGLE,
  OP_RENDER,
  OP_UPDATE,
  OP_SHUTDOWN
};

typedef struct {
  int kind;
  const char *s1;
  const char *s2;
  int cb;
  int burst_base;
  int begin_ret, child_ret, close;
  const char *submit;
} Op;

static char g_buf1[4096], g_buf2[4096], g_buf3[4096];

static Op gen_op(void) {
  Op op;
  memset(&op, 0, sizeof op);
  int r = below(100);
  if (r < 2) {
    op.kind = OP_INIT;
  } else if (r < 16) {
    op.kind = OP_REGISTER;
    char tmp[80];
    const char *n = pick_command_name(tmp);
    snprintf(g_buf1, sizeof g_buf1, "%s", n);
    op.s1 = g_buf1;
    op.s2 = gen_help(g_buf2);
    op.cb = below(100) < 3 ? 8 : below(N_CALLBACKS - 1);
  } else if (r < 18) {
    op.kind = OP_REGISTER_BURST;
    op.burst_base = below(80);
    op.cb = 1 + below(2);
  } else if (r < 52) {
    op.kind = OP_EXECUTE;
    op.s1 = gen_line(g_buf1, 1);
  } else if (r < 64) {
    op.kind = OP_PRINT;
    op.s1 = gen_text(g_buf1);
  } else if (r < 72) {
    op.kind = OP_PRINT_ERROR;
    op.s1 = gen_text(g_buf1);
  } else if (r < 76) {
    op.kind = OP_CLEAR;
  } else if (r < 82) {
    op.kind = OP_TOGGLE;
  } else if (r < 97) {
    op.kind = OP_RENDER;
    op.begin_ret = below(8) != 0;
    op.child_ret = below(8) != 0;
    op.close = below(12) == 0;
    op.submit = below(2) ? gen_line(g_buf3, 0) : NULL;
  } else if (r < 99) {
    op.kind = OP_UPDATE;
  } else {
    op.kind = OP_SHUTDOWN;
  }
  return op;
}

static void run_op(const Op *op) {
  g_depth = 0;
  switch (op->kind) {
  case OP_INIT:
    g_api->init();
    break;
  case OP_REGISTER:
    g_api->reg(op->s1, CALLBACKS[op->cb], op->s2);
    break;
  case OP_REGISTER_BURST:
    for (int i = 0; i < 60; i++) {
      char name[32];
      snprintf(name, sizeof name, "b%d", op->burst_base + i);
      g_api->reg(name, CALLBACKS[op->cb], i % 3 ? "burst" : NULL);
    }
    break;
  case OP_EXECUTE:
    g_api->execute(op->s1);
    break;
  case OP_PRINT:
    g_api->print(op->s1);
    break;
  case OP_PRINT_ERROR:
    g_api->print_error(op->s1);
    break;
  case OP_CLEAR:
    g_api->clear();
    break;
  case OP_TOGGLE:
    g_api->toggle();
    break;
  case OP_RENDER:
#ifdef CONSOLE_PARITY_IMGUI
    g_begin_ret = op->begin_ret;
    g_child_ret = op->child_ret;
    g_close = op->close;
    g_submit = op->submit;
#endif
    g_api->render();
    break;
  case OP_UPDATE:
    g_api->update();
    break;
  case OP_SHUTDOWN:
    g_api->shutdown();
    break;
  }
  record_visible("after op");
#ifdef CONSOLE_PARITY_IMGUI
  /* Probe: draw the whole log without submitting anything. */
  g_begin_ret = 1;
  g_child_ret = 1;
  g_close = 0;
  g_submit = NULL;
  bool was = g_api->is_visible();
  if (!was) {
    g_api->toggle();
  }
  g_api->render();
  if (!was) {
    g_api->toggle();
  }
#endif
}

static const char *op_name(int kind) {
  static const char *names[] = {"init",  "register", "register_burst", "execute",
                                "print", "print_error", "clear",       "toggle",
                                "render", "update",  "shutdown"};
  return names[kind];
}

int main(void) {
  init_names();
  unsigned long long ops = 0, events = 0;
  unsigned long long op_mismatches = 0, event_mismatches = 0, count_mismatches = 0;
  unsigned long long op_kinds[11] = {0};
  int printed = 0;

  for (int seed = 0; seed < SEEDS; seed++) {
    g_rng = 0x9E3779B97F4A7C15ull ^ ((uint64_t)(seed + 1) * 0xD1B54A32D192ED03ull);
    for (int i = 0; i < 8; i++) {
      rnd();
    }
    /* Seed 0 runs its first 30 operations on the zero-initialised state,
     * before any console_init. Every later seed starts with console_init. */
    if (seed > 0) {
      for (int side = 0; side < 2; side++) {
        g_api = side ? &API_RS : &API_C;
        g_cur = &g_streams[side];
        g_cur->n = 0;
        g_api->init();
      }
    }
    for (int i = 0; i < OPS; i++) {
      Op op = gen_op();
      if (seed == 0 && i == 30) {
        op.kind = OP_INIT;
      }
      op_kinds[op.kind]++;
      for (int side = 0; side < 2; side++) {
        g_api = side ? &API_RS : &API_C;
        g_cur = &g_streams[side];
        g_cur->n = 0;
        g_cur->overflow = 0;
        run_op(&op);
      }
      ops++;
      Stream *c = &g_streams[0], *r = &g_streams[1];
      if (c->overflow || r->overflow) {
        fprintf(stderr, "event overflow seed %d op %d\n", seed, i);
        return 2;
      }
      int bad = 0;
      if (c->n != r->n) {
        count_mismatches++;
        bad = 1;
      }
      int n = c->n < r->n ? c->n : r->n;
      for (int k = 0; k < n; k++) {
        events++;
        if (c->ev[k].hash != r->ev[k].hash) {
          event_mismatches++;
          if (!bad && printed < 12) {
            printf("MISMATCH seed %d op %d (%s) event %d\n  C:    %s\n  Rust: %s\n", seed, i,
                   op_name(op.kind), k, c->ev[k].desc, r->ev[k].desc);
            printed++;
          }
          bad = 1;
        }
      }
      if (c->n != r->n && printed < 12) {
        printf("MISMATCH seed %d op %d (%s): %d C events, %d Rust events\n", seed, i,
               op_name(op.kind), c->n, r->n);
        printed++;
      }
      op_mismatches += (unsigned long long)bad;
    }
  }

  printf("console parity (%s): %d seeds x %d ops = %llu ops, %llu events compared\n",
#ifdef CONSOLE_PARITY_IMGUI
         "imgui",
#else
         "no imgui",
#endif
         SEEDS, OPS, ops, events);
  printf("  ops by kind:");
  for (int k = 0; k < 11; k++) {
    printf(" %s=%llu", op_name(k), op_kinds[k]);
  }
  printf("\n  logger calls %llu, callback calls %llu, visibility checks %llu, cimgui calls %llu "
         "(log lines drawn %llu), both sides\n",
         g_n_log, g_n_cb, g_n_vis, g_n_ig, g_n_text);
  printf("  mismatches: ops %llu, events %llu, event-count %llu\n", op_mismatches,
         event_mismatches, count_mismatches);
  if (op_mismatches && !PARITY_REPORT_ONLY) {
    printf("console parity FAILED\n");
    return 1;
  }
  printf("console parity OK\n");
  return 0;
}
