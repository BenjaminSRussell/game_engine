/*
 * dialogue_parity_test.c
 *
 * Runs the original C dialogue system (src/engine/gameplay/dialogue_system.c,
 * built with -ffp-contract=off and its exported names renamed to c_ref_*) and
 * the Rust port (libengine_rs, rust/engine_gameplay_dialogue) on the same seeded
 * sequence of operations.
 *
 * The tree table and the session are process-wide state, so the driver runs
 * the two sides in two phases per seed: the C phase, then the Rust phase, each
 * from a shut-down state. After every operation it compares the return values,
 * the strings, the log lines (count and a hash of each format string) and, for
 * exports, the bytes written to the file.
 *
 * The operations include invalid indices, full nodes and choices, unknown
 * condition kinds, long texts and names that must be truncated, and reads past
 * the end of a tree.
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
#define EXPORT_FILE "dialogue_export.txt"

/* ---- the original C implementation (exported names renamed by the build) ---- */
bool c_ref_dialogue_init(void);
void c_ref_dialogue_shutdown(void);
u32 c_ref_dialogue_create_tree(const char *dialogue_id, u32 npc_id);
bool c_ref_dialogue_add_node(u32 dialogue_index, const char *text, const char *speaker);
bool c_ref_dialogue_add_choice(u32 dialogue_index, u32 node_index, u32 choice_node_index);
bool c_ref_dialogue_add_condition(u32 dialogue_index, u32 node_index, int type, u32 param1,
                                  u32 param2);
bool c_ref_dialogue_start_conversation(u32 dialogue_index, u32 participant_entity);
void c_ref_dialogue_end_conversation(void);
bool c_ref_dialogue_is_active(void);
const char *c_ref_dialogue_get_current_text(void);
const char *c_ref_dialogue_get_current_speaker(void);
u32 c_ref_dialogue_get_choice_count(void);
bool c_ref_dialogue_get_choice_text(u32 choice_index, char *out_text, u32 max_length);
bool c_ref_dialogue_select_choice(u32 choice_index);
bool c_ref_dialogue_advance_to_next(void);
u32 c_ref_dialogue_find_by_npc(u32 npc_id);
u32 c_ref_dialogue_find_by_id(const char *dialogue_id);
bool c_ref_dialogue_set_start_node(u32 dialogue_index, u32 node_index);
bool c_ref_dialogue_set_end_node(u32 dialogue_index, u32 node_index);
void c_ref_dialogue_get_session_info(char *out_info, u32 max_length);
bool c_ref_dialogue_export_tree(u32 dialogue_index, const char *filename);

/* ---- the Rust port (rust/engine_gameplay_dialogue) ---- */
bool dialogue_init(void);
void dialogue_shutdown(void);
u32 dialogue_create_tree(const char *dialogue_id, u32 npc_id);
bool dialogue_add_node(u32 dialogue_index, const char *text, const char *speaker);
bool dialogue_add_choice(u32 dialogue_index, u32 node_index, u32 choice_node_index);
bool dialogue_add_condition(u32 dialogue_index, u32 node_index, int type, u32 param1,
                            u32 param2);
bool dialogue_start_conversation(u32 dialogue_index, u32 participant_entity);
void dialogue_end_conversation(void);
bool dialogue_is_active(void);
const char *dialogue_get_current_text(void);
const char *dialogue_get_current_speaker(void);
u32 dialogue_get_choice_count(void);
bool dialogue_get_choice_text(u32 choice_index, char *out_text, u32 max_length);
bool dialogue_select_choice(u32 choice_index);
bool dialogue_advance_to_next(void);
u32 dialogue_find_by_npc(u32 npc_id);
u32 dialogue_find_by_id(const char *dialogue_id);
bool dialogue_set_start_node(u32 dialogue_index, u32 node_index);
bool dialogue_set_end_node(u32 dialogue_index, u32 node_index);
void dialogue_get_session_info(char *out_info, u32 max_length);
bool dialogue_export_tree(u32 dialogue_index, const char *filename);

/* One side of the comparison, so both run the same driver code. */
typedef struct {
  bool (*init)(void);
  void (*shutdown)(void);
  u32 (*create)(const char *, u32);
  bool (*add_node)(u32, const char *, const char *);
  bool (*add_choice)(u32, u32, u32);
  bool (*add_condition)(u32, u32, int, u32, u32);
  bool (*start)(u32, u32);
  void (*end)(void);
  bool (*is_active)(void);
  const char *(*text)(void);
  const char *(*speaker)(void);
  u32 (*choice_count)(void);
  bool (*choice_text)(u32, char *, u32);
  bool (*select)(u32);
  bool (*advance)(void);
  u32 (*find_npc)(u32);
  u32 (*find_id)(const char *);
  bool (*set_start)(u32, u32);
  bool (*set_end)(u32, u32);
  void (*session_info)(char *, u32);
  bool (*export_tree)(u32, const char *);
} DialogueApi;

static const DialogueApi C_API = {
    c_ref_dialogue_init,          c_ref_dialogue_shutdown,
    c_ref_dialogue_create_tree,   c_ref_dialogue_add_node,
    c_ref_dialogue_add_choice,    c_ref_dialogue_add_condition,
    c_ref_dialogue_start_conversation, c_ref_dialogue_end_conversation,
    c_ref_dialogue_is_active,     c_ref_dialogue_get_current_text,
    c_ref_dialogue_get_current_speaker, c_ref_dialogue_get_choice_count,
    c_ref_dialogue_get_choice_text, c_ref_dialogue_select_choice,
    c_ref_dialogue_advance_to_next, c_ref_dialogue_find_by_npc,
    c_ref_dialogue_find_by_id,    c_ref_dialogue_set_start_node,
    c_ref_dialogue_set_end_node,  c_ref_dialogue_get_session_info,
    c_ref_dialogue_export_tree,
};

static const DialogueApi RUST_API = {
    dialogue_init,          dialogue_shutdown,
    dialogue_create_tree,   dialogue_add_node,
    dialogue_add_choice,    dialogue_add_condition,
    dialogue_start_conversation, dialogue_end_conversation,
    dialogue_is_active,     dialogue_get_current_text,
    dialogue_get_current_speaker, dialogue_get_choice_count,
    dialogue_get_choice_text, dialogue_select_choice,
    dialogue_advance_to_next, dialogue_find_by_npc,
    dialogue_find_by_id,    dialogue_set_start_node,
    dialogue_set_end_node,  dialogue_get_session_info,
    dialogue_export_tree,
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
static uint64_t g_last;

static void mix(uint64_t v) {
  g_last = v;
  g_res = fnv(g_res, &v, sizeof v);
}

static void mix_bytes(const void *p, size_t n) {
  mix((uint64_t)n);
  g_res = fnv(g_res, p, n);
}

static void mix_str(const char *s) {
  if (!s) {
    mix(~0ull);
    return;
  }
  mix_bytes(s, strlen(s));
}

/* ---- seeded operation stream: draws never depend on results ---- */
static uint64_t g_rng;

static uint32_t rnd(void) {
  g_rng ^= g_rng << 13;
  g_rng ^= g_rng >> 7;
  g_rng ^= g_rng << 17;
  return (uint32_t)(g_rng >> 16);
}

/* ---- text pool: short, empty, long (truncated), and names that need truncation ---- */
static const char *const SHORT_TEXTS[] = {"Hello, traveller.", "", "Buy something?",
                                          "Farewell.", "Choose wisely."};
static const char *const NAMES[] = {"quest_a", "quest_b", "merchant", "guard"};
static const char *const LONG_NAME =
    "npc_talk_long_identifier_exceeding_the_sixty_three_byte_limit_for_ids_xxxxxxxx";
static const char *const SPEAKERS[] = {"Mara", "Guard", "Narrator"};
static char g_long_text[1100];

static void build_long_text(void) {
  memset(g_long_text, 'T', sizeof g_long_text - 1);
  g_long_text[sizeof g_long_text - 1] = '\0';
}

/* ---- buffers ---- */
static char g_buf[256];

/* ---- one phase: a whole seed on one side ---- */
typedef struct {
  uint64_t result;
  uint64_t logs;
  uint64_t log_hash;
  uint64_t file;
  uint32_t kind;
  uint64_t last;
} Rec;

static Rec g_recs[2][OPS];

static uint64_t hash_export_file(void) {
  FILE *f = fopen(EXPORT_FILE, "rb");
  if (!f)
    return fnv(FNV_BASIS, "absent", 6);
  uint64_t h = fnv(FNV_BASIS, "present", 7);
  unsigned char buf[4096];
  size_t n;
  while ((n = fread(buf, 1, sizeof buf, f)) > 0)
    h = fnv(h, buf, n);
  fclose(f);
  return h;
}

static void run_phase(const DialogueApi *api, uint32_t seed, Rec *recs) {
  remove(EXPORT_FILE);
  api->shutdown();
  api->init();
  g_rng = (uint64_t)seed * 0x9E3779B97F4A7C15ull + 7;

  for (int op = 0; op < OPS; op++) {
    g_res = FNV_BASIS;
    g_log_count = 0;
    g_log_hash = FNV_BASIS;
    uint64_t file_hash = FNV_BASIS;

    uint32_t kind = rnd() % 100;
    g_last = 0;
    if (kind < 5) { /* create */
      uint32_t r = rnd();
      const char *id = (r % 7 == 0) ? LONG_NAME : NAMES[r % 4];
      mix(api->create(id, rnd() % 4));
    } else if (kind < 25) { /* add node */
      uint32_t d = rnd() % 7;
      uint32_t r = rnd();
      const char *text;
      if (r % 10 == 0)
        text = NULL;
      else if (r % 10 == 1)
        text = g_long_text;
      else
        text = SHORT_TEXTS[r % 5];
      uint32_t s = rnd();
      const char *speaker = (s % 8 == 0) ? NULL : SPEAKERS[s % 3];
      mix(api->add_node(d, text, speaker));
    } else if (kind < 35) { /* add choice */
      uint32_t d = rnd() % 7;
      uint32_t n = rnd() % 14;
      uint32_t c = rnd() % 14;
      mix(api->add_choice(d, n, c));
    } else if (kind < 45) { /* add condition */
      uint32_t d = rnd() % 7;
      uint32_t n = rnd() % 14;
      int type = (int)(rnd() % 8);
      uint32_t p1 = rnd();
      uint32_t p2 = rnd();
      mix(api->add_condition(d, n, type, p1, p2));
    } else if (kind < 50) { /* set start node */
      uint32_t d = rnd() % 7;
      uint32_t n = rnd() % 14;
      mix(api->set_start(d, n));
    } else if (kind < 55) { /* set end node */
      uint32_t d = rnd() % 7;
      uint32_t n = rnd() % 14;
      mix(api->set_end(d, n));
    } else if (kind < 65) { /* start conversation */
      uint32_t d = rnd() % 7;
      uint32_t p = rnd();
      mix(api->start(d, p));
    } else if (kind < 70) { /* end conversation */
      api->end();
      mix(1);
    } else if (kind < 80) { /* select choice */
      mix(api->select(rnd() % 9));
    } else if (kind < 88) { /* advance */
      mix(api->advance());
    } else if (kind < 94) { /* queries on the session */
      uint32_t ci = rnd() % 9;
      uint32_t len = 1 + rnd() % 40;
      mix(api->is_active());
      mix_str(api->text());
      mix_str(api->speaker());
      mix(api->choice_count());
      memset(g_buf, 0xAA, sizeof g_buf);
      bool ok = api->choice_text(ci, g_buf, len);
      mix(ok);
      if (ok)
        mix_bytes(g_buf, len);
    } else if (kind < 96) { /* find */
      uint32_t r = rnd();
      mix(api->find_npc(r % 4));
      mix(api->find_id(NAMES[r % 4]));
    } else if (kind < 98) { /* session info */
      uint32_t len = 1 + rnd() % 80;
      memset(g_buf, 0xAA, sizeof g_buf);
      api->session_info(g_buf, len);
      mix_bytes(g_buf, len);
    } else { /* export */
      uint32_t d = rnd() % 7;
      bool ok = api->export_tree(d, EXPORT_FILE);
      mix(ok);
      file_hash = hash_export_file();
    }

    recs[op].result = g_res;
    recs[op].logs = g_log_count;
    recs[op].log_hash = g_log_hash;
    recs[op].file = file_hash;
    recs[op].kind = kind;
    recs[op].last = g_last;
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
  build_long_text();
  for (uint32_t seed = 1; seed <= SEEDS; seed++) {
    run_phase(&C_API, seed, g_recs[0]);
    run_phase(&RUST_API, seed, g_recs[1]);
    for (int op = 0; op < OPS; op++) {
      Rec *c = &g_recs[0][op];
      Rec *r = &g_recs[1][op];
      if (c->result != r->result && g_fail < 20)
        printf("  kind %u: C last=%llx, Rust last=%llx\n", c->kind,
               (unsigned long long)c->last, (unsigned long long)r->last);
      check(c->result == r->result, seed, op, "results", c->result, r->result);
      check(c->logs == r->logs, seed, op, "log line count", c->logs, r->logs);
      check(c->log_hash == r->log_hash, seed, op, "log text", c->log_hash, r->log_hash);
      check(c->file == r->file, seed, op, "export file", c->file, r->file);
    }
  }
  remove(EXPORT_FILE);

  printf("dialogue parity: %llu checks, %llu mismatches (%d seeds x %d ops)\n",
         (unsigned long long)g_checks, (unsigned long long)g_fail, SEEDS, OPS);
  if (PARITY_REPORT_ONLY)
    return 0;
  return g_fail == 0 ? 0 : 1;
}
