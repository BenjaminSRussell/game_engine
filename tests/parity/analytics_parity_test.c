/*
 * analytics_parity_test.c
 *
 * Runs the original analytics tracker (src/engine/tools/analytics.c, built
 * with its exported names renamed to c_ref_*) and the Rust port
 * (rust/engine_tools_analytics) on the same seeded operation sequences and
 * compares what each side does, operation by operation.
 *
 * Each side keeps its own process-global state, so every operation runs on
 * the C side, then on the Rust side, and the two recorded streams are
 * compared. The tracker keeps its events and heatmaps private, so it is
 * compared through what reaches the outside:
 *   - every unified_logger_log call (level, category, C function name with
 *     any c_ref_ prefix removed, format, and the fully formatted message);
 *   - every time() call: the driver replaces the clock (time on POSIX,
 *     _time64 on Windows, which is what both <time.h> and the Rust libc
 *     crate call) with a scripted per-side clock, records each read and
 *     returns the same scripted values to both sides. Event and heatmap
 *     timestamps are the only reads, so the time stream shows exactly which
 *     events and heatmap points were stored (gates, the 16-heatmap cap and
 *     the truncated-name lookup);
 *   - every return value: analytics_init, analytics_upload_events,
 *     analytics_ab_get_variant (and the whole 24-byte buffer it writes into,
 *     prefilled with a pattern);
 *   - after every operation, a probe: analytics_get_event_count, every field
 *     of analytics_get_performance_metrics (doubles by bits, any NaN equal to
 *     any NaN) and, for half the operations, analytics_get_engagement_metrics
 *     (which reads the clock while a session is active).
 *
 * Each seed starts from a reset (shutdown, then init on most seeds); seed 0
 * first runs operations on the never-initialized tracker. Ops: init with
 * NULL, empty, normal and over-long endpoints; shutdown with and without an
 * active session and while disabled; enable/disable; offline on/off; events
 * with NULL, empty and over-long names and parameters, and bursts of up to
 * 600 to pass the 1024-event cap; the player-action, metric and error
 * helpers; session start/end/update; FPS, memory and GPU updates at and
 * around their thresholds with NaN, infinities, -0.0, subnormals and random
 * bits; quests, item counts (wrapping), deaths with random float positions,
 * level ups; heatmap points over 24 names including 63-, 64- and 70-byte ones
 * (filling all 16 heatmaps) and bursts of up to 2000 points; upload; offline
 * cache; the A/B helpers; variant buffers of 1 to 24 bytes. The clock moves
 * by 0, small, negative and large steps.
 *
 * Not generated (C crashes or is undefined; see the crate docs): NULL event
 * or heatmap names, NULL strings formatted with %s, a NULL or 0-byte
 * variant buffer.
 */

#include "core/logging/unified_logger.h"
#include "tools/analytics.h"

#include <math.h>
#include <stdarg.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

#ifndef PARITY_REPORT_ONLY
#define PARITY_REPORT_ONLY 0
#endif

#define SEEDS 200
#define OPS 400
#define MAX_EVENTS 4608
#define EV_LEN 128
#define FNV_BASIS 1469598103934665603ull
#define FNV_PRIME 1099511628211ull

/* ---- the C reference (renamed) ---- */
#define DECL(ret, name, args) ret c_ref_##name args;
DECL(bool, analytics_init, (const char *))
DECL(void, analytics_shutdown, (void))
DECL(void, analytics_set_enabled, (bool))
DECL(void, analytics_set_offline_mode, (bool))
DECL(void, analytics_track_event, (const char *, const char *))
DECL(void, analytics_track_player_action, (const char *, const char *))
DECL(void, analytics_track_performance_metric, (const char *, f64))
DECL(void, analytics_track_error, (const char *, const char *))
DECL(void, analytics_track_session_start, (void))
DECL(void, analytics_track_session_end, (void))
DECL(void, analytics_update_session_duration, (void))
DECL(void, analytics_update_fps, (f64))
DECL(void, analytics_update_memory_usage, (u64))
DECL(void, analytics_update_gpu_usage, (f64))
DECL(void, analytics_track_quest_completion, (const char *))
DECL(void, analytics_track_item_usage, (const char *, u32))
DECL(void, analytics_track_death, (const char *, f32, f32, f32))
DECL(void, analytics_track_level_up, (u32))
DECL(void, analytics_add_heatmap_point, (const char *, f32, f32, f32))
DECL(bool, analytics_upload_events, (void))
DECL(void, analytics_process_offline_cache, (void))
DECL(PerformanceMetrics, analytics_get_performance_metrics, (void))
DECL(EngagementMetrics, analytics_get_engagement_metrics, (void))
DECL(u32, analytics_get_event_count, (void))
DECL(void, analytics_ab_test_init, (const char *, const char *))
DECL(void, analytics_ab_track_conversion, (const char *, const char *))
DECL(bool, analytics_ab_get_variant, (const char *, char *, size_t))

typedef struct {
  bool (*init)(const char *);
  void (*shutdown)(void);
  void (*set_enabled)(bool);
  void (*set_offline)(bool);
  void (*track_event)(const char *, const char *);
  void (*player_action)(const char *, const char *);
  void (*perf_metric)(const char *, f64);
  void (*error)(const char *, const char *);
  void (*session_start)(void);
  void (*session_end)(void);
  void (*session_update)(void);
  void (*fps)(f64);
  void (*memory)(u64);
  void (*gpu)(f64);
  void (*quest)(const char *);
  void (*item)(const char *, u32);
  void (*death)(const char *, f32, f32, f32);
  void (*level_up)(u32);
  void (*heatmap)(const char *, f32, f32, f32);
  bool (*upload)(void);
  void (*offline_cache)(void);
  PerformanceMetrics (*perf)(void);
  EngagementMetrics (*engagement)(void);
  u32 (*event_count)(void);
  void (*ab_init)(const char *, const char *);
  void (*ab_conversion)(const char *, const char *);
  bool (*ab_variant)(const char *, char *, size_t);
} Api;

#define API_OF(p)                                                                                \
  {p##analytics_init,                                                                            \
   p##analytics_shutdown,                                                                        \
   p##analytics_set_enabled,                                                                     \
   p##analytics_set_offline_mode,                                                                \
   p##analytics_track_event,                                                                     \
   p##analytics_track_player_action,                                                             \
   p##analytics_track_performance_metric,                                                        \
   p##analytics_track_error,                                                                     \
   p##analytics_track_session_start,                                                             \
   p##analytics_track_session_end,                                                               \
   p##analytics_update_session_duration,                                                         \
   p##analytics_update_fps,                                                                      \
   p##analytics_update_memory_usage,                                                             \
   p##analytics_update_gpu_usage,                                                                \
   p##analytics_track_quest_completion,                                                          \
   p##analytics_track_item_usage,                                                                \
   p##analytics_track_death,                                                                     \
   p##analytics_track_level_up,                                                                  \
   p##analytics_add_heatmap_point,                                                               \
   p##analytics_upload_events,                                                                   \
   p##analytics_process_offline_cache,                                                           \
   p##analytics_get_performance_metrics,                                                         \
   p##analytics_get_engagement_metrics,                                                          \
   p##analytics_get_event_count,                                                                 \
   p##analytics_ab_test_init,                                                                    \
   p##analytics_ab_track_conversion,                                                             \
   p##analytics_ab_get_variant}

static const Api APIS[2] = {API_OF(c_ref_), API_OF()};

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

static uint64_t fnv(uint64_t h, const void *data, size_t len) {
  const unsigned char *p = (const unsigned char *)data;
  for (size_t i = 0; i < len; i++) {
    h ^= p[i];
    h *= FNV_PRIME;
  }
  return h;
}

/* ---- event streams (one operation's worth per side) ---- */
typedef struct {
  char ev[MAX_EVENTS][EV_LEN];
  int n;
  int overflow;
} Stream;

static Stream g_streams[2];
static unsigned long long g_n_log, g_n_time, g_n_ret, g_n_probe;

static void emit(const char *fmt, ...) {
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
  if (strncmp(fn, "c_ref_", 6) == 0)
    fn += 6;
  uint64_t h = fnv(FNV_BASIS, msg, (size_t)len);
  emit("log %d %d %s [%s] %d:%016llx %.40s", (int)level, (int)category, fn, format, len,
       (unsigned long long)h, msg);
  g_n_log++;
  free(msg);
}

/* ---- the scripted clock, shared by both sides ---- */
static int64_t g_clock[2];
static uint64_t g_clock_rng[2];
static int g_clock_mode;

static int64_t clock_read(void *out) {
  int s = g_side;
  int64_t v = g_clock[s];
  uint64_t *r = &g_clock_rng[s];
  int64_t step;
  switch (g_clock_mode) {
  case 0:
    step = 0;
    break;
  case 1:
    step = 1;
    break;
  case 2:
    step = (int64_t)rng_below(r, 4);
    break;
  default:
    switch (rng_below(r, 8)) {
    case 0:
      step = -(int64_t)rng_below(r, 1000);
      break;
    case 1:
      step = (int64_t)(rng_next(r) & 0xFFFFFFFFFull) - 0x7FFFFFFFFll;
      break;
    default:
      step = (int64_t)rng_below(r, 100);
    }
  }
  int64_t next = g_clock[s] + step;
  if (next > ((int64_t)1 << 44) || next < -((int64_t)1 << 44))
    next = 0;
  g_clock[s] = next;
  emit("time %lld out=%d", (long long)v, out != NULL);
  g_n_time++;
  return v;
}

#ifdef _WIN32
/* <time.h> maps time() to _time64, and the Rust libc crate links _time64. */
__time64_t parity_time64(__time64_t *t) __asm__("_time64");
__time64_t parity_time64(__time64_t *t) {
  __time64_t v = (__time64_t)clock_read(t);
  if (t)
    *t = v;
  return v;
}
#else
time_t time(time_t *t) {
  time_t v = (time_t)clock_read(t);
  if (t)
    *t = v;
  return v;
}
#endif

/* ---- inputs ---- */
static char g_s127[128], g_s128[129], g_s200[201], g_s254[255], g_s255[256], g_s256[257],
    g_s400[401], g_h63[64], g_h64[65], g_h70[71];

static void fill(char *buf, int n, char base) {
  for (int i = 0; i < n; i++)
    buf[i] = (char)(base + i % 23);
  buf[n] = 0;
}

static const char *const g_short[] = {"", "a", "evt", "with,comma=eq", "\xc3\xa9t\xc3\xa9",
                                      "quest_42", "sword"};
#define NSHORT ((int)(sizeof g_short / sizeof g_short[0]))

static const char *pick_str(uint64_t *r) {
  switch (rng_below(r, 12)) {
  case 0:
    return g_s127;
  case 1:
    return g_s128;
  case 2:
    return g_s200;
  case 3:
    return g_s255;
  case 4:
    return g_s400;
  default:
    return g_short[rng_below(r, NSHORT)];
  }
}

static const char *pick_params(uint64_t *r) {
  switch (rng_below(r, 9)) {
  case 0:
    return NULL;
  case 1:
    return g_s254;
  case 2:
    return g_s255;
  case 3:
    return g_s256;
  case 4:
    return g_s400;
  default:
    return g_short[rng_below(r, NSHORT)];
  }
}

static const char *pick_opt(uint64_t *r) { return rng_below(r, 4) == 0 ? NULL : pick_str(r); }

static const char *pick_endpoint(uint64_t *r) {
  switch (rng_below(r, 7)) {
  case 0:
    return NULL;
  case 1:
    return "";
  case 2:
    return g_s254;
  case 3:
    return g_s255;
  case 4:
    return g_s400;
  default:
    return "https://analytics.example.invalid/v1/events";
  }
}

static char g_hnames[20][8];
static const char *pick_heatmap(uint64_t *r) {
  switch (rng_below(r, 10)) {
  case 0:
    return g_h63;
  case 1:
    return g_h64;
  case 2:
    return g_h70;
  case 3:
    return "death_locations";
  default:
    return g_hnames[rng_below(r, 20)];
  }
}

static double bits_to_f64(uint64_t b) {
  double d;
  memcpy(&d, &b, sizeof d);
  return d;
}

static float bits_to_f32(uint32_t b) {
  float f;
  memcpy(&f, &b, sizeof f);
  return f;
}

static double pick_f64(uint64_t *r, double threshold) {
  static const uint64_t special[] = {0x0000000000000000ull, 0x8000000000000000ull,
                                     0x7ff8000000000000ull, 0xfff8000000000001ull,
                                     0x7ff0000000000000ull, 0xfff0000000000000ull,
                                     0x0000000000000001ull, 0x7fefffffffffffffull,
                                     0xffefffffffffffffull};
  switch (rng_below(r, 8)) {
  case 0:
    return bits_to_f64(special[rng_below(r, sizeof special / sizeof special[0])]);
  case 1:
    return bits_to_f64(rng_next(r));
  case 2:
    return threshold;
  case 3:
    return nextafter(threshold, rng_below(r, 2) ? INFINITY : -INFINITY);
  default:
    return (double)rng_below(r, 20000) / 100.0 - 20.0;
  }
}

static float pick_f32(uint64_t *r) {
  static const uint32_t special[] = {0x00000000u, 0x80000000u, 0x7fc00000u, 0xffc00001u,
                                     0x7f800000u, 0xff800000u, 0x00000001u, 0x7f7fffffu,
                                     0x3f80a3d7u};
  switch (rng_below(r, 4)) {
  case 0:
    return bits_to_f32(special[rng_below(r, sizeof special / sizeof special[0])]);
  case 1:
    return bits_to_f32((uint32_t)rng_next(r));
  default:
    return (float)((double)rng_below(r, 200001) / 100.0 - 1000.0);
  }
}

static u64 pick_u64(uint64_t *r) {
  static const u64 special[] = {0, 1, 1073741823ull, 1073741824ull, 1073741825ull,
                                UINT64_MAX, (u64)1 << 53, ((u64)1 << 53) + 1};
  switch (rng_below(r, 3)) {
  case 0:
    return special[rng_below(r, sizeof special / sizeof special[0])];
  case 1:
    return rng_next(r);
  default:
    return rng_next(r) >> rng_below(r, 64);
  }
}

static u32 pick_u32(uint64_t *r) {
  static const u32 special[] = {0, 1, 2, 0x7FFFFFFFu, 0x80000000u, UINT32_MAX};
  return rng_below(r, 3) == 0 ? special[rng_below(r, 6)]
                              : (u32)(rng_next(r) >> rng_below(r, 64));
}

/* ---- probes ---- */
static void f64_str(char *buf, size_t n, double d) {
  if (isnan(d)) {
    snprintf(buf, n, "nan");
  } else {
    uint64_t b;
    memcpy(&b, &d, sizeof b);
    snprintf(buf, n, "%016llx", (unsigned long long)b);
  }
}

static void probe(bool engagement) {
  emit("count %u", API->event_count());
  PerformanceMetrics p = API->perf();
  char a[24], b[24], c[24], d[24];
  f64_str(a, sizeof a, p.current_fps);
  f64_str(b, sizeof b, p.min_fps);
  f64_str(c, sizeof c, p.max_fps);
  f64_str(d, sizeof d, p.gpu_utilization);
  emit("perf %s %s %s %s", a, b, c, d);
  emit("perf mem %llu %llu start %lld", (unsigned long long)p.memory_usage,
       (unsigned long long)p.peak_memory, (long long)p.session_start_time);
  g_n_probe += 2;
  if (engagement) {
    EngagementMetrics e = API->engagement();
    emit("eng %u %u %u %u %lld %lld", e.quests_completed, e.items_used, e.deaths,
         e.current_level, (long long)e.session_start_time, (long long)e.session_duration);
    g_n_probe++;
  }
}

/* ---- operations ---- */
enum {
  OP_INIT,
  OP_SHUTDOWN,
  OP_ENABLE,
  OP_OFFLINE,
  OP_EVENT,
  OP_EVENT_BURST,
  OP_ACTION,
  OP_METRIC,
  OP_ERROR,
  OP_SESSION_START,
  OP_SESSION_END,
  OP_SESSION_UPDATE,
  OP_FPS,
  OP_MEMORY,
  OP_GPU,
  OP_QUEST,
  OP_ITEM,
  OP_DEATH,
  OP_LEVEL,
  OP_HEATMAP,
  OP_HEATMAP_BURST,
  OP_UPLOAD,
  OP_OFFLINE_CACHE,
  OP_AB_INIT,
  OP_AB_CONVERSION,
  OP_AB_VARIANT,
  OP_COUNT
};

static const int WEIGHTS[OP_COUNT] = {
    3, 2, 3, 3, 10, 4, 4, 4, 3, 4, 4, 3, 6, 5, 5, 4, 4, 5, 3, 8, 1, 1, 2, 2, 2, 4};

typedef struct {
  int kind;
  const char *s1, *s2;
  double d;
  u64 u64v;
  u32 u32v;
  float x, y, z;
  int n;
  bool flag;
  bool engagement;
} Op;

static unsigned long long g_op_counts[OP_COUNT];

static void make_op(uint64_t *r, Op *op, int kind) {
  memset(op, 0, sizeof *op);
  op->kind = kind;
  op->engagement = rng_below(r, 2) == 0;
  op->flag = rng_below(r, 3) != 0;
  switch (kind) {
  case OP_INIT:
    op->s1 = pick_endpoint(r);
    break;
  case OP_EVENT:
  case OP_EVENT_BURST:
    op->s1 = pick_str(r);
    op->s2 = pick_params(r);
    op->n = kind == OP_EVENT ? 1 : 1 + (int)rng_below(r, 600);
    break;
  case OP_ACTION:
  case OP_ERROR:
    op->s1 = pick_str(r);
    op->s2 = pick_opt(r);
    break;
  case OP_METRIC:
    op->s1 = pick_str(r);
    op->d = pick_f64(r, 0.0);
    break;
  case OP_FPS:
    op->d = pick_f64(r, rng_below(r, 2) ? 30.0 : 60.0);
    break;
  case OP_GPU:
    op->d = pick_f64(r, 90.0);
    break;
  case OP_MEMORY:
    op->u64v = pick_u64(r);
    break;
  case OP_QUEST:
    op->s1 = pick_str(r);
    break;
  case OP_ITEM:
    op->s1 = pick_str(r);
    op->u32v = pick_u32(r);
    break;
  case OP_DEATH:
    op->s1 = pick_str(r);
    /* fall through */
  case OP_HEATMAP:
  case OP_HEATMAP_BURST:
    if (kind != OP_DEATH)
      op->s1 = pick_heatmap(r);
    op->x = pick_f32(r);
    op->y = pick_f32(r);
    op->z = pick_f32(r);
    op->n = kind == OP_HEATMAP_BURST ? 1 + (int)rng_below(r, 2000) : 1;
    break;
  case OP_LEVEL:
    op->u32v = pick_u32(r);
    break;
  case OP_AB_INIT:
  case OP_AB_CONVERSION:
    op->s1 = pick_str(r);
    op->s2 = pick_str(r);
    break;
  case OP_AB_VARIANT:
    op->s1 = pick_opt(r);
    op->n = 1 + (int)rng_below(r, 24);
    break;
  default:
    break;
  }
}

static void run_op(const Op *op) {
  switch (op->kind) {
  case OP_INIT: {
    bool ok = API->init(op->s1);
    emit("ret init %d", ok);
    g_n_ret++;
    break;
  }
  case OP_SHUTDOWN:
    API->shutdown();
    break;
  case OP_ENABLE:
    API->set_enabled(op->flag);
    break;
  case OP_OFFLINE:
    API->set_offline(!op->flag);
    break;
  case OP_EVENT:
  case OP_EVENT_BURST:
    for (int i = 0; i < op->n; i++)
      API->track_event(op->s1, op->s2);
    break;
  case OP_ACTION:
    API->player_action(op->s1, op->s2);
    break;
  case OP_METRIC:
    API->perf_metric(op->s1, op->d);
    break;
  case OP_ERROR:
    API->error(op->s1, op->s2);
    break;
  case OP_SESSION_START:
    API->session_start();
    break;
  case OP_SESSION_END:
    API->session_end();
    break;
  case OP_SESSION_UPDATE:
    API->session_update();
    break;
  case OP_FPS:
    API->fps(op->d);
    break;
  case OP_MEMORY:
    API->memory(op->u64v);
    break;
  case OP_GPU:
    API->gpu(op->d);
    break;
  case OP_QUEST:
    API->quest(op->s1);
    break;
  case OP_ITEM:
    API->item(op->s1, op->u32v);
    break;
  case OP_DEATH:
    API->death(op->s1, op->x, op->y, op->z);
    break;
  case OP_LEVEL:
    API->level_up(op->u32v);
    break;
  case OP_HEATMAP:
  case OP_HEATMAP_BURST:
    for (int i = 0; i < op->n; i++)
      API->heatmap(op->s1, op->x + (float)i, op->y, op->z);
    break;
  case OP_UPLOAD: {
    bool ok = API->upload();
    emit("ret upload %d", ok);
    g_n_ret++;
    break;
  }
  case OP_OFFLINE_CACHE:
    API->offline_cache();
    break;
  case OP_AB_INIT:
    API->ab_init(op->s1, op->s2);
    break;
  case OP_AB_CONVERSION:
    API->ab_conversion(op->s1, op->s2);
    break;
  case OP_AB_VARIANT: {
    char buf[24];
    memset(buf, '#', sizeof buf);
    bool ok = API->ab_variant(op->s1, buf, (size_t)op->n);
    char hex[2 * sizeof buf + 1];
    for (size_t i = 0; i < sizeof buf; i++)
      snprintf(hex + 2 * i, 3, "%02x", (unsigned char)buf[i]);
    emit("ret variant %d size=%d %s", ok, op->n, hex);
    g_n_ret++;
    break;
  }
  }
  probe(op->engagement);
}

static int g_shown;

static int compare_op(int seed, int opi, int kind) {
  Stream *a = &g_streams[0], *b = &g_streams[1];
  int bad = a->overflow || b->overflow || a->n != b->n;
  int first = -1;
  int n = a->n < b->n ? a->n : b->n;
  for (int i = 0; i < n; i++) {
    if (strcmp(a->ev[i], b->ev[i]) != 0) {
      bad = 1;
      first = i;
      break;
    }
  }
  if (bad && g_shown < 3) {
    g_shown++;
    printf("MISMATCH seed=%d op=%d kind=%d events C=%d Rust=%d overflow=%d/%d\n", seed, opi, kind,
           a->n, b->n, a->overflow, b->overflow);
    if (first < 0)
      first = n;
    for (int i = first > 2 ? first - 2 : 0; i < first + 3; i++) {
      printf("  [%d] C:    %s\n", i, i < a->n ? a->ev[i] : "-");
      printf("  [%d] Rust: %s\n", i, i < b->n ? b->ev[i] : "-");
    }
  }
  return bad;
}

static unsigned long long g_events;

static int run_both(int seed, int opi, const Op *op) {
  for (int side = 0; side < 2; side++) {
    g_side = side;
    g_streams[side].n = 0;
    g_streams[side].overflow = 0;
    run_op(op);
  }
  g_events += (unsigned long long)g_streams[0].n;
  g_op_counts[op->kind]++;
  return compare_op(seed, opi, op->kind);
}

static int g_max_count, g_full_heat_seen;

static int run_seed(int seed, int *ops) {
  uint64_t r = 0xA11A17C5ull ^ ((uint64_t)seed * 0x100000001B3ull);
  int64_t start = (int64_t)(rng_next(&r) & 0xFFFFFFFFFull) - 0x7FFFFFFFFll;
  g_clock[0] = g_clock[1] = start;
  g_clock_rng[0] = g_clock_rng[1] = rng_next(&r);
  g_clock_mode = seed % 5 == 4 ? 3 : (int)rng_below(&r, 4);

  int mism = 0, n = 0;
  Op op;
  if (seed != 0) {
    /* Reset: shutdown, then init on most seeds. Compared like any op. */
    make_op(&r, &op, OP_SHUTDOWN);
    mism += run_both(seed, n++, &op);
    if (rng_below(&r, 5) != 0) {
      make_op(&r, &op, OP_INIT);
      mism += run_both(seed, n++, &op);
    }
  }
  int total = 0;
  for (int k = 0; k < OP_COUNT; k++)
    total += WEIGHTS[k];
  for (int i = 0; i < OPS; i++) {
    int t = (int)rng_below(&r, (uint32_t)total), k = 0;
    while (t >= WEIGHTS[k]) {
      t -= WEIGHTS[k];
      k++;
    }
    /* Seed 0 runs its first 40 ops on the never-initialized tracker. */
    if (seed == 0 && i < 40 && k == OP_INIT)
      k = OP_SESSION_UPDATE;
    make_op(&r, &op, k);
    mism += run_both(seed, n++, &op);
    g_side = 0;
    u32 c = c_ref_analytics_get_event_count();
    if ((int)c > g_max_count)
      g_max_count = (int)c;
  }
  /* The 16-heatmap cap: a fresh name must not be stored once all are taken. */
  make_op(&r, &op, OP_HEATMAP);
  op.s1 = "parity_probe_heatmap";
  mism += run_both(seed, n++, &op);
  for (int i = 0; i < g_streams[0].n; i++)
    if (strncmp(g_streams[0].ev[i], "time", 4) == 0)
      goto stored;
  g_full_heat_seen++;
stored:
  *ops = n;
  return mism;
}

int main(void) {
  fill(g_s127, 127, 'A');
  fill(g_s128, 128, 'B');
  fill(g_s200, 200, 'C');
  fill(g_s254, 254, 'D');
  fill(g_s255, 255, 'E');
  fill(g_s256, 256, 'F');
  fill(g_s400, 400, 'G');
  fill(g_h63, 63, 'h');
  fill(g_h64, 64, 'i');
  fill(g_h70, 70, 'j');
  for (int i = 0; i < 20; i++)
    snprintf(g_hnames[i], sizeof g_hnames[i], "h%d", i);

  int ops = 0, mism = 0;
  for (int seed = 0; seed < SEEDS; seed++) {
    int o = 0;
    mism += run_seed(seed, &o);
    ops += o;
  }
  printf("analytics_parity: %d seeds, %d ops, %llu events per side compared (%llu log, %llu "
         "time, %llu return, %llu probe)\n",
         SEEDS, ops, g_events, g_n_log / 2, g_n_time / 2, g_n_ret / 2, g_n_probe / 2);
  printf("analytics_parity: max event count %d (cap 1024), %d seed(s) ended with the heatmap "
         "table full or the tracker gated\n",
         g_max_count, g_full_heat_seen);
  printf("analytics_parity: ops by kind:");
  for (int k = 0; k < OP_COUNT; k++)
    printf(" %llu", g_op_counts[k]);
  printf("\n");
  printf("analytics_parity: %d mismatching op(s)\n", mism);
  int fail = mism != 0 || g_max_count != 1024;
  if (fail && !PARITY_REPORT_ONLY) {
    printf("analytics_parity: FAILED\n");
    return 1;
  }
  printf("analytics_parity: %s\n", fail ? "differences reported (report only)" : "PASSED");
  return 0;
}
