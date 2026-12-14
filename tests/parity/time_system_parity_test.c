/*
 * time_system_parity_test.c
 *
 * Runs the original C time system (src/engine/platform/time_system.c, built
 * with every exported name renamed to c_ref_*) and the Rust port
 * (libengine_rs, rust/engine_platform_time_system) through the same random
 * operation sequences and compares every result bit for bit.
 *
 * Real time is not deterministic, so this executable defines clock_gettime
 * itself: the definition here wins at link time over libc's, for the C
 * reference objects and for the Rust port alike (both call the libc
 * function; neither uses a vDSO shortcut of its own). It returns scripted
 * readings: the driver sets the next CLOCK_MONOTONIC / CLOCK_REALTIME value,
 * runs the C call, resets the same reading, runs the Rust call. Readings
 * step forward by frame times, stand still (zero deltas), move by one
 * nanosecond, jump backwards, leap hours to centuries ahead, take arbitrary
 * absolute values (negative and near the int64 limits) and sometimes carry a
 * tv_nsec outside [0, 1e9). Every clock_gettime call is logged per side by
 * clock id; the two logs must match, so both read the same clocks the same
 * number of times.
 *
 * Checked after every operation:
 *  - the whole TimeSystem, compared with memcmp after NaN fields are
 *    canonicalised (padding included, so the
 *    port must clear it on init like the C memset), and field by field by
 *    bits for the report;
 *  - every return value: f32/f64 by bits (any NaN equal to any NaN), u64
 *    and bool exactly;
 *  - DateTime from time_get_timestamp (localtime under a fixed POSIX TZ
 *    with DST rules, so no tzdata is needed);
 *  - time_format_timestamp: returned pointer (null or the buffer) and the
 *    whole prefilled buffer, for sizes 0 to 40 and odd field values.
 * Operations: init (fixed steps including 0, negative, tiny, huge, NaN,
 * inf), update, pause, resume, set_time_scale (in and out of [0, 10], -0,
 * NaN, inf), set_slow_motion, shutdown, every getter, identical pokes into
 * both structs (frame_count near UINT64_MAX, odd accumulators and stats),
 * the free clock functions, nanos_to_ms on edge and random u64, and every
 * function with NULL.
 *
 * The interposition is Linux-specific (clock_gettime); other platforms read
 * QueryPerformanceCounter / mach_absolute_time, which the registry does not
 * cover.
 */

#include "core/time_system.h"

#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

#ifndef PARITY_REPORT_ONLY
#define PARITY_REPORT_ONLY 0
#endif

#define SEEDS 300
#define ROUNDS 400

void c_ref_time_system_init(TimeSystem *time, f32 fixed_timestep);
void c_ref_time_system_shutdown(TimeSystem *time);
void c_ref_time_system_update(TimeSystem *time);
void c_ref_time_system_pause(TimeSystem *time);
void c_ref_time_system_resume(TimeSystem *time);
void c_ref_time_system_set_time_scale(TimeSystem *time, f32 scale);
void c_ref_time_system_set_slow_motion(TimeSystem *time, f32 factor,
                                       bool active);
f32 c_ref_time_system_get_delta_time(const TimeSystem *time);
f32 c_ref_time_system_get_fixed_delta_time(const TimeSystem *time);
f64 c_ref_time_system_get_time(const TimeSystem *time);
f64 c_ref_time_system_get_total_time(const TimeSystem *time);
f32 c_ref_time_system_get_fps(const TimeSystem *time);
f32 c_ref_time_system_get_interpolation_factor(const TimeSystem *time);
bool c_ref_time_system_is_paused(const TimeSystem *time);
f64 c_ref_time_get_high_res_time(void);
f64 c_ref_time_get_elapsed_seconds(f64 start_time);
u64 c_ref_time_get_current_ms(void);
u64 c_ref_get_time_nanos(void);
f32 c_ref_nanos_to_ms(u64 nanos);
DateTime c_ref_time_get_timestamp(void);
const char *c_ref_time_format_timestamp(const DateTime *ts, char *buffer,
                                        u32 size);

/* ---- scripted clock ---------------------------------------------------- */

#define LOG_MAX 16
static struct timespec g_mono, g_real;
static int g_side;
static int g_log[2][LOG_MAX];
static int g_nlog[2];
static unsigned long g_clock_calls;

int clock_gettime(clockid_t id, struct timespec *ts) {
  if (g_nlog[g_side] < LOG_MAX)
    g_log[g_side][g_nlog[g_side]] = (int)id;
  g_nlog[g_side]++;
  g_clock_calls++;
  *ts = id == CLOCK_REALTIME ? g_real : g_mono;
  return 0;
}

/* ---- rng and reporting ------------------------------------------------- */

static uint64_t g_rng;
static unsigned long g_checks, g_mismatches;
static int g_seed, g_round;
static const char *g_op = "";

static uint64_t next_u64(void) {
  g_rng ^= g_rng << 13;
  g_rng ^= g_rng >> 7;
  g_rng ^= g_rng << 17;
  return g_rng;
}

static uint32_t below(uint32_t n) {
  return n ? (uint32_t)((next_u64() >> 16) % n) : 0;
}

static float unit_f(void) { return (float)(next_u64() >> 40) / 16777216.0f; }

static void mismatch(const char *what, unsigned long long c,
                     unsigned long long r) {
  g_mismatches++;
  if (g_mismatches <= 40)
    fprintf(stderr,
            "MISMATCH seed %d round %d op %s: %s: C 0x%llx, Rust 0x%llx\n",
            g_seed, g_round, g_op, what, c, r);
}

static void same_u(unsigned long long c, unsigned long long r,
                   const char *what) {
  g_checks++;
  if (c != r)
    mismatch(what, c, r);
}

/* Floats compare by bits, except that any NaN equals any NaN. Which NaN an
 * operation returns (sign, payload) depends on the hardware and on the
 * operand order each compiler picks, so it is not part of the contract. */
static void same_f32(float c, float r, const char *what) {
  uint32_t a, b;
  memcpy(&a, &c, 4);
  memcpy(&b, &r, 4);
  if (isnan(c) && isnan(r))
    b = a;
  same_u(a, b, what);
}

static void same_f64(double c, double r, const char *what) {
  uint64_t a, b;
  memcpy(&a, &c, 8);
  memcpy(&b, &r, 8);
  if (isnan(c) && isnan(r))
    b = a;
  same_u(a, b, what);
}

/* Each side's call runs with g_side set and its own clock log. */
static void begin(int side) {
  g_side = side;
  g_nlog[side] = 0;
}

static void same_log(void) {
  same_u((unsigned)g_nlog[0], (unsigned)g_nlog[1], "clock_gettime calls");
  for (int i = 0; i < g_nlog[0] && i < g_nlog[1] && i < LOG_MAX; i++)
    same_u((unsigned)g_log[0][i], (unsigned)g_log[1][i], "clock id");
}

/* ---- scripted readings ------------------------------------------------- */

static void normalize(struct timespec *t) {
  while (t->tv_nsec >= 1000000000L) {
    t->tv_nsec -= 1000000000L;
    t->tv_sec++;
  }
  while (t->tv_nsec < 0) {
    t->tv_nsec += 1000000000L;
    t->tv_sec--;
  }
}

static void step_ns(struct timespec *t, int64_t ns) {
  t->tv_sec += (time_t)(ns / 1000000000LL);
  t->tv_nsec += (long)(ns % 1000000000LL);
  normalize(t);
}

static void next_mono(void) {
  uint32_t k = below(100);
  if (k < 30) {
    step_ns(&g_mono, 16666667); /* a 60 Hz frame */
  } else if (k < 45) {
    step_ns(&g_mono, (int64_t)below(50000000)); /* 0 to 50 ms */
  } else if (k < 55) {
    /* stands still: zero delta */
  } else if (k < 60) {
    step_ns(&g_mono, 1);
  } else if (k < 68) {
    step_ns(&g_mono, -(int64_t)below(3000000000u)); /* backwards */
  } else if (k < 74) {
    step_ns(&g_mono, (int64_t)below(400000000u) * 1000000LL); /* hours */
  } else if (k < 78) {
    step_ns(&g_mono, (int64_t)below(4000000000u) * 1000000000LL); /* ages */
  } else if (k < 86) {
    static const int64_t secs[] = {0,          1,           -1,
                                   86400,      1LL << 31,   1LL << 40,
                                   -(1LL << 40), 1LL << 53, (1LL << 62) + 7,
                                   INT64_MAX / 2};
    g_mono.tv_sec = (time_t)secs[below(sizeof secs / sizeof secs[0])];
    g_mono.tv_nsec = (long)below(1000000000u);
  } else if (k < 90) {
    /* raw out-of-range nanoseconds, as no kernel returns */
    g_mono.tv_nsec = below(2) ? (long)(1000000000u + below(1000000000u))
                              : -(long)below(1000000000u);
  } else {
    g_mono.tv_sec = (time_t)(next_u64() >> (1 + below(63)));
    if (below(4) == 0)
      g_mono.tv_sec = -g_mono.tv_sec;
    g_mono.tv_nsec = (long)below(1000000000u);
  }
  /* Keep the walk in a range where further steps cannot overflow. */
  if (g_mono.tv_sec > INT64_MAX / 2 || g_mono.tv_sec < -(INT64_MAX / 2))
    g_mono.tv_sec /= 4;
}

static void next_real(void) {
  uint32_t k = below(10);
  static const int64_t marks[] = {0,          -1,         946684799,
                                  951782400,  1710054000, 1730613600,
                                  2147483647, 4102444800LL, -2208988800LL};
  if (k < 3)
    g_real.tv_sec = (time_t)marks[below(sizeof marks / sizeof marks[0])] +
                    (time_t)below(7200) - 3600;
  else if (k < 9)
    g_real.tv_sec = (time_t)((int64_t)below(4000000000u) * 2 - 2000000000LL);
  else
    g_real.tv_sec = (time_t)((int64_t)(next_u64() >> 20) -
                             (int64_t)(1ULL << 43)); /* about +-280000 years */
  g_real.tv_nsec = below(8) ? (long)below(1000000000u)
                            : (long)(next_u64() >> 33) - (long)(1L << 30);
}

/* ---- the two TimeSystems ----------------------------------------------- */

static TimeSystem g_c, g_r;

#define FIELD_F64(f) same_f64(g_c.f, g_r.f, #f)
#define FIELD_F32(f) same_f32(g_c.f, g_r.f, #f)

/* Sets every NaN float/double field to one quiet NaN, leaving all other
 * bytes (padding included) as they are. */
static void canon_nans(TimeSystem *t) {
  const float nf = NAN;
  const double nd = NAN;
#define CANON_F32(f) \
  if (isnan(t->f))   \
  memcpy(&t->f, &nf, sizeof nf)
#define CANON_F64(f) \
  if (isnan(t->f))   \
  memcpy(&t->f, &nd, sizeof nd)
  CANON_F64(start_time);
  CANON_F64(current_time);
  CANON_F64(last_frame_time);
  CANON_F32(delta_time);
  CANON_F32(fixed_delta_time);
  CANON_F32(time_scale);
  CANON_F32(accumulator);
  CANON_F32(fixed_step);
  CANON_F32(fps);
  CANON_F32(frame_time_ms);
  CANON_F32(min_frame_time_ms);
  CANON_F32(max_frame_time_ms);
  CANON_F32(slow_motion_factor);
  CANON_F32(interpolation_factor);
#undef CANON_F32
#undef CANON_F64
}

static void compare_state(void) {
  TimeSystem c, r;
  memcpy(&c, &g_c, sizeof c);
  memcpy(&r, &g_r, sizeof r);
  canon_nans(&c);
  canon_nans(&r);
  g_checks++;
  if (memcmp(&c, &r, sizeof c) != 0) {
    mismatch("TimeSystem bytes", 0, 1);
  }
  FIELD_F64(start_time);
  FIELD_F64(current_time);
  FIELD_F64(last_frame_time);
  FIELD_F32(delta_time);
  FIELD_F32(fixed_delta_time);
  FIELD_F32(time_scale);
  same_u(g_c.paused, g_r.paused, "paused");
  FIELD_F32(accumulator);
  FIELD_F32(fixed_step);
  FIELD_F32(fps);
  FIELD_F32(frame_time_ms);
  FIELD_F32(min_frame_time_ms);
  FIELD_F32(max_frame_time_ms);
  same_u(g_c.frame_count, g_r.frame_count, "frame_count");
  FIELD_F32(slow_motion_factor);
  same_u(g_c.slow_motion_active, g_r.slow_motion_active,
         "slow_motion_active");
  FIELD_F32(interpolation_factor);
}

static float pick_f32(const float *table, unsigned n) {
  if (below(4) == 0)
    return unit_f() * 12.0f - 1.0f;
  return table[below(n)];
}

static float pick_step(void) {
  static const float t[] = {1.0f / 60.0f, 1.0f / 30.0f, 0.02f, 0.1f,  0.25f,
                            1.0f,         0.0f,         -0.0f, -0.01f, 1e-30f,
                            1e30f,        NAN,          INFINITY, -INFINITY};
  return pick_f32(t, sizeof t / sizeof t[0]);
}

static float pick_scale(void) {
  static const float t[] = {1.0f, 0.5f, 2.0f,  0.0f,  -0.0f, -1.0f,
                            10.0f, 11.0f, 9.99f, 1e-6f, NAN,  INFINITY,
                            -INFINITY};
  return pick_f32(t, sizeof t / sizeof t[0]);
}

static float pick_factor(void) {
  static const float t[] = {0.5f, 0.25f, 0.1f, 1.0f, 0.0f, -1.0f,
                            2.0f, 1e20f, NAN, INFINITY};
  return pick_f32(t, sizeof t / sizeof t[0]);
}

/* Writes the same odd values into both structs. */
static void poke(void) {
  switch (below(6)) {
  case 0:
    g_c.frame_count = UINT64_MAX - below(3);
    break;
  case 1:
    g_c.accumulator = pick_step() * (float)below(5);
    break;
  case 2:
    g_c.fps = below(2) ? pick_scale() : 0.0f;
    break;
  case 3:
    g_c.min_frame_time_ms = pick_factor();
    g_c.max_frame_time_ms = pick_factor();
    break;
  case 4:
    g_c.last_frame_time =
        (double)(int64_t)next_u64() / (double)(1ULL << below(64));
    break;
  default:
    g_c.fixed_step = pick_step();
    break;
  }
  memcpy(&g_r, &g_c, sizeof g_r); /* padding too */
}

/* ---- operations -------------------------------------------------------- */

static void op_init(void) {
  float step = pick_step();
  g_op = "init";
  next_mono();
  begin(0);
  c_ref_time_system_init(&g_c, step);
  begin(1);
  time_system_init(&g_r, step);
  same_log();
}

static void op_update(void) {
  g_op = "update";
  next_mono();
  begin(0);
  c_ref_time_system_update(&g_c);
  begin(1);
  time_system_update(&g_r);
  same_log();
}

static void op_control(void) {
  float v, f;
  bool active;
  switch (below(5)) {
  case 0:
    g_op = "pause";
    c_ref_time_system_pause(&g_c);
    time_system_pause(&g_r);
    break;
  case 1:
    g_op = "resume";
    c_ref_time_system_resume(&g_c);
    time_system_resume(&g_r);
    break;
  case 2:
    g_op = "set_time_scale";
    v = pick_scale();
    c_ref_time_system_set_time_scale(&g_c, v);
    time_system_set_time_scale(&g_r, v);
    break;
  case 3:
    g_op = "set_slow_motion";
    f = pick_factor();
    active = below(2);
    c_ref_time_system_set_slow_motion(&g_c, f, active);
    time_system_set_slow_motion(&g_r, f, active);
    break;
  default:
    g_op = "shutdown";
    c_ref_time_system_shutdown(&g_c);
    time_system_shutdown(&g_r);
    break;
  }
}

static void op_getters(void) {
  g_op = "getters";
  same_f32(c_ref_time_system_get_delta_time(&g_c),
           time_system_get_delta_time(&g_r), "get_delta_time");
  same_f32(c_ref_time_system_get_fixed_delta_time(&g_c),
           time_system_get_fixed_delta_time(&g_r), "get_fixed_delta_time");
  same_f64(c_ref_time_system_get_time(&g_c), time_system_get_time(&g_r),
           "get_time");
  same_f64(c_ref_time_system_get_total_time(&g_c),
           time_system_get_total_time(&g_r), "get_total_time");
  same_f32(c_ref_time_system_get_fps(&g_c), time_system_get_fps(&g_r),
           "get_fps");
  same_f32(c_ref_time_system_get_interpolation_factor(&g_c),
           time_system_get_interpolation_factor(&g_r),
           "get_interpolation_factor");
  same_u(c_ref_time_system_is_paused(&g_c), time_system_is_paused(&g_r),
         "is_paused");
}

static void op_clock(void) {
  f64 start, a, b;
  u64 x, y;
  next_mono();
  switch (below(4)) {
  case 0:
    g_op = "time_get_high_res_time";
    begin(0);
    a = c_ref_time_get_high_res_time();
    begin(1);
    b = time_get_high_res_time();
    same_f64(a, b, "high_res_time");
    break;
  case 1:
    g_op = "time_get_elapsed_seconds";
    start = below(2) ? g_c.start_time
                     : (double)(int64_t)next_u64() / (double)(1ULL << 30);
    begin(0);
    a = c_ref_time_get_elapsed_seconds(start);
    begin(1);
    b = time_get_elapsed_seconds(start);
    same_f64(a, b, "elapsed_seconds");
    break;
  case 2:
    g_op = "time_get_current_ms";
    begin(0);
    x = c_ref_time_get_current_ms();
    begin(1);
    y = time_get_current_ms();
    same_u(x, y, "current_ms");
    break;
  default:
    g_op = "get_time_nanos";
    begin(0);
    x = c_ref_get_time_nanos();
    begin(1);
    y = get_time_nanos();
    same_u(x, y, "nanos");
    break;
  }
  same_log();
}

static void op_nanos_to_ms(void) {
  static const u64 edges[] = {0,
                              1,
                              999999,
                              1000000,
                              16666667,
                              (1ULL << 24) + 1,
                              (1ULL << 53) + 1,
                              UINT64_MAX,
                              UINT64_MAX - 1,
                              (1ULL << 63) + (1ULL << 39) + 1};
  u64 n = below(3) ? next_u64() >> below(64)
                   : edges[below(sizeof edges / sizeof edges[0])];
  g_op = "nanos_to_ms";
  same_f32(c_ref_nanos_to_ms(n), nanos_to_ms(n), "nanos_to_ms");
}

static void op_timestamp(void) {
  g_op = "time_get_timestamp";
  next_real();
  begin(0);
  DateTime a = c_ref_time_get_timestamp();
  begin(1);
  DateTime b = time_get_timestamp();
  same_log();
  same_u((unsigned)a.year, (unsigned)b.year, "year");
  same_u((unsigned)a.month, (unsigned)b.month, "month");
  same_u((unsigned)a.day, (unsigned)b.day, "day");
  same_u((unsigned)a.hour, (unsigned)b.hour, "hour");
  same_u((unsigned)a.minute, (unsigned)b.minute, "minute");
  same_u((unsigned)a.second, (unsigned)b.second, "second");
  same_u((unsigned)a.millisecond, (unsigned)b.millisecond, "millisecond");
}

static i32 odd_field(i32 typical) {
  switch (below(8)) {
  case 0:
    return -(i32)below(100);
  case 1:
    return (i32)next_u64();
  case 2:
    return below(2) ? INT32_MIN : INT32_MAX;
  default:
    return (i32)below((uint32_t)typical);
  }
}

static void op_format(void) {
  char bc[48], br[48];
  DateTime ts = {odd_field(3000), odd_field(13), odd_field(32), odd_field(24),
                 odd_field(60),   odd_field(61), odd_field(1000)};
  u32 size = below(41);
  int which = below(12);
  const DateTime *tp = which == 0 ? NULL : &ts;
  char *pc = which == 1 ? NULL : bc;
  char *pr = which == 1 ? NULL : br;
  g_op = "time_format_timestamp";
  memset(bc, '#', sizeof bc);
  memset(br, '#', sizeof br);
  const char *rc = c_ref_time_format_timestamp(tp, pc, size);
  const char *rr = time_format_timestamp(tp, pr, size);
  same_u(rc == NULL, rr == NULL, "returned null");
  same_u(rc == bc, rr == br, "returned buffer");
  g_checks++;
  if (memcmp(bc, br, sizeof bc) != 0) {
    size_t i = 0;
    while (bc[i] == br[i])
      i++;
    mismatch("format buffer byte", (unsigned char)bc[i],
             (unsigned char)br[i]);
  }
}

static void op_nulls(void) {
  g_op = "null";
  begin(0);
  c_ref_time_system_init(NULL, 1.0f);
  c_ref_time_system_update(NULL);
  begin(1);
  time_system_init(NULL, 1.0f);
  time_system_update(NULL);
  same_log();
  c_ref_time_system_shutdown(NULL);
  time_system_shutdown(NULL);
  c_ref_time_system_pause(NULL);
  time_system_pause(NULL);
  c_ref_time_system_resume(NULL);
  time_system_resume(NULL);
  c_ref_time_system_set_time_scale(NULL, 2.0f);
  time_system_set_time_scale(NULL, 2.0f);
  c_ref_time_system_set_slow_motion(NULL, 2.0f, true);
  time_system_set_slow_motion(NULL, 2.0f, true);
  same_f32(c_ref_time_system_get_delta_time(NULL),
           time_system_get_delta_time(NULL), "null get_delta_time");
  same_f32(c_ref_time_system_get_fixed_delta_time(NULL),
           time_system_get_fixed_delta_time(NULL), "null get_fixed");
  same_f64(c_ref_time_system_get_time(NULL), time_system_get_time(NULL),
           "null get_time");
  same_f64(c_ref_time_system_get_total_time(NULL),
           time_system_get_total_time(NULL), "null get_total_time");
  same_f32(c_ref_time_system_get_fps(NULL), time_system_get_fps(NULL),
           "null get_fps");
  same_f32(c_ref_time_system_get_interpolation_factor(NULL),
           time_system_get_interpolation_factor(NULL), "null get_interp");
  same_u(c_ref_time_system_is_paused(NULL), time_system_is_paused(NULL),
         "null is_paused");
}

static void run_seed(int seed) {
  g_seed = seed;
  g_rng = 0x9E3779B97F4A7C15ull ^ ((uint64_t)seed * 0x100000001B3ull);
  if (!g_rng)
    g_rng = 1;
  g_mono.tv_sec = (time_t)below(1000000);
  g_mono.tv_nsec = (long)below(1000000000u);

  /* Identical garbage in both structs (bools kept valid): init must clear
   * the padding the same way. */
  unsigned char fill = (unsigned char)next_u64();
  memset(&g_c, fill, sizeof g_c);
  g_c.paused = below(2);
  g_c.slow_motion_active = below(2);
  memcpy(&g_r, &g_c, sizeof g_r); /* padding too */
  op_init();
  compare_state();

  for (g_round = 0; g_round < ROUNDS; g_round++) {
    uint32_t k = below(100);
    if (k < 40)
      op_update();
    else if (k < 45)
      op_init();
    else if (k < 62)
      op_control();
    else if (k < 67)
      poke();
    else if (k < 72)
      op_getters();
    else if (k < 82)
      op_clock();
    else if (k < 86)
      op_nanos_to_ms();
    else if (k < 91)
      op_timestamp();
    else if (k < 98)
      op_format();
    else
      op_nulls();
    compare_state();
  }
  op_getters();
}

int main(void) {
  int seed;
  /* Fixed zone with DST rules, built from the string: no tzdata needed. */
  setenv("TZ", "EST5EDT,M3.2.0,M11.1.0", 1);
  tzset();
  for (seed = 0; seed < SEEDS; seed++)
    run_seed(seed);
  printf("time_system parity: %lu checks, %lu mismatches, %lu scripted "
         "clock reads (%d seeds x %d rounds)\n",
         g_checks, g_mismatches, g_clock_calls, SEEDS, ROUNDS);
  if (PARITY_REPORT_ONLY)
    return 0;
  return g_mismatches ? 1 : 0;
}
