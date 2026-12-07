/*
 * replay_parity_test.c
 *
 * Runs the original C replay system (src/engine/gameplay/replay_system.c, built
 * with -ffp-contract=off and its exported names renamed to c_ref_*) and the Rust
 * port (libengine_rs, rust/engine_gameplay_replay) on the same seeded sequence of
 * operations.
 *
 * The session is process-wide state and both sides use the same replay file, so
 * the driver runs the two sides in two phases per seed: the C phase, then the
 * Rust phase, each from a shut-down state and an empty file. After every
 * operation it compares the return values, the floats (by bit pattern), the
 * info strings, the log lines (count and a hash of each format string) and, for
 * saves, the bytes written to the file.
 *
 * The operations include starts while active, frames and events past the limits,
 * oversized event data, playback with events that fire late, seeks, and loads of
 * valid and corrupt files.
 */

#include "include/core/logger.h"

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifndef PARITY_REPORT_ONLY
#define PARITY_REPORT_ONLY 0
#endif

#define SEEDS 40
#define OPS 600
#define FNV_BASIS 1469598103934665603ull
#define REPLAY_FILE "replay_parity.rpl"
#define BAD_FILE "replay_bad.rpl"

/* ---- the original C implementation (exported names renamed by the build) ---- */
bool c_ref_replay_init(void);
void c_ref_replay_shutdown(void);
bool c_ref_replay_start_recording(const char *map_name, u32 game_mode);
void c_ref_replay_stop_recording(void);
bool c_ref_replay_start_playback(void);
void c_ref_replay_stop_playback(void);
bool c_ref_replay_is_recording(void);
bool c_ref_replay_is_playing(void);
void c_ref_replay_add_frame(f32 timestamp);
void c_ref_replay_add_event(int type, u32 entity_id, const void *data, u32 data_size);
void c_ref_replay_add_input_event(u32 entity_id, u32 input_type, u32 input_value);
void c_ref_replay_add_position_event(u32 entity_id, f32 x, f32 y, f32 z);
void c_ref_replay_add_rotation_event(u32 entity_id, f32 pitch, f32 yaw, f32 roll);
void c_ref_replay_update(f32 delta_time);
bool c_ref_replay_save(const char *filename);
bool c_ref_replay_load(const char *filename);
void c_ref_replay_get_info(char *out_info, u32 max_length);
u32 c_ref_replay_get_frame_count(void);
u32 c_ref_replay_get_event_count(void);
f32 c_ref_replay_get_duration(void);
void c_ref_replay_seek_to_frame(u32 frame_number);
void c_ref_replay_seek_to_time(f32 timestamp);

/* ---- the Rust port (rust/engine_gameplay_replay) ---- */
bool replay_init(void);
void replay_shutdown(void);
bool replay_start_recording(const char *map_name, u32 game_mode);
void replay_stop_recording(void);
bool replay_start_playback(void);
void replay_stop_playback(void);
bool replay_is_recording(void);
bool replay_is_playing(void);
void replay_add_frame(f32 timestamp);
void replay_add_event(int type, u32 entity_id, const void *data, u32 data_size);
void replay_add_input_event(u32 entity_id, u32 input_type, u32 input_value);
void replay_add_position_event(u32 entity_id, f32 x, f32 y, f32 z);
void replay_add_rotation_event(u32 entity_id, f32 pitch, f32 yaw, f32 roll);
void replay_update(f32 delta_time);
bool replay_save(const char *filename);
bool replay_load(const char *filename);
void replay_get_info(char *out_info, u32 max_length);
u32 replay_get_frame_count(void);
u32 replay_get_event_count(void);
f32 replay_get_duration(void);
void replay_seek_to_frame(u32 frame_number);
void replay_seek_to_time(f32 timestamp);

/* One side of the comparison, so both run the same driver code. */
typedef struct {
  bool (*init)(void);
  void (*shutdown)(void);
  bool (*start_recording)(const char *, u32);
  void (*stop_recording)(void);
  bool (*start_playback)(void);
  void (*stop_playback)(void);
  bool (*is_recording)(void);
  bool (*is_playing)(void);
  void (*add_frame)(f32);
  void (*add_event)(int, u32, const void *, u32);
  void (*add_input)(u32, u32, u32);
  void (*add_position)(u32, f32, f32, f32);
  void (*add_rotation)(u32, f32, f32, f32);
  void (*update)(f32);
  bool (*save)(const char *);
  bool (*load)(const char *);
  void (*info)(char *, u32);
  u32 (*frame_count)(void);
  u32 (*event_count)(void);
  f32 (*duration)(void);
  void (*seek_frame)(u32);
  void (*seek_time)(f32);
} ReplayApi;

static const ReplayApi C_API = {
    c_ref_replay_init,           c_ref_replay_shutdown,
    c_ref_replay_start_recording, c_ref_replay_stop_recording,
    c_ref_replay_start_playback, c_ref_replay_stop_playback,
    c_ref_replay_is_recording,   c_ref_replay_is_playing,
    c_ref_replay_add_frame,      c_ref_replay_add_event,
    c_ref_replay_add_input_event, c_ref_replay_add_position_event,
    c_ref_replay_add_rotation_event, c_ref_replay_update,
    c_ref_replay_save,           c_ref_replay_load,
    c_ref_replay_get_info,       c_ref_replay_get_frame_count,
    c_ref_replay_get_event_count, c_ref_replay_get_duration,
    c_ref_replay_seek_to_frame,  c_ref_replay_seek_to_time,
};

static const ReplayApi RUST_API = {
    replay_init,           replay_shutdown,
    replay_start_recording, replay_stop_recording,
    replay_start_playback, replay_stop_playback,
    replay_is_recording,   replay_is_playing,
    replay_add_frame,      replay_add_event,
    replay_add_input_event, replay_add_position_event,
    replay_add_rotation_event, replay_update,
    replay_save,           replay_load,
    replay_get_info,       replay_get_frame_count,
    replay_get_event_count, replay_get_duration,
    replay_seek_to_frame,  replay_seek_to_time,
};

/* ---- logging: the count and a hash of each line's level and format ---- */
static uint32_t g_log_count;
static uint64_t g_log_hash;

static uint64_t fnv(uint64_t h, const void *data, size_t n) {
  const unsigned char *p = data;
  for (size_t i = 0; i < n; i++) {
    h ^= p[i];
    h *= 1099511628211ull;
  }
  return h;
}

void unified_logger_log(LogLevel level, LogCategory category, const char *file,
                        int line, const char *function, const char *format,
                        ...) {
  (void)file;
  (void)line;
  (void)function;
  int fields[2] = {(int)level, (int)category};
  g_log_hash = fnv(g_log_hash, fields, sizeof fields);
  g_log_hash = fnv(g_log_hash, format, strlen(format) + 1);
  g_log_count++;
}

/* ---- per-operation result hash ---- */
static uint64_t g_res;

static void mix(uint64_t v) { g_res = fnv(g_res, &v, sizeof v); }

static void mix_f32(f32 v) {
  uint32_t bits;
  memcpy(&bits, &v, sizeof bits);
  mix(bits);
}

static void mix_bytes(const void *p, size_t n) {
  mix((uint64_t)n);
  g_res = fnv(g_res, p, n);
}

/* ---- seeded operation stream: draws never depend on results ---- */
static uint64_t g_rng;

static uint32_t rnd(void) {
  g_rng ^= g_rng << 13;
  g_rng ^= g_rng >> 7;
  g_rng ^= g_rng << 17;
  return (uint32_t)(g_rng >> 16);
}

/* ---- data and buffers ---- */
static uint8_t g_data[512];
static char g_info[160];
static const char *const MAP_NAMES[] = {"arena", "dock", ""};
static char g_long_map[100];

static float rnd_time(void) { return (float)(rnd() % 3000) / 100.0f; }

/* ---- the replay file on disk ---- */
static uint64_t hash_file(const char *name) {
  FILE *f = fopen(name, "rb");
  if (!f)
    return fnv(FNV_BASIS, "absent", 6);
  uint64_t h = fnv(FNV_BASIS, "present", 7);
  unsigned char buf[4096];
  size_t n;
  uint64_t total = 0;
  while ((n = fread(buf, 1, sizeof buf, f)) > 0) {
    h = fnv(h, buf, n);
    total += n;
  }
  fclose(f);
  return fnv(h, &total, sizeof total);
}

static void write_garbage(const char *name, uint32_t len) {
  FILE *f = fopen(name, "wb");
  if (!f)
    return;
  for (uint32_t i = 0; i < len; i++) {
    uint8_t b = (uint8_t)rnd();
    fwrite(&b, 1, 1, f);
  }
  fclose(f);
}

/* ---- one phase: a whole seed on one side ---- */
typedef struct {
  uint64_t result;
  uint64_t logs;
  uint64_t log_hash;
  uint64_t file;
} Rec;

static Rec g_recs[2][OPS];

static void run_phase(const ReplayApi *api, uint32_t seed, Rec *recs) {
  remove(REPLAY_FILE);
  remove(BAD_FILE);
  api->shutdown();
  api->init();
  g_rng = (uint64_t)seed * 0x9E3779B97F4A7C15ull + 3;

  for (int op = 0; op < OPS; op++) {
    g_res = FNV_BASIS;
    g_log_count = 0;
    g_log_hash = FNV_BASIS;
    uint64_t file_hash = FNV_BASIS;

    uint32_t kind = rnd() % 100;
    if (kind < 4) { /* start recording */
      uint32_t r = rnd();
      const char *name;
      if (r % 6 == 0) {
        name = NULL;
      } else if (r % 6 == 1) {
        memset(g_long_map, 'M', sizeof g_long_map - 1);
        g_long_map[sizeof g_long_map - 1] = '\0';
        name = g_long_map;
      } else {
        name = MAP_NAMES[r % 3];
      }
      mix(api->start_recording(name, rnd() % 8));
    } else if (kind < 9) { /* stop recording */
      api->stop_recording();
      mix(1);
    } else if (kind < 27) { /* add frame */
      api->add_frame(rnd_time());
      mix(1);
    } else if (kind < 42) { /* add event with raw data */
      int type = (int)(rnd() % 8);
      uint32_t entity = rnd() % 50;
      uint32_t r = rnd();
      uint32_t size = (r % 10 == 0) ? 300 : rnd() % 40;
      bool null_data = (r % 13) == 0;
      for (uint32_t i = 0; i < sizeof g_data; i++)
        g_data[i] = (uint8_t)rnd();
      api->add_event(type, entity, null_data ? NULL : g_data, size);
      mix(1);
    } else if (kind < 47) { /* typed helpers */
      uint32_t which = rnd() % 3;
      uint32_t entity = rnd() % 50;
      if (which == 0) {
        api->add_input(entity, rnd() % 4, rnd());
      } else if (which == 1) {
        api->add_position(entity, rnd_time(), rnd_time(), rnd_time());
      } else {
        api->add_rotation(entity, rnd_time(), rnd_time(), rnd_time());
      }
      mix(1);
    } else if (kind < 52) { /* start playback */
      mix(api->start_playback());
    } else if (kind < 55) { /* stop playback */
      api->stop_playback();
      mix(1);
    } else if (kind < 67) { /* update */
      api->update((float)(rnd() % 200) / 100.0f);
      mix(1);
    } else if (kind < 71) { /* seek */
      if (rnd() % 2) {
        api->seek_frame(rnd() % 1000);
      } else {
        api->seek_time(rnd_time());
      }
      mix(1);
    } else if (kind < 76) { /* save */
      bool ok = api->save(REPLAY_FILE);
      mix(ok);
      file_hash = hash_file(REPLAY_FILE);
    } else if (kind < 82) { /* load the saved file */
      bool ok = api->load(REPLAY_FILE);
      mix(ok);
    } else if (kind < 85) { /* load a corrupt file */
      write_garbage(BAD_FILE, rnd() % 400);
      bool ok = api->load(BAD_FILE);
      mix(ok);
    } else { /* queries */
      mix(api->is_recording());
      mix(api->is_playing());
      mix(api->frame_count());
      mix(api->event_count());
      mix_f32(api->duration());
      uint32_t len = 1 + rnd() % 120;
      memset(g_info, 0xAA, sizeof g_info);
      api->info(g_info, len);
      mix_bytes(g_info, len);
    }

    recs[op].result = g_res;
    recs[op].logs = g_log_count;
    recs[op].log_hash = g_log_hash;
    recs[op].file = file_hash;
  }
}

static uint64_t g_checks;
static uint64_t g_fail;

static void check(bool ok, uint32_t seed, int op, const char *what, uint64_t c,
                  uint64_t r) {
  g_checks++;
  if (ok)
    return;
  g_fail++;
  if (g_fail <= 20)
    printf("DIVERGE seed %u op %d: %s (c=%llx rust=%llx)\n", seed, op, what,
           (unsigned long long)c, (unsigned long long)r);
}

int main(void) {
  for (uint32_t seed = 1; seed <= SEEDS; seed++) {
    run_phase(&C_API, seed, g_recs[0]);
    run_phase(&RUST_API, seed, g_recs[1]);
    for (int op = 0; op < OPS; op++) {
      Rec *c = &g_recs[0][op];
      Rec *r = &g_recs[1][op];
      check(c->result == r->result, seed, op, "results", c->result, r->result);
      check(c->logs == r->logs, seed, op, "log line count", c->logs, r->logs);
      check(c->log_hash == r->log_hash, seed, op, "log text", c->log_hash, r->log_hash);
      check(c->file == r->file, seed, op, "replay file", c->file, r->file);
    }
  }
  remove(REPLAY_FILE);
  remove(BAD_FILE);

  printf("replay parity: %llu checks, %llu mismatches (%d seeds x %d ops)\n",
         (unsigned long long)g_checks, (unsigned long long)g_fail, SEEDS, OPS);
  if (PARITY_REPORT_ONLY)
    return 0;
  return g_fail == 0 ? 0 : 1;
}
