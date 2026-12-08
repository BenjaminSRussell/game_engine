/*
 * server_perf_tracker_parity_test.c
 *
 * Runs the original C server performance tracker
 * (src/engine/network/server_performance_tracker.c, built with
 * -ffp-contract=off) and the Rust port (libengine_rs,
 * rust/engine_net_perf) side by side through the same random operation
 * sequences: init (valid and invalid sizes, NULL), shutdown, start, stop,
 * update with the clock moving forward, standing still and going back,
 * submitted samples (NaN, infinite, negative and huge values) and platform
 * sampling, thresholds (NaN, inverted), intervals, callbacks (including
 * callbacks that change thresholds or clear alerts mid-evaluation), alert and
 * history queries, averages, the printed reports and the CSV export.
 *
 * After every call it compares the return value, the whole tracker (every
 * history slot and alert byte for byte), every callback and its arguments,
 * every log line and how many times each side read the engine clock.
 *
 * On macOS the driver also defines sysctlbyname, host_processor_info,
 * host_statistics64, host_page_size and vm_deallocate, so the platform CPU
 * and memory samplers read the same (random, sometimes failing) values on
 * both sides. On Linux both sides log a warning and report no platform data.
 */

#include "network/server_performance_tracker.h"
#include "include/core/logger.h"

#include <math.h>
#include <stdarg.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#ifdef __APPLE__
#include <dlfcn.h>
#include <mach/mach.h>
#include <sys/sysctl.h>
#endif

#ifndef PARITY_REPORT_ONLY
#define PARITY_REPORT_ONLY 0
#endif

typedef ServerPerformanceTracker Tracker;
typedef ServerPerformanceMetrics Metrics;

/* ---- the original C implementation, renamed by the build ---- */
bool c_ref_platform_get_cpu_usage(float *, u32 *, u32 *);
bool c_ref_platform_get_memory_usage(u64 *, u64 *, u64 *);
bool c_ref_platform_get_network_stats(u32 *, u32 *, u32 *, u32 *, float *);
bool c_ref_platform_get_process_time(float *, float *);
bool c_ref_server_perf_tracker_init(Tracker *, u32, u32);
void c_ref_server_perf_tracker_shutdown(Tracker *);
bool c_ref_server_perf_tracker_start(Tracker *);
void c_ref_server_perf_tracker_stop(Tracker *);
void c_ref_server_perf_tracker_update(Tracker *);
void c_ref_server_perf_collect_cpu_metrics(Tracker *);
void c_ref_server_perf_collect_memory_metrics(Tracker *);
void c_ref_server_perf_collect_network_metrics(Tracker *);
void c_ref_server_perf_collect_server_metrics(Tracker *);
void c_ref_server_perf_submit_metrics(Tracker *, const Metrics *);
bool c_ref_server_perf_is_healthy(const Tracker *);
AlertLevel c_ref_server_perf_get_worst_alert_level(const Tracker *);
u32 c_ref_server_perf_get_active_alert_count(const Tracker *);
const Metrics *c_ref_server_perf_get_current_metrics(const Tracker *);
const Metrics *c_ref_server_perf_get_metrics_at_time(const Tracker *, u32);
const Metrics *c_ref_server_perf_get_average_metrics(const Tracker *, u32);
float c_ref_server_perf_get_average_cpu_usage(const Tracker *, u32);
float c_ref_server_perf_get_average_memory_usage(const Tracker *, u32);
float c_ref_server_perf_get_average_latency(const Tracker *, u32);
void c_ref_server_perf_set_thresholds(Tracker *, const PerformanceThresholds *);
PerformanceThresholds c_ref_server_perf_get_default_thresholds(void);
const PerformanceAlert *c_ref_server_perf_get_alerts(const Tracker *, u32 *);
void c_ref_server_perf_clear_alerts(Tracker *);
void c_ref_server_perf_set_update_interval(Tracker *, u32);
void c_ref_server_perf_set_callbacks(Tracker *,
                                     void (*)(const PerformanceAlert *),
                                     void (*)(const PerformanceAlert *),
                                     void (*)(const char *));
void c_ref_server_perf_print_metrics(const Metrics *);
void c_ref_server_perf_print_summary(const Tracker *);
void c_ref_server_perf_export_to_csv(const Tracker *, const char *);

/* ---- comparison bookkeeping ---- */
static uint32_t g_rng = 1;
static unsigned long g_checks, g_fail;
static uint32_t g_seed, g_step;
static const char *g_op = "";

static uint32_t rnd(void) {
  uint32_t x = g_rng;
  x ^= x << 13;
  x ^= x >> 17;
  x ^= x << 5;
  return g_rng = x;
}

static uint32_t below(uint32_t n) { return n ? rnd() % n : 0; }

static float rnd_float(float lo, float hi) {
  return lo + (hi - lo) * (float)(rnd() & 0xFFFFFF) / 16777216.0f;
}

static void report(const char *what, unsigned long long c,
                   unsigned long long r) {
  g_fail++;
  if (g_fail <= 30)
    fprintf(stderr, "MISMATCH seed %u step %u (%s) %s: C %llu, Rust %llu\n",
            g_seed, g_step, g_op, what, c, r);
}

static void same_u64(unsigned long long c, unsigned long long r,
                     const char *what) {
  g_checks++;
  if (c != r)
    report(what, c, r);
}

/* Floats match bit for bit, except that any NaN matches any NaN: with two
 * NaN operands x86 returns the first, and gcc and LLVM may order the
 * operands of a commutative operation differently. */
static void same_float(float c, float r, const char *what) {
  uint32_t bc, br;
  memcpy(&bc, &c, 4);
  memcpy(&br, &r, 4);
  g_checks++;
  if (isnan(c) && isnan(r))
    return;
  if (bc != br)
    report(what, bc, br);
}

static void same_str(const char *c, const char *r, const char *what) {
  g_checks++;
  if ((c == NULL) != (r == NULL) || (c && strcmp(c, r) != 0)) {
    report(what, c ? strlen(c) : 0, r ? strlen(r) : 0);
    if (g_fail <= 30)
      fprintf(stderr, "  C: \"%s\"\n  Rust: \"%s\"\n", c ? c : "(null)",
              r ? r : "(null)");
  }
}

/* ---- the shared logger, clock and callbacks ---- */
enum { SIDE_C = 0, SIDE_RUST = 1 };
static int g_side = SIDE_C;

typedef struct {
  uint64_t log_hash, cb_hash, sys_hash;
  uint32_t logs, clock_reads, callbacks;
  char first_log[200];
  char trace[256]; /* platform calls in order, for diagnosis */
} Record;
static Record g_rec[2];

static void trace_call(Record *r, const char *name) {
  size_t n = strlen(r->trace);
  if (n < sizeof r->trace)
    snprintf(r->trace + n, sizeof r->trace - n, "%s;", name);
}

/* Same, with the argument value that is hashed. */
static void trace_arg(Record *r, const char *name, unsigned long long v) {
  size_t n = strlen(r->trace);
  if (n < sizeof r->trace)
    snprintf(r->trace + n, sizeof r->trace - n, "%s(%llu);", name, v);
}

static uint64_t fnv(uint64_t h, const void *p, size_t n) {
  const uint8_t *b = p;
  for (size_t i = 0; i < n; i++)
    h = (h ^ b[i]) * 1099511628211ull;
  return h;
}

static uint64_t fnv_float(uint64_t h, float f) {
  if (isnan(f))
    f = NAN;
  return fnv(h, &f, sizeof f);
}

void unified_logger_log(LogLevel level, LogCategory category, const char *file,
                        int line, const char *function, const char *format,
                        ...) {
  (void)file;
  (void)line;
  (void)function;
  char text[512];
  va_list ap;
  va_start(ap, format);
  vsnprintf(text, sizeof text, format, ap);
  va_end(ap);
  Record *rec = &g_rec[g_side];
  int fields[2] = {(int)level, (int)category};
  rec->log_hash = fnv(rec->log_hash, fields, sizeof fields);
  rec->log_hash = fnv(rec->log_hash, text, strlen(text) + 1);
  if (rec->logs++ == 0) {
    size_t n = strlen(text);
    if (n >= sizeof rec->first_log)
      n = sizeof rec->first_log - 1;
    memcpy(rec->first_log, text, n);
    rec->first_log[n] = '\0';
  }
}

static uint64_t g_now_ms;

u64 get_current_time_ms(void) {
  g_rec[g_side].clock_reads++;
  return g_now_ms;
}

/* Each side's tracker, so a callback can act on its own side. */
static Tracker *g_trk[2];

/* What the callbacks do this step (the same on both sides): 0 nothing,
 * 1 install g_cb_thresholds, 2 clear the alerts, 3 drop the callbacks. Only
 * the first callback of a side acts. */
static int g_cb_action;
static PerformanceThresholds g_cb_thresholds;

static void cb_act(void) {
  Record *rec = &g_rec[g_side];
  if (rec->callbacks++ != 0 || g_cb_action == 0)
    return;
  Tracker *t = g_trk[g_side];
  switch (g_cb_action) {
  case 1:
    if (g_side == SIDE_C)
      c_ref_server_perf_set_thresholds(t, &g_cb_thresholds);
    else
      server_perf_set_thresholds(t, &g_cb_thresholds);
    break;
  case 2:
    if (g_side == SIDE_C)
      c_ref_server_perf_clear_alerts(t);
    else
      server_perf_clear_alerts(t);
    break;
  default:
    if (g_side == SIDE_C)
      c_ref_server_perf_set_callbacks(t, NULL, NULL, NULL);
    else
      server_perf_set_callbacks(t, NULL, NULL, NULL);
    break;
  }
}

static void hash_alert(int kind, const PerformanceAlert *a) {
  Record *rec = &g_rec[g_side];
  rec->cb_hash = fnv(rec->cb_hash, &kind, sizeof kind);
  rec->cb_hash = fnv(rec->cb_hash, &a->level, sizeof a->level);
  rec->cb_hash = fnv(rec->cb_hash, a->message, sizeof a->message);
  rec->cb_hash = fnv(rec->cb_hash, &a->timestamp_ms, sizeof a->timestamp_ms);
  rec->cb_hash =
      fnv(rec->cb_hash, a->metric_name,
          a->metric_name ? strlen(a->metric_name) + 1 : 0);
  rec->cb_hash = fnv_float(rec->cb_hash, a->current_value);
  rec->cb_hash = fnv_float(rec->cb_hash, a->threshold_value);
}

static void on_warning(const PerformanceAlert *a) {
  hash_alert(1, a);
  cb_act();
}

static void on_critical(const PerformanceAlert *a) {
  hash_alert(2, a);
  cb_act();
}

static void on_recovery(const char *name) {
  Record *rec = &g_rec[g_side];
  int kind = 3;
  rec->cb_hash = fnv(rec->cb_hash, &kind, sizeof kind);
  rec->cb_hash = fnv(rec->cb_hash, name, name ? strlen(name) + 1 : 0);
  cb_act();
}

/* ---- macOS: the platform samplers read these instead of the kernel ---- */
#ifdef __APPLE__
static struct {
  int ncpu_rc;
  natural_t ncpu;
  kern_return_t proc_rc;
  mach_msg_type_number_t proc_msg_count;
  kern_return_t vm_rc;
  natural_t free_count, active_count, inactive_count, wire_count;
  vm_size_t page_size;
} g_fake;
static integer_t g_proc_buffer[64];

int sysctlbyname(const char *name, void *oldp, size_t *oldlenp, void *newp,
                 size_t newlen) {
  if (name && strcmp(name, "hw.ncpu") == 0 && newp == NULL) {
    Record *rec = &g_rec[g_side];
    trace_arg(rec, "sysctl", oldlenp ? (unsigned long long)*oldlenp : 0ull);
    rec->sys_hash = fnv(rec->sys_hash, "ncpu", 4);
    rec->sys_hash = fnv(rec->sys_hash, oldlenp, sizeof *oldlenp);
    if (g_fake.ncpu_rc != 0)
      return -1;
    if (oldp && oldlenp && *oldlenp >= sizeof(natural_t))
      memcpy(oldp, &g_fake.ncpu, sizeof(natural_t));
    return 0;
  }
  int (*real)(const char *, void *, size_t *, void *, size_t) =
      (int (*)(const char *, void *, size_t *, void *, size_t))dlsym(
          RTLD_NEXT, "sysctlbyname");
  return real(name, oldp, oldlenp, newp, newlen);
}

kern_return_t host_processor_info(host_t host, processor_flavor_t flavor,
                                  natural_t *out_processor_count,
                                  processor_info_array_t *out_processor_info,
                                  mach_msg_type_number_t *out_processor_infoCnt) {
  (void)host;
  Record *rec = &g_rec[g_side];
  trace_arg(rec, "proc_info", (unsigned long long)flavor);
  rec->sys_hash = fnv(rec->sys_hash, "proc", 4);
  rec->sys_hash = fnv(rec->sys_hash, &flavor, sizeof flavor);
  if (g_fake.proc_rc != KERN_SUCCESS)
    return g_fake.proc_rc;
  *out_processor_count = g_fake.ncpu;
  *out_processor_info = g_proc_buffer;
  *out_processor_infoCnt = g_fake.proc_msg_count;
  return KERN_SUCCESS;
}

kern_return_t vm_deallocate(vm_map_t target_task, vm_address_t address,
                            vm_size_t size) {
  if (address == (vm_address_t)g_proc_buffer) {
    Record *rec = &g_rec[g_side];
    trace_arg(rec, "dealloc", (unsigned long long)size);
    rec->sys_hash = fnv(rec->sys_hash, "free", 4);
    rec->sys_hash = fnv(rec->sys_hash, &size, sizeof size);
    return KERN_SUCCESS;
  }
  kern_return_t (*real)(vm_map_t, vm_address_t, vm_size_t) =
      (kern_return_t(*)(vm_map_t, vm_address_t, vm_size_t))dlsym(
          RTLD_NEXT, "vm_deallocate");
  return real(target_task, address, size);
}

kern_return_t host_statistics64(host_t host_priv, host_flavor_t flavor,
                                host_info64_t host_info64_out,
                                mach_msg_type_number_t *host_info64_outCnt) {
  (void)host_priv;
  Record *rec = &g_rec[g_side];
  trace_arg(rec, "stat64", (unsigned long long)flavor * 1000ull + (host_info64_outCnt ? (unsigned long long)*host_info64_outCnt : 0ull));
  rec->sys_hash = fnv(rec->sys_hash, "stat", 4);
  rec->sys_hash = fnv(rec->sys_hash, &flavor, sizeof flavor);
  rec->sys_hash = fnv(rec->sys_hash, host_info64_outCnt,
                      sizeof *host_info64_outCnt);
  if (g_fake.vm_rc != KERN_SUCCESS)
    return g_fake.vm_rc;
  vm_statistics64_data_t stats;
  memset(&stats, 0, sizeof stats);
  stats.free_count = g_fake.free_count;
  stats.active_count = g_fake.active_count;
  stats.inactive_count = g_fake.inactive_count;
  stats.wire_count = g_fake.wire_count;
  size_t n = (size_t)*host_info64_outCnt * sizeof(integer_t);
  memcpy(host_info64_out, &stats, n < sizeof stats ? n : sizeof stats);
  return KERN_SUCCESS;
}

kern_return_t host_page_size(host_t host, vm_size_t *out_page_size) {
  (void)host;
  Record *rec = &g_rec[g_side];
  trace_call(rec, "page_size");
  rec->sys_hash = fnv(rec->sys_hash, "page", 4);
  *out_page_size = g_fake.page_size;
  return KERN_SUCCESS;
}

static void randomize_platform(void) {
  static const vm_size_t pages[] = {4096, 16384, 65536};
  g_fake.ncpu_rc = below(10) == 0 ? -1 : 0;
  g_fake.ncpu = below(4) ? 1 + below(64) : rnd();
  g_fake.proc_rc = below(10) == 0 ? KERN_FAILURE : KERN_SUCCESS;
  g_fake.proc_msg_count = below(64);
  g_fake.vm_rc = below(10) == 0 ? KERN_FAILURE : KERN_SUCCESS;
  g_fake.free_count = below(3) ? below(1u << 20) : rnd();
  g_fake.active_count = below(3) ? below(1u << 20) : rnd();
  g_fake.inactive_count = below(3) ? below(1u << 20) : rnd();
  g_fake.wire_count = below(3) ? below(1u << 20) : rnd();
  g_fake.page_size = pages[below(3)];
}
#else
static void randomize_platform(void) {}
#endif

/* ---- comparing whole trackers ---- */
static void compare_records(void) {
  same_u64(g_rec[0].clock_reads, g_rec[1].clock_reads, "clock reads");
  same_u64(g_rec[0].logs, g_rec[1].logs, "log lines");
  same_u64(g_rec[0].callbacks, g_rec[1].callbacks, "callbacks");
  same_u64(g_rec[0].cb_hash, g_rec[1].cb_hash, "callback arguments");
  if (g_rec[0].sys_hash != g_rec[1].sys_hash && g_fail < 30)
    fprintf(stderr, "  C calls: %s\n  Rust calls: %s\n", g_rec[0].trace, g_rec[1].trace);
  same_u64(g_rec[0].sys_hash, g_rec[1].sys_hash, "platform calls");
  g_checks++;
  if (g_rec[0].log_hash != g_rec[1].log_hash) {
    report("log text", g_rec[0].log_hash, g_rec[1].log_hash);
    if (g_fail <= 30)
      fprintf(stderr, "  first C log: \"%s\"\n  first Rust log: \"%s\"\n",
              g_rec[0].first_log, g_rec[1].first_log);
  }
}

#define BOTH(CALL_C, CALL_R)                                                   \
  do {                                                                         \
    memset(g_rec, 0, sizeof g_rec);                                            \
    g_side = SIDE_C;                                                           \
    CALL_C;                                                                    \
    g_side = SIDE_RUST;                                                        \
    CALL_R;                                                                    \
    g_side = SIDE_C;                                                           \
    compare_records();                                                         \
  } while (0)

static void compare_metrics(const Metrics *c, const Metrics *r,
                            const char *what) {
  g_checks++;
  if ((c == NULL) != (r == NULL)) {
    report(what, c != NULL, r != NULL);
    return;
  }
  if (!c)
    return;
#define U(f) same_u64(c->f, r->f, #f)
#define F(f) same_float(c->f, r->f, #f)
  F(cpu_usage_percent);
  U(cpu_cores_available);
  U(cpu_cores_active);
  U(total_memory_mb);
  U(used_memory_mb);
  U(available_memory_mb);
  F(memory_usage_percent);
  F(network_latency_ms);
  U(packets_sent_per_second);
  U(packets_received_per_second);
  U(bytes_sent_per_second);
  U(bytes_received_per_second);
  U(active_connections);
  U(max_connections);
  F(tick_rate);
  F(tick_time_ms);
  U(entities_processed_per_tick);
  U(network_events_processed_per_tick);
  F(server_load_percentage);
  U(is_performance_healthy);
  U(performance_warnings);
  U(timestamp_ms);
#undef U
#undef F
}

static void compare_thresholds(const PerformanceThresholds *c,
                               const PerformanceThresholds *r) {
  g_checks++;
  if (memcmp(c, r, sizeof *c) != 0)
    report("thresholds", 0, 1);
}

static void compare_alert(const PerformanceAlert *c,
                          const PerformanceAlert *r) {
  same_u64(c->level, r->level, "alert level");
  g_checks++;
  if (memcmp(c->message, r->message, sizeof c->message) != 0)
    report("alert message bytes", 0, 1);
  same_u64(c->timestamp_ms, r->timestamp_ms, "alert timestamp");
  same_str(c->metric_name, r->metric_name, "alert metric");
  same_float(c->current_value, r->current_value, "alert value");
  same_float(c->threshold_value, r->threshold_value, "alert threshold");
}

static void compare_trackers(void) {
  const Tracker *c = g_trk[0], *r = g_trk[1];
  compare_metrics(&c->current_metrics, &r->current_metrics, "current");
  same_u64(c->history.metrics != NULL, r->history.metrics != NULL,
           "history allocated");
  same_u64(c->history.capacity, r->history.capacity, "history capacity");
  same_u64(c->history.count, r->history.count, "history count");
  same_u64(c->history.current_index, r->history.current_index,
           "history index");
  same_u64(c->history.is_circular, r->history.is_circular, "circular");
  if (c->history.metrics && r->history.metrics &&
      c->history.capacity == r->history.capacity)
    for (u32 i = 0; i < c->history.capacity; i++)
      compare_metrics(&c->history.metrics[i], &r->history.metrics[i],
                      "history slot");
  compare_thresholds(&c->thresholds, &r->thresholds);
  same_u64(c->alerts != NULL, r->alerts != NULL, "alerts allocated");
  same_u64(c->alert_capacity, r->alert_capacity, "alert capacity");
  same_u64(c->alert_count, r->alert_count, "alert count");
  if (c->alerts && r->alerts && c->alert_count == r->alert_count)
    for (u32 i = 0; i < c->alert_count && i < c->alert_capacity; i++)
      compare_alert(&c->alerts[i], &r->alerts[i]);
  same_u64(c->is_tracking, r->is_tracking, "tracking");
  same_u64(c->last_update_time_ms, r->last_update_time_ms, "last update");
  same_u64(c->update_interval_ms, r->update_interval_ms, "interval");
  same_u64((uintptr_t)c->on_warning, (uintptr_t)r->on_warning, "on_warning");
  same_u64((uintptr_t)c->on_critical, (uintptr_t)r->on_critical,
           "on_critical");
  same_u64((uintptr_t)c->on_recovery, (uintptr_t)r->on_recovery,
           "on_recovery");
  same_u64((uintptr_t)c->user_data, (uintptr_t)r->user_data, "user data");
  same_u64(c->use_submitted_metrics, r->use_submitted_metrics,
           "use submitted");
  compare_metrics(&c->submitted_metrics, &r->submitted_metrics, "submitted");
  same_u64(c->last_cpu_level, r->last_cpu_level, "last cpu level");
  same_u64(c->last_memory_level, r->last_memory_level, "last memory level");
  same_u64(c->last_latency_level, r->last_latency_level,
           "last latency level");
  same_u64(c->last_tick_level, r->last_tick_level, "last tick level");
}

/* ---- capturing stdout and files ---- */
/* glibc prints a NaN's sign; which NaN an operation returns is not part of
 * the contract (see same_float), so "-nan" counts as "nan". */
static void normalize_nan(char *s) {
  char *p;
  while ((p = strstr(s, "-nan")) != NULL)
    memmove(p, p + 1, strlen(p + 1) + 1);
}

static FILE *g_capture;
static int g_saved_stdout = -1;

static void capture_begin(void) {
  fflush(stdout);
  g_saved_stdout = dup(1);
  g_capture = tmpfile();
  dup2(fileno(g_capture), 1);
}

static void capture_end(char *buf, size_t cap) {
  fflush(stdout);
  dup2(g_saved_stdout, 1);
  close(g_saved_stdout);
  rewind(g_capture);
  size_t n = fread(buf, 1, cap - 1, g_capture);
  buf[n] = '\0';
  fclose(g_capture);
  normalize_nan(buf);
}

static char g_out[2][16384];

static void compare_text(const char *what) {
  same_str(g_out[0], g_out[1], what);
}

static char g_csv_path[256];
static char g_bad_path[256];

static void read_file(const char *path, char *buf, size_t cap) {
  FILE *fp = fopen(path, "rb");
  if (!fp) {
    strcpy(buf, "(no file)");
    return;
  }
  size_t n = fread(buf, 1, cap - 1, fp);
  buf[n] = '\0';
  fclose(fp);
  remove(path);
  normalize_nan(buf);
}

/* ---- inputs ---- */
static float special(float normal) {
  switch (below(40)) {
  case 0:
    return NAN;
  case 1:
    return INFINITY;
  case 2:
    return -INFINITY;
  case 3:
    return 0.0f;
  case 4:
    return -0.0f;
  case 5:
    return -normal;
  case 6:
    return normal * 1e30f;
  default:
    return normal;
  }
}

static u64 rnd_u64(void) {
  switch (below(4)) {
  case 0:
    return ((u64)rnd() << 32) | rnd();
  default:
    return below(1u << 16);
  }
}

static Metrics random_sample(void) {
  Metrics m;
  memset(&m, 0, sizeof m);
  m.cpu_usage_percent = special(rnd_float(0.0f, 110.0f));
  m.cpu_cores_available = below(64);
  m.cpu_cores_active = below(64);
  m.total_memory_mb = rnd_u64();
  m.used_memory_mb = rnd_u64();
  m.available_memory_mb = rnd_u64();
  m.memory_usage_percent = special(rnd_float(0.0f, 110.0f));
  m.network_latency_ms = special(rnd_float(0.0f, 160.0f));
  m.packets_sent_per_second = rnd();
  m.packets_received_per_second = below(5000);
  m.bytes_sent_per_second = rnd();
  m.bytes_received_per_second = below(1u << 20);
  m.active_connections = below(200);
  m.max_connections = below(200);
  m.tick_rate = special(rnd_float(0.0f, 120.0f));
  m.tick_time_ms = special(rnd_float(0.0f, 50.0f));
  m.entities_processed_per_tick = rnd();
  m.network_events_processed_per_tick = below(1000);
  m.server_load_percentage = special(rnd_float(0.0f, 100.0f));
  m.is_performance_healthy = below(2);
  m.performance_warnings = rnd();
  m.timestamp_ms = rnd_u64();
  return m;
}

static PerformanceThresholds random_thresholds(void) {
  PerformanceThresholds t = c_ref_server_perf_get_default_thresholds();
  float *f = &t.cpu_warning_threshold;
  for (int i = 0; i < 8; i++)
    if (below(2))
      f[i] = special(rnd_float(0.0f, 120.0f));
  return t;
}

/* ---- one random operation ---- */
static int g_inited; /* 0: memory never initialised */

static void do_init(void) {
  u32 h = below(12) == 0 ? 0 : 1 + below(12);
  u32 a = below(12) == 0 ? 0 : 1 + below(10);
  bool null_tracker = below(30) == 0;
  bool rc = false, rr = false;
  if (g_inited) {
    g_op = "shutdown before init";
    BOTH(c_ref_server_perf_tracker_shutdown(g_trk[0]),
         server_perf_tracker_shutdown(g_trk[1]));
  }
  g_op = "init";
  BOTH(rc = c_ref_server_perf_tracker_init(null_tracker ? NULL : g_trk[0], h,
                                           a),
       rr = server_perf_tracker_init(null_tracker ? NULL : g_trk[1], h, a));
  same_u64(rc, rr, "init");
  if (rc && rr)
    g_inited = 1;
}

static void step(void) {
  if (!g_inited) {
    do_init();
    return;
  }
  Tracker *tc = below(40) == 0 ? NULL : g_trk[0];
  Tracker *tr = tc ? g_trk[1] : NULL;
  uint32_t op = below(100);

  if (op < 3) {
    do_init();
  } else if (op < 5) {
    g_op = "shutdown";
    BOTH(c_ref_server_perf_tracker_shutdown(tc),
         server_perf_tracker_shutdown(tr));
  } else if (op < 10) {
    bool rc = false, rr = false;
    g_op = "start";
    BOTH(rc = c_ref_server_perf_tracker_start(tc),
         rr = server_perf_tracker_start(tr));
    same_u64(rc, rr, "start");
  } else if (op < 12) {
    g_op = "stop";
    BOTH(c_ref_server_perf_tracker_stop(tc), server_perf_tracker_stop(tr));
  } else if (op < 40) {
    switch (below(10)) {
    case 0:
      g_now_ms -= below(3000) < g_now_ms ? below(3000) : 0;
      break;
    case 1:
      break;
    case 2:
      g_now_ms += (u64)rnd() * 1000;
      break;
    default:
      g_now_ms += below(1500);
      break;
    }
    randomize_platform();
    g_cb_action = below(4) ? 0 : 1 + below(3);
    g_cb_thresholds = random_thresholds();
    g_op = "update";
    BOTH(c_ref_server_perf_tracker_update(tc),
         server_perf_tracker_update(tr));
  } else if (op < 52) {
    Metrics m = random_sample();
    bool null_sample = below(6) == 0;
    g_op = "submit";
    BOTH(c_ref_server_perf_submit_metrics(tc, null_sample ? NULL : &m),
         server_perf_submit_metrics(tr, null_sample ? NULL : &m));
  } else if (op < 56) {
    PerformanceThresholds t = random_thresholds();
    bool null_t = below(10) == 0;
    g_op = "set thresholds";
    BOTH(c_ref_server_perf_set_thresholds(tc, null_t ? NULL : &t),
         server_perf_set_thresholds(tr, null_t ? NULL : &t));
  } else if (op < 59) {
    static const u32 intervals[] = {0, 1, 100, 1000, 5000, 0xFFFFFFFFu};
    u32 ms = intervals[below(6)];
    g_op = "set interval";
    BOTH(c_ref_server_perf_set_update_interval(tc, ms),
         server_perf_set_update_interval(tr, ms));
  } else if (op < 62) {
    uint32_t mask = below(8);
    g_op = "set callbacks";
    BOTH(c_ref_server_perf_set_callbacks(tc, mask & 1 ? on_warning : NULL,
                                         mask & 2 ? on_critical : NULL,
                                         mask & 4 ? on_recovery : NULL),
         server_perf_set_callbacks(tr, mask & 1 ? on_warning : NULL,
                                   mask & 2 ? on_critical : NULL,
                                   mask & 4 ? on_recovery : NULL));
  } else if (op < 64) {
    g_op = "clear alerts";
    BOTH(c_ref_server_perf_clear_alerts(tc), server_perf_clear_alerts(tr));
  } else if (op < 68) {
    randomize_platform();
    uint32_t which = below(4);
    g_op = "collect";
    switch (which) {
    case 0:
      BOTH(c_ref_server_perf_collect_cpu_metrics(tc),
           server_perf_collect_cpu_metrics(tr));
      break;
    case 1:
      BOTH(c_ref_server_perf_collect_memory_metrics(tc),
           server_perf_collect_memory_metrics(tr));
      break;
    case 2:
      BOTH(c_ref_server_perf_collect_network_metrics(tc),
           server_perf_collect_network_metrics(tr));
      break;
    default:
      BOTH(c_ref_server_perf_collect_server_metrics(tc),
           server_perf_collect_server_metrics(tr));
      break;
    }
  } else if (op < 76) {
    g_op = "queries";
    bool hc = false, hr = false;
    AlertLevel wc = 0, wr = 0;
    u32 nc = 0, nr = 0;
    const Metrics *mc = NULL, *mr = NULL;
    BOTH(hc = c_ref_server_perf_is_healthy(tc),
         hr = server_perf_is_healthy(tr));
    same_u64(hc, hr, "healthy");
    BOTH(wc = c_ref_server_perf_get_worst_alert_level(tc),
         wr = server_perf_get_worst_alert_level(tr));
    same_u64(wc, wr, "worst alert");
    BOTH(nc = c_ref_server_perf_get_active_alert_count(tc),
         nr = server_perf_get_active_alert_count(tr));
    same_u64(nc, nr, "alert count");
    BOTH(mc = c_ref_server_perf_get_current_metrics(tc),
         mr = server_perf_get_current_metrics(tr));
    same_u64(mc == NULL, mr == NULL, "current is NULL");
    same_u64(mc ? (uintptr_t)mc - (uintptr_t)tc : 0,
             mr ? (uintptr_t)mr - (uintptr_t)tr : 0, "current offset");
    u32 cap = tc ? tc->history.capacity : 4;
    u32 idx = below(cap + 2);
    BOTH(mc = c_ref_server_perf_get_metrics_at_time(tc, idx),
         mr = server_perf_get_metrics_at_time(tr, idx));
    compare_metrics(mc, mr, "metrics at time");
    if (mc && mr)
      same_u64(mc - tc->history.metrics, mr - tr->history.metrics,
               "slot index");
    u32 alert_n_c = 7, alert_n_r = 7;
    const PerformanceAlert *ac = NULL, *ar = NULL;
    bool null_count = below(8) == 0;
    BOTH(ac = c_ref_server_perf_get_alerts(tc, null_count ? NULL : &alert_n_c),
         ar = server_perf_get_alerts(tr, null_count ? NULL : &alert_n_r));
    same_u64(alert_n_c, alert_n_r, "get alerts count");
    same_u64(ac == NULL, ar == NULL, "alerts NULL");
    if (ac && ar && tc && ac == tc->alerts)
      same_u64(1, ar == tr->alerts, "alerts pointer");
  } else if (op < 84) {
    g_op = "averages";
    u32 n = below(3) == 0 ? 0 : below(16);
    const Metrics *ac = NULL, *ar = NULL;
    float fc = 0, fr = 0;
    BOTH(ac = c_ref_server_perf_get_average_metrics(tc, n),
         ar = server_perf_get_average_metrics(tr, n));
    compare_metrics(ac, ar, "average metrics");
    free((void *)ac);
    free((void *)ar);
    BOTH(fc = c_ref_server_perf_get_average_cpu_usage(tc, n),
         fr = server_perf_get_average_cpu_usage(tr, n));
    same_float(fc, fr, "average cpu");
    BOTH(fc = c_ref_server_perf_get_average_memory_usage(tc, n),
         fr = server_perf_get_average_memory_usage(tr, n));
    same_float(fc, fr, "average memory");
    BOTH(fc = c_ref_server_perf_get_average_latency(tc, n),
         fr = server_perf_get_average_latency(tr, n));
    same_float(fc, fr, "average latency");
  } else if (op < 86) {
    g_op = "default thresholds";
    PerformanceThresholds dc, dr;
    BOTH(dc = c_ref_server_perf_get_default_thresholds(),
         dr = server_perf_get_default_thresholds());
    compare_thresholds(&dc, &dr);
  } else if (op < 90) {
    randomize_platform();
    g_op = "platform";
    float uc = -1, ur = -1, xc = -1, xr = -1;
    u32 ac = 9, ar = 9, bc = 9, br = 9, cc = 9, cr = 9, dc = 9, dr = 9;
    u64 tc64 = 9, tr64 = 9, uc64 = 9, ur64 = 9, vc64 = 9, vr64 = 9;
    bool rc = false, rr = false;
    bool null_arg = below(6) == 0;
    switch (below(4)) {
    case 0:
      BOTH(rc = c_ref_platform_get_cpu_usage(null_arg ? NULL : &uc, &ac, &bc),
           rr = platform_get_cpu_usage(null_arg ? NULL : &ur, &ar, &br));
      break;
    case 1:
      BOTH(rc = c_ref_platform_get_memory_usage(&tc64, null_arg ? NULL : &uc64,
                                                &vc64),
           rr = platform_get_memory_usage(&tr64, null_arg ? NULL : &ur64,
                                          &vr64));
      break;
    case 2:
      BOTH(rc = c_ref_platform_get_network_stats(&ac, &bc, &cc, &dc,
                                                 null_arg ? NULL : &uc),
           rr = platform_get_network_stats(&ar, &br, &cr, &dr,
                                           null_arg ? NULL : &ur));
      break;
    default:
      BOTH(rc = c_ref_platform_get_process_time(&uc, null_arg ? NULL : &xc),
           rr = platform_get_process_time(&ur, null_arg ? NULL : &xr));
      break;
    }
    same_u64(rc, rr, "platform rc");
    same_float(uc, ur, "platform float");
    same_float(xc, xr, "platform float 2");
    same_u64(ac, ar, "platform u32 a");
    same_u64(bc, br, "platform u32 b");
    same_u64(cc, cr, "platform u32 c");
    same_u64(dc, dr, "platform u32 d");
    same_u64(tc64, tr64, "platform total");
    same_u64(uc64, ur64, "platform used");
    same_u64(vc64, vr64, "platform available");
  } else if (op < 93) {
    g_op = "print metrics";
    Metrics m = random_sample();
    uint32_t which = below(3);
    const Metrics *pc = which == 0 ? NULL : which == 1 ? &m
                        : tc ? &tc->current_metrics : NULL;
    const Metrics *pr = which == 0 ? NULL : which == 1 ? &m
                        : tr ? &tr->current_metrics : NULL;
    BOTH((capture_begin(), c_ref_server_perf_print_metrics(pc),
          capture_end(g_out[0], sizeof g_out[0])),
         (capture_begin(), server_perf_print_metrics(pr),
          capture_end(g_out[1], sizeof g_out[1])));
    compare_text("printed metrics");
  } else if (op < 96) {
    g_op = "print summary";
    BOTH((capture_begin(), c_ref_server_perf_print_summary(tc),
          capture_end(g_out[0], sizeof g_out[0])),
         (capture_begin(), server_perf_print_summary(tr),
          capture_end(g_out[1], sizeof g_out[1])));
    compare_text("printed summary");
  } else {
    g_op = "export csv";
    uint32_t which = below(6);
    const char *path = which == 0 ? NULL : which == 1 ? g_bad_path
                                                      : g_csv_path;
    BOTH((c_ref_server_perf_export_to_csv(tc, path),
          read_file(g_csv_path, g_out[0], sizeof g_out[0])),
         (server_perf_export_to_csv(tr, path),
          read_file(g_csv_path, g_out[1], sizeof g_out[1])));
    compare_text("csv file");
  }
  compare_trackers();
}

int main(void) {
  const uint32_t seeds = 150, steps = 2000;
  const char *tmp = getenv("TMPDIR");
  if (!tmp || !*tmp)
    tmp = "/tmp";
  snprintf(g_csv_path, sizeof g_csv_path, "%s/perf_parity_%ld.csv", tmp,
           (long)getpid());
  snprintf(g_bad_path, sizeof g_bad_path, "%s/perf_parity_missing_%ld/x.csv",
           tmp, (long)getpid());
  for (int s = 0; s < 2; s++)
    g_trk[s] = malloc(sizeof(Tracker));
  for (g_seed = 1; g_seed <= seeds; g_seed++) {
    g_rng = g_seed * 2246822519u + 101;
    g_now_ms = below(3) ? 1000ull * below(100000) : 0;
    /* Uninitialised memory: init must not read it. */
    for (int s = 0; s < 2; s++)
      memset(g_trk[s], 0xA5, sizeof(Tracker));
    g_inited = 0;
    for (g_step = 0; g_step < steps; g_step++)
      step();
    g_op = "final shutdown";
    if (g_inited)
      BOTH(c_ref_server_perf_tracker_shutdown(g_trk[0]),
           server_perf_tracker_shutdown(g_trk[1]));
  }
  free(g_trk[0]);
  free(g_trk[1]);
  printf("server performance tracker parity: %u seeds x %u steps, %lu "
         "comparisons, %lu mismatches\n",
         seeds, steps, g_checks, g_fail);
  if (g_fail && !PARITY_REPORT_ONLY)
    return 1;
  return 0;
}
