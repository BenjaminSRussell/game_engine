/*
 * init_sequence_parity_test.c
 *
 * Runs the original engine start-up sequence
 * (src/engine/core/initialization/private/init_sequence.c, built with its
 * exported names renamed to c_ref_*) and the Rust port
 * (rust/engine_core_init_sequence) on the same seeded operation sequences and
 * compares what each side does, operation by operation.
 *
 * The sequence's only state is a private running flag, and everything else it
 * does is calls out to C, so this driver provides every function it calls as
 * a recording stub (stub-and-record):
 *   - unified_logger_log (level, category, C function name with any c_ref_
 *     prefix removed, format, and the fully formatted message);
 *   - error_recovery_init, platform_init, platform_shutdown,
 *     subsystem_registry_initialize_all and subsystem_registry_shutdown_all,
 *     each with the config pointer it received (by identity) and the side's
 *     engine_is_running() at the moment of the call;
 *   - every return value, and engine_is_running() after every operation.
 *
 * Stubs can fail (platform_init, subsystem_registry_initialize_all) and can
 * re-enter the sequence once (engine_init with any config, engine_shutdown,
 * engine_is_running, engine_register_error_handler), so both sides must
 * order the flag update against every call the same way.
 *
 * Each side has its own running flag, so within a seed every operation runs
 * on C, then on Rust, with the same stub behaviour, and the two event streams
 * are compared. Before each seed both flags are cleared with engine_shutdown.
 */

#include "core/initialization/public/engine_init.h"
#include "core/initialization/public/subsystem_registry.h"
#include "core/logging/unified_logger.h"

#include <stdarg.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifndef PARITY_REPORT_ONLY
#define PARITY_REPORT_ONLY 0
#endif

#define SEEDS 400
#define OPS 500
#define MAX_EVENTS 256
#define EV_LEN 128
#define MAX_ACTIONS 32

/* ---- the C reference (renamed) ---- */
EngineInitResult c_ref_engine_init(const EngineConfig *config);
void c_ref_engine_shutdown(void);
bool c_ref_engine_is_running(void);
void c_ref_engine_register_error_handler(void (*handler)(const char *message));

typedef struct {
  EngineInitResult (*init)(const EngineConfig *);
  void (*shutdown)(void);
  bool (*is_running)(void);
  void (*reg)(void (*)(const char *));
} Api;

static const Api APIS[2] = {
    {c_ref_engine_init, c_ref_engine_shutdown, c_ref_engine_is_running,
     c_ref_engine_register_error_handler},
    {engine_init, engine_shutdown, engine_is_running, engine_register_error_handler}};

static int g_side; /* 0 = C, 1 = Rust */
#define API (&APIS[g_side])

/* ---- deterministic RNG ---- */
static uint64_t rng_next(uint64_t *s) {
  uint64_t x = *s += 0x9E3779B97F4A7C15ull;
  x = (x ^ (x >> 30)) * 0xBF58476D1CE4E5B9ull;
  x = (x ^ (x >> 27)) * 0x94D049BB133111EBull;
  return x ^ (x >> 31);
}
static uint32_t rng_below(uint64_t *s, uint32_t n) { return (uint32_t)(rng_next(s) % n); }

/* ---- event streams (one operation's worth per side) ---- */
typedef struct {
  char ev[MAX_EVENTS][EV_LEN];
  int n;
  int overflow;
} Stream;

static Stream g_streams[2];
static int g_recording = 1;

static unsigned long long g_n_log, g_n_call, g_n_ret, g_n_probe, g_n_reenter;
static unsigned long long g_n_ret_kind[8]; /* C-side init results: 0, -1, -3, -6 */

static void emit(const char *fmt, ...) {
  if (!g_recording)
    return;
  Stream *s = &g_streams[g_side];
  if (s->n >= MAX_EVENTS) {
    s->overflow = 1;
    return;
  }
  va_list ap;
  va_start(ap, fmt);
  vsnprintf(s->ev[s->n++], EV_LEN, fmt, ap);
  va_end(ap);
}

/* ---- configs: identified by address ---- */
static EngineConfig g_configs[3];
static int config_index(const EngineConfig *p) {
  if (!p)
    return -1;
  for (int i = 0; i < 3; i++)
    if (&g_configs[i] == p)
      return i;
  return -2;
}
static const EngineConfig *pick_config(uint32_t k) { return k == 3 ? NULL : &g_configs[k]; }

/* ---- per-operation stub behaviour, identical for both sides ---- */
typedef struct {
  bool platform_ok;
  bool subsystems_ok;
  /* Action for the k-th stub call in the operation: 0 none, 1 is_running,
   * 2 shutdown, 3 init, 4 register handler. arg picks the config/handler. */
  uint8_t action[MAX_ACTIONS];
  uint8_t arg[MAX_ACTIONS];
} Plan;

static Plan g_plan;
static int g_stub_calls; /* stub calls so far in this operation, this side */
static int g_depth;

static void handler_a(const char *message) {
  emit("HANDLER CALLED %s", message ? message : "(null)");
}
static void handler_b(const char *message) { (void)message; emit("HANDLER B CALLED"); }

static void maybe_reenter(void) {
  int k = g_stub_calls++;
  if (g_depth > 0 || k >= MAX_ACTIONS)
    return;
  uint8_t act = g_plan.action[k], arg = g_plan.arg[k];
  if (act == 0)
    return;
  g_depth++;
  if (g_side == 0)
    g_n_reenter++;
  switch (act) {
  case 1:
    emit("  reenter is_running -> %d", (int)API->is_running());
    break;
  case 2:
    emit("  reenter shutdown");
    API->shutdown();
    emit("  reenter shutdown done running=%d", (int)API->is_running());
    break;
  case 3: {
    const EngineConfig *cfg = pick_config(arg % 4);
    emit("  reenter init cfg=%d", config_index(cfg));
    EngineInitResult r = API->init(cfg);
    emit("  reenter init -> %d running=%d", (int)r, (int)API->is_running());
    break;
  }
  default:
    API->reg(arg % 3 == 0 ? NULL : arg % 3 == 1 ? handler_a : handler_b);
    emit("  reenter register_error_handler running=%d", (int)API->is_running());
    break;
  }
  g_depth--;
}

/* ---- the stubs the sequence calls, shared by both sides ---- */
void unified_logger_log(LogLevel level, LogCategory category, const char *file, int line,
                        const char *function, const char *format, ...) {
  (void)file;
  (void)line;
  char msg[256];
  va_list ap;
  va_start(ap, format);
  int len = vsnprintf(msg, sizeof msg, format, ap);
  va_end(ap);
  const char *fn = function ? function : "";
  if (strncmp(fn, "c_ref_", 6) == 0)
    fn += 6;
  emit("log %d %d %s [%s] %d:%s running=%d", (int)level, (int)category, fn, format, len, msg,
       (int)API->is_running());
  if (g_side == 0 && g_recording)
    g_n_log++;
}

void error_recovery_init(void) {
  emit("error_recovery_init running=%d", (int)API->is_running());
  if (g_side == 0 && g_recording)
    g_n_call++;
  maybe_reenter();
}

bool platform_init(const EngineConfig *config) {
  emit("platform_init cfg=%d running=%d", config_index(config), (int)API->is_running());
  if (g_side == 0 && g_recording)
    g_n_call++;
  maybe_reenter();
  emit("  platform_init -> %d", (int)g_plan.platform_ok);
  return g_plan.platform_ok;
}

void platform_shutdown(void) {
  emit("platform_shutdown running=%d", (int)API->is_running());
  if (g_side == 0 && g_recording)
    g_n_call++;
  maybe_reenter();
}

bool subsystem_registry_initialize_all(const EngineConfig *config) {
  emit("subsystem_registry_initialize_all cfg=%d running=%d", config_index(config),
       (int)API->is_running());
  if (g_side == 0 && g_recording)
    g_n_call++;
  maybe_reenter();
  emit("  subsystem_registry_initialize_all -> %d", (int)g_plan.subsystems_ok);
  return g_plan.subsystems_ok;
}

void subsystem_registry_shutdown_all(void) {
  emit("subsystem_registry_shutdown_all running=%d", (int)API->is_running());
  if (g_side == 0 && g_recording)
    g_n_call++;
  maybe_reenter();
}

/* ---- one operation on the current side ---- */
static void run_op(uint32_t kind, uint32_t arg) {
  g_stub_calls = 0;
  g_depth = 0;
  switch (kind) {
  case 0:
  case 1:
  case 2: {
    const EngineConfig *cfg = pick_config(arg % 4);
    EngineInitResult r = API->init(cfg);
    emit("init cfg=%d -> %d", config_index(cfg), (int)r);
    if (g_side == 0) {
      g_n_ret++;
      g_n_ret_kind[r == 0 ? 0 : r == -1 ? 1 : r == -3 ? 2 : r == -6 ? 3 : 4]++;
    }
    break;
  }
  case 3:
  case 4:
    API->shutdown();
    emit("shutdown");
    break;
  case 5:
    emit("is_running -> %d", (int)API->is_running());
    if (g_side == 0)
      g_n_ret++;
    break;
  default:
    API->reg(arg % 3 == 0 ? NULL : arg % 3 == 1 ? handler_a : handler_b);
    emit("register_error_handler");
    break;
  }
  emit("probe running=%d", (int)API->is_running());
  if (g_side == 0)
    g_n_probe++;
}

static void fill_configs(uint64_t *s) {
  static const char *titles[3] = {"BlockGame", "", "Parity"};
  for (int i = 0; i < 3; i++) {
    EngineConfig *c = &g_configs[i];
    memset(c, 0, sizeof *c);
    c->platform = (EnginePlatform)rng_below(s, 4);
    c->renderer_backend = (RendererBackend)rng_below(s, 4);
    c->window.title = titles[i];
    c->window.width = (uint32_t)rng_next(s);
    c->window.height = (uint32_t)rng_next(s);
    c->window.fullscreen = rng_below(s, 2);
    c->main_memory_size = rng_next(s);
    c->thread_count = (uint32_t)rng_next(s);
  }
}

int main(void) {
  unsigned long long mismatches = 0, events = 0, ops = 0;
  int shown = 0;
  for (int seed = 0; seed < SEEDS; seed++) {
    uint64_t s = 0xC0FFEE00ull + (uint64_t)seed * 7919u;
    fill_configs(&s);
    /* Clear both flags without recording. */
    memset(&g_plan, 0, sizeof g_plan);
    g_recording = 0;
    for (g_side = 0; g_side < 2; g_side++)
      APIS[g_side].shutdown();
    g_recording = 1;

    for (int op = 0; op < OPS; op++) {
      uint32_t kind = rng_below(&s, 8), arg = rng_below(&s, 1000);
      g_plan.platform_ok = rng_below(&s, 5) != 0;
      g_plan.subsystems_ok = rng_below(&s, 5) != 0;
      int busy = rng_below(&s, 3) == 0; /* a third of ops re-enter at all */
      for (int k = 0; k < MAX_ACTIONS; k++) {
        g_plan.action[k] = busy && rng_below(&s, 3) == 0 ? (uint8_t)(1 + rng_below(&s, 4)) : 0;
        g_plan.arg[k] = (uint8_t)rng_below(&s, 256);
      }
      for (g_side = 0; g_side < 2; g_side++) {
        g_streams[g_side].n = 0;
        g_streams[g_side].overflow = 0;
        run_op(kind, arg);
      }
      ops++;
      Stream *a = &g_streams[0], *b = &g_streams[1];
      events += (unsigned long long)a->n;
      int bad = a->n != b->n || a->overflow || b->overflow;
      int first = -1;
      int n = a->n < b->n ? a->n : b->n;
      for (int i = 0; i < n; i++)
        if (strcmp(a->ev[i], b->ev[i]) != 0) {
          bad = 1;
          if (first < 0)
            first = i;
        }
      if (bad) {
        mismatches++;
        if (shown < 5) {
          shown++;
          fprintf(stderr, "MISMATCH seed=%d op=%d kind=%u events C=%d Rust=%d overflow=%d/%d\n",
                  seed, op, kind, a->n, b->n, a->overflow, b->overflow);
          int from = first < 0 ? n : first;
          int lo = from - 2 < 0 ? 0 : from - 2;
          int hi = (a->n > b->n ? a->n : b->n);
          if (hi > from + 4)
            hi = from + 4;
          for (int i = lo; i < hi; i++) {
            fprintf(stderr, "  [%d] C:    %s\n", i, i < a->n ? a->ev[i] : "(none)");
            fprintf(stderr, "  [%d] Rust: %s\n", i, i < b->n ? b->ev[i] : "(none)");
          }
        }
      }
    }
  }
  printf("init_sequence_parity: %d seeds, %llu ops, %llu events per side compared "
         "(%llu log, %llu stub call, %llu return, %llu probe), %llu re-entrant calls\n",
         SEEDS, ops, events, g_n_log, g_n_call, g_n_ret, g_n_probe, g_n_reenter);
  printf("init_sequence_parity: init results success=%llu unknown=%llu window=%llu "
         "subsystem=%llu other=%llu\n",
         g_n_ret_kind[0], g_n_ret_kind[1], g_n_ret_kind[2], g_n_ret_kind[3], g_n_ret_kind[4]);
  printf("init_sequence_parity: %llu mismatching op(s)\n", mismatches);
  if (mismatches && !PARITY_REPORT_ONLY) {
    printf("init_sequence_parity: FAILED\n");
    return 1;
  }
  printf("init_sequence_parity: PASSED\n");
  return 0;
}
