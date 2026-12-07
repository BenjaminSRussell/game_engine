/*
 * save_parity_test.c
 *
 * Runs the original C save slots (src/engine/gameplay/save_system.c, built with
 * -ffp-contract=off and its exported names renamed to c_ref_*) and the Rust
 * port (libengine_rs, rust/engine_gameplay_save) on the same seeded sequence of
 * operations.
 *
 * Both sides keep process-wide state and use the same files in the working
 * directory, so the driver runs them in two phases per seed: the C phase, then
 * the Rust phase, each starting from cleared files and a shut-down state. After
 * every operation it compares the return values, the out-parameters and strings,
 * the log lines (count and a hash of each format string) and a hash of every
 * slot file on disk, so the saved bytes are compared exactly.
 *
 * The clock is injected on both sides with the same fixed function and the same
 * per-operation time, so the timestamps in the headers match.
 */

#include "include/core/logger.h"

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

#ifndef PARITY_REPORT_ONLY
#define PARITY_REPORT_ONLY 0
#endif

#define SEEDS 40
#define OPS 600
#define SLOTS 10
#define BUFFER_MAX (1024 * 1024)
#define EXPORT_FILE "parity_export.sav"
#define BAD_FILE "parity_bad.bin"
#define MISSING_FILE "parity_missing.bin"
#define NO_DIR_FILE "no_such_dir_parity/x.sav"
#define FIXED_EPOCH ((time_t)1700000000)
#define FNV_BASIS 1469598103934665603ull

/* ---- the original C implementation (exported names renamed by the build) ---- */
bool c_ref_save_init(void);
void c_ref_save_shutdown(void);
u32 c_ref_save_get_slot_count(void);
bool c_ref_save_slot_exists(u32 slot);
const char *c_ref_save_get_slot_name(u32 slot);
u32 c_ref_save_get_slot_timestamp(u32 slot);
bool c_ref_save_game(u32 slot, const void *data, u32 size);
bool c_ref_load_game(u32 slot, void *out_data, u32 max_size, u32 *out_size);
bool c_ref_delete_save(u32 slot);
bool c_ref_save_export(u32 slot, const char *filename);
bool c_ref_save_import(const char *filename, u32 slot);
void c_ref_save_get_info(u32 slot, char *out_info, u32 info_size);
bool c_ref_save_verify(u32 slot);
void c_ref_save_cleanup(void);
void c_ref_save_set_clock(time_t (*clock_fn)(void));

/* ---- the Rust port (rust/engine_gameplay_save) ---- */
bool save_init(void);
void save_shutdown(void);
u32 save_get_slot_count(void);
bool save_slot_exists(u32 slot);
const char *save_get_slot_name(u32 slot);
u32 save_get_slot_timestamp(u32 slot);
bool save_game(u32 slot, const void *data, u32 size);
bool load_game(u32 slot, void *out_data, u32 max_size, u32 *out_size);
bool delete_save(u32 slot);
bool save_export(u32 slot, const char *filename);
bool save_import(const char *filename, u32 slot);
void save_get_info(u32 slot, char *out_info, u32 info_size);
bool save_verify(u32 slot);
void save_cleanup(void);
void save_set_clock(time_t (*clock_fn)(void));

/* One side of the comparison, so both run the same driver code. */
typedef struct {
  bool (*init)(void);
  void (*shutdown)(void);
  u32 (*slot_count)(void);
  bool (*slot_exists)(u32);
  const char *(*slot_name)(u32);
  u32 (*slot_timestamp)(u32);
  bool (*game)(u32, const void *, u32);
  bool (*load)(u32, void *, u32, u32 *);
  bool (*remove_slot)(u32);
  bool (*export_slot)(u32, const char *);
  bool (*import_slot)(const char *, u32);
  void (*info)(u32, char *, u32);
  bool (*verify)(u32);
  void (*cleanup)(void);
  void (*set_clock)(time_t (*)(void));
} SaveApi;

static const SaveApi C_API = {
    c_ref_save_init,         c_ref_save_shutdown,      c_ref_save_get_slot_count,
    c_ref_save_slot_exists,  c_ref_save_get_slot_name, c_ref_save_get_slot_timestamp,
    c_ref_save_game,         c_ref_load_game,          c_ref_delete_save,
    c_ref_save_export,       c_ref_save_import,        c_ref_save_get_info,
    c_ref_save_verify,       c_ref_save_cleanup,       c_ref_save_set_clock,
};

static const SaveApi RUST_API = {
    save_init,        save_shutdown,      save_get_slot_count,
    save_slot_exists, save_get_slot_name, save_get_slot_timestamp,
    save_game,        load_game,          delete_save,
    save_export,      save_import,        save_get_info,
    save_verify,      save_cleanup,       save_set_clock,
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

static void mix_str(const char *s) {
  if (!s) {
    mix(~0ull);
    return;
  }
  mix((uint64_t)strlen(s));
  g_res = fnv(g_res, s, strlen(s));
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

/* ---- injected clock: the same fixed time on both sides ---- */
static time_t g_now;

static time_t fixed_clock(void) { return g_now; }

/* ---- buffers ---- */
static uint8_t g_payload[BUFFER_MAX + 64];
static uint8_t g_out[8192];
static char g_info[128];

/* ---- files on disk ---- */
static uint64_t hash_file(uint64_t h, const char *name) {
  FILE *f = fopen(name, "rb");
  if (!f)
    return fnv(h, "absent", 6);
  h = fnv(h, "present", 7);
  unsigned char buf[4096];
  uint64_t total = 0;
  size_t n;
  while ((n = fread(buf, 1, sizeof buf, f)) > 0) {
    h = fnv(h, buf, n);
    total += n;
  }
  fclose(f);
  return fnv(h, &total, sizeof total);
}

static uint64_t hash_files(void) {
  uint64_t h = FNV_BASIS;
  char name[64];
  for (int i = 0; i < SLOTS; i++) {
    snprintf(name, sizeof name, "save_slot_%d.sav", i);
    h = hash_file(h, name);
  }
  h = hash_file(h, EXPORT_FILE);
  h = hash_file(h, BAD_FILE);
  h = hash_file(h, MISSING_FILE);
  return h;
}

static void clear_files(void) {
  char name[64];
  for (int i = 0; i < SLOTS; i++) {
    snprintf(name, sizeof name, "save_slot_%d.sav", i);
    remove(name);
  }
  remove(EXPORT_FILE);
  remove(BAD_FILE);
  remove(MISSING_FILE);
}

/* ---- one phase: a whole seed on one side ---- */
typedef struct {
  uint64_t result;
  uint64_t logs;
  uint64_t log_hash;
  uint64_t files;
} Rec;

static Rec g_recs[2][OPS];

static void run_phase(const SaveApi *api, uint32_t seed, Rec *recs) {
  clear_files();
  api->set_clock(fixed_clock);
  api->shutdown();
  api->init();
  g_rng = (uint64_t)seed * 0x9E3779B97F4A7C15ull + 1;

  for (int op = 0; op < OPS; op++) {
    g_now = FIXED_EPOCH + (time_t)(seed * 1000 + (uint32_t)op * 37);
    g_res = FNV_BASIS;
    g_log_count = 0;
    g_log_hash = FNV_BASIS;

    uint32_t kind = rnd() % 100;
    if (kind < 30) { /* save */
      uint32_t slot = rnd() % 12;
      uint32_t r = rnd();
      uint32_t size;
      if (r % 25 == 0)
        size = 0;
      else if (r % 37 == 0)
        size = BUFFER_MAX + 1;
      else
        size = 1 + rnd() % 4000;
      bool null_data = (rnd() % 30) == 0;
      if (size > 0 && size <= BUFFER_MAX)
        for (uint32_t i = 0; i < size; i++)
          g_payload[i] = (uint8_t)rnd();
      mix(api->game(slot, null_data ? NULL : g_payload, size));
    } else if (kind < 50) { /* load */
      uint32_t slot = rnd() % 11;
      uint32_t r = rnd();
      uint32_t max_size = (r % 5 == 0) ? 0 : (r % 7 == 0) ? 4096 : rnd() % 4096;
      bool null_out = (rnd() % 40) == 0;
      uint32_t out_size = 0xFFFFFFFFu;
      memset(g_out, 0xAA, sizeof g_out);
      bool ok = api->load(slot, null_out ? NULL : g_out, max_size, &out_size);
      mix(ok);
      mix(out_size);
      if (ok)
        mix_bytes(g_out, out_size);
    } else if (kind < 56) { /* delete */
      mix(api->remove_slot(rnd() % 11));
    } else if (kind < 61) { /* verify */
      mix(api->verify(rnd() % 11));
    } else if (kind < 67) { /* export */
      uint32_t slot = rnd() % 11;
      const char *dest = (rnd() % 5 == 0) ? NO_DIR_FILE : EXPORT_FILE;
      mix(api->export_slot(slot, dest));
    } else if (kind < 73) { /* import */
      uint32_t slot = rnd() % 11;
      uint32_t choice = rnd() % 3;
      const char *src = EXPORT_FILE;
      if (choice == 1) {
        src = BAD_FILE;
        FILE *f = fopen(BAD_FILE, "wb");
        uint32_t len = rnd() % 40;
        for (uint32_t i = 0; i < len; i++) {
          uint8_t b = (uint8_t)rnd();
          if (f)
            fputc(b, f);
        }
        if (f)
          fclose(f);
      } else if (choice == 2) {
        src = MISSING_FILE;
        remove(MISSING_FILE);
      }
      mix(api->import_slot(src, slot));
    } else if (kind < 85) { /* queries */
      uint32_t slot = rnd() % 11;
      uint32_t isz = (rnd() % 3 == 0) ? 0 : 1 + rnd() % 40;
      mix(api->slot_count());
      mix(api->slot_exists(slot));
      mix(api->slot_timestamp(slot));
      mix_str(api->slot_name(slot));
      memset(g_info, 0xAA, sizeof g_info);
      api->info(slot, g_info, isz);
      if (isz)
        mix_bytes(g_info, isz);
    } else if (kind < 89) { /* cleanup */
      api->cleanup();
      mix(1);
    } else if (kind < 93) { /* restart: shutdown, then rescan the files */
      api->shutdown();
      mix(api->init());
    } else { /* corrupt one byte of a slot file */
      uint32_t slot = rnd() % 10;
      uint32_t off = rnd() % 80;
      int byte = (int)(rnd() & 0xFF);
      char name[64];
      snprintf(name, sizeof name, "save_slot_%u.sav", slot);
      FILE *f = fopen(name, "r+b");
      if (f) {
        fseek(f, (long)off, SEEK_SET);
        fputc(byte, f);
        fclose(f);
      }
      mix(f != NULL);
    }

    recs[op].result = g_res;
    recs[op].logs = g_log_count;
    recs[op].log_hash = g_log_hash;
    recs[op].files = hash_files();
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
  const uint32_t seeds = SEEDS;
  for (uint32_t seed = 1; seed <= seeds; seed++) {
    run_phase(&C_API, seed, g_recs[0]);
    run_phase(&RUST_API, seed, g_recs[1]);
    for (int op = 0; op < OPS; op++) {
      Rec *c = &g_recs[0][op];
      Rec *r = &g_recs[1][op];
      check(c->result == r->result, seed, op, "results", c->result, r->result);
      check(c->logs == r->logs, seed, op, "log line count", c->logs, r->logs);
      check(c->log_hash == r->log_hash, seed, op, "log text", c->log_hash,
            r->log_hash);
      check(c->files == r->files, seed, op, "slot files", c->files, r->files);
    }
  }
  clear_files();

  printf("save parity: %llu checks, %llu mismatches (%u seeds x %d ops)\n",
         (unsigned long long)g_checks, (unsigned long long)g_fail, seeds, OPS);
  if (PARITY_REPORT_ONLY)
    return 0;
  return g_fail == 0 ? 0 : 1;
}
