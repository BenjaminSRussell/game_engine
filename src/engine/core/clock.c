// The engine clock and stopwatch, kept in C. Several tests stub the clock in
// C, and a second definition in libengine_rs would clash with those stubs.
// The other helpers from utils.c are in rust/engine_core_utils.
#include <core/utils.h>
#include <time.h>

u64 get_time_ns(void) {
  struct timespec ts;
  clock_gettime(CLOCK_MONOTONIC, &ts);
  return ts.tv_sec * 1000000000LL + ts.tv_nsec;
}

u64 get_current_time_ms(void) { return get_time_ns() / 1000000; }

f64 get_time(void) { return (f64)get_time_ns() / 1000000000.0; }

StopWatch stopwatch_start(void) {
  StopWatch watch;
  watch.start_ns = get_time_ns();
  watch.end_ns = 0;
  return watch;
}

u64 stopwatch_stop(StopWatch *watch) {
  if (watch) {
    watch->end_ns = get_time_ns();
    return watch->end_ns - watch->start_ns;
  }
  return 0;
}

f64 stopwatch_elapsed_ms(StopWatch *watch) {
  if (!watch)
    return 0.0;
  u64 elapsed_ns = watch->end_ns - watch->start_ns;
  return (f64)elapsed_ns / 1000000.0;
}
