/*
 * status_effects_parity_test.c
 *
 * Runs the original C status effects (src/engine/gameplay/combat/
 * status_effects.c, built with -ffp-contract=off) and the Rust port
 * (libengine_rs, rust/engine_gameplay_status) side by side through the same
 * random operation sequences: init (twice), shutdown, updates with zero,
 * negative, NaN, infinite and huge delta times, effects of every type
 * (including unknown ones) applied with and without a source, with
 * permanent, negative, NaN and infinite durations and magnitudes, stacking
 * past the limit, removal, clearing, every query, the debug dumps, calls
 * while uninitialised, and filling the 1024-entity and 16-slot limits.
 *
 * The driver plays the damage system: it defines damage_event_create,
 * records every event (source and target entity words, amount, type),
 * sometimes returns NULL, and checks the heal flag on the events it hands
 * out. After every call it compares the return value and outputs, every
 * damage event, every log line (the debug dump logs each entity's effects),
 * and the statistics.
 */

#include "ecs/ecs.h"
#include "gameplay/combat/damage.h"
#include "gameplay/combat/status_effects.h"
#include "include/core/logger.h"

#include <math.h>
#include <stdarg.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifndef PARITY_REPORT_ONLY
#define PARITY_REPORT_ONLY 0
#endif

/* Exported by status_effects.c but not declared in its header. */
bool status_sys_has_effect(uint64_t, StatusEffectType);
float status_sys_get_effect_magnitude(uint64_t, StatusEffectType);
float status_sys_get_effect_remaining_time(uint64_t, StatusEffectType);
uint32_t status_sys_get_effect_stack_count(uint64_t, StatusEffectType);
void status_sys_get_statistics(uint32_t *, uint32_t *, uint32_t *);
void status_sys_debug_print_entity(uint64_t);
void status_sys_debug_print_all(void);
bool status_sys_is_initialized(void);

/* ---- the original C implementation, renamed by the build ---- */
void c_ref_status_sys_init(void);
void c_ref_status_sys_shutdown(void);
void c_ref_status_sys_update(float);
void c_ref_status_sys_apply_effect(uint64_t, StatusEffectType, float, float);
void c_ref_status_sys_apply_effect_with_source(uint64_t, StatusEffectType,
                                               float, float, uint64_t);
void c_ref_status_sys_remove_effect(uint64_t, StatusEffectType);
void c_ref_status_sys_clear_all_effects(uint64_t);
bool c_ref_status_sys_has_effect(uint64_t, StatusEffectType);
float c_ref_status_sys_get_effect_magnitude(uint64_t, StatusEffectType);
float c_ref_status_sys_get_effect_remaining_time(uint64_t, StatusEffectType);
uint32_t c_ref_status_sys_get_effect_stack_count(uint64_t, StatusEffectType);
uint32_t c_ref_status_sys_get_active_effects(uint64_t, ActiveEffectInfo *,
                                             uint32_t);
void c_ref_status_sys_get_statistics(uint32_t *, uint32_t *, uint32_t *);
void c_ref_status_sys_debug_print_entity(uint64_t);
void c_ref_status_sys_debug_print_all(void);
bool c_ref_status_sys_is_initialized(void);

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

/* Any NaN matches any NaN (which NaN an operation returns is not part of
 * the contract); everything else bit for bit. */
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

/* ---- the shared logger and damage system ---- */
enum { SIDE_C = 0, SIDE_RUST = 1 };
static int g_side = SIDE_C;

#define MAX_EVENTS 4096
typedef struct {
  uint64_t log_hash, damage_hash;
  uint32_t logs, damage_calls;
  char first_log[200];
  DamageEvent events[MAX_EVENTS];
  uint32_t handed_out;
} Record;
static Record g_rec[2];

static uint64_t fnv(uint64_t h, const void *p, size_t n) {
  const uint8_t *b = p;
  for (size_t i = 0; i < n; i++)
    h = (h ^ b[i]) * 1099511628211ull;
  return h;
}

/* glibc prints a NaN's sign; see same_float. */
static void normalize_nan(char *s) {
  char *p;
  while ((p = strstr(s, "-nan")) != NULL)
    memmove(p, p + 1, strlen(p + 1) + 1);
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
  normalize_nan(text);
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

/* damage_event_create returns NULL for call k when k % g_null_mod ==
 * g_null_rem (g_null_mod 0: never). Set before each operation. */
static uint32_t g_null_mod, g_null_rem;

DamageEvent *damage_event_create(Entity source, Entity target, f32 amount,
                                 DamageType type) {
  Record *rec = &g_rec[g_side];
  uint32_t k = rec->damage_calls++;
  uint32_t words[2];
  memcpy(&words[0], &source, 4);
  memcpy(&words[1], &target, 4);
  float a = isnan(amount) ? NAN : amount;
  int t = (int)type;
  rec->damage_hash = fnv(rec->damage_hash, words, sizeof words);
  rec->damage_hash = fnv(rec->damage_hash, &a, sizeof a);
  rec->damage_hash = fnv(rec->damage_hash, &t, sizeof t);
  if (g_null_mod && k % g_null_mod == g_null_rem)
    return NULL;
  if (rec->handed_out >= MAX_EVENTS)
    return NULL;
  DamageEvent *e = &rec->events[rec->handed_out++];
  memset(e, 0, sizeof *e);
  e->source = source;
  e->target = target;
  e->base_amount = amount;
  e->type = type;
  e->flags = (uint32_t)k << 12; /* the port must only OR in the heal bit */
  return e;
}

static void compare_records(void) {
  same_u64(g_rec[0].logs, g_rec[1].logs, "log lines");
  same_u64(g_rec[0].damage_calls, g_rec[1].damage_calls, "damage events");
  same_u64(g_rec[0].damage_hash, g_rec[1].damage_hash, "damage arguments");
  same_u64(g_rec[0].handed_out, g_rec[1].handed_out, "events handed out");
  for (uint32_t i = 0; i < g_rec[0].handed_out && i < g_rec[1].handed_out;
       i++)
    same_u64(g_rec[0].events[i].flags, g_rec[1].events[i].flags,
             "event flags");
  g_checks++;
  if (g_rec[0].log_hash != g_rec[1].log_hash) {
    report("log text", g_rec[0].log_hash, g_rec[1].log_hash);
    if (g_fail <= 30)
      fprintf(stderr, "  first C log: \"%s\"\n  first Rust log: \"%s\"\n",
              g_rec[0].first_log, g_rec[1].first_log);
  }
}

static void clear_records(void) {
  for (int s = 0; s < 2; s++) {
    g_rec[s].log_hash = g_rec[s].damage_hash = 0;
    g_rec[s].logs = g_rec[s].damage_calls = g_rec[s].handed_out = 0;
    g_rec[s].first_log[0] = '\0';
  }
}

#define BOTH(CALL_C, CALL_R)                                                   \
  do {                                                                         \
    clear_records();                                                           \
    g_side = SIDE_C;                                                           \
    CALL_C;                                                                    \
    g_side = SIDE_RUST;                                                        \
    CALL_R;                                                                    \
    g_side = SIDE_C;                                                           \
    compare_records();                                                         \
  } while (0)

/* ---- inputs ---- */
#define IDS 12
static uint64_t entity_id(void) {
  static const uint64_t ids[IDS] = {
      0, 1, 2, 3, 42, 1000, 0xFFFFFF, 0x1000000, 0x1000001,
      0x123456789ull, 0x7FFFFFFFFFFFFFFFull, 0xFFFFFFFFFFFFFFFFull};
  return ids[below(IDS)];
}

static StatusEffectType effect_type(void) {
  switch (below(20)) {
  case 0:
    return (StatusEffectType)(6 + below(4));
  case 1:
    return (StatusEffectType)0xFFFFFFFFu;
  default:
    return (StatusEffectType)below(6);
  }
}

static float special(float normal) {
  switch (below(50)) {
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

/* ---- one random operation ---- */
static void compare_statistics(void) {
  uint32_t c[3] = {7, 7, 7}, r[3] = {7, 7, 7};
  g_op = "statistics";
  BOTH(c_ref_status_sys_get_statistics(&c[0], &c[1], &c[2]),
       status_sys_get_statistics(&r[0], &r[1], &r[2]));
  same_u64(c[0], r[0], "entities");
  same_u64(c[1], r[1], "slots in use");
  same_u64(c[2], r[2], "active effects");
}

static void step(void) {
  uint32_t op = below(100);
  uint64_t id = entity_id();
  StatusEffectType type = effect_type();
  g_null_mod = below(4) ? 0 : 1 + below(4);
  g_null_rem = g_null_mod ? below(g_null_mod) : 0;

  if (op < 2) {
    g_op = "init";
    BOTH(c_ref_status_sys_init(), status_sys_init());
  } else if (op < 3) {
    g_op = "shutdown";
    BOTH(c_ref_status_sys_shutdown(), status_sys_shutdown());
  } else if (op < 30) {
    float dt;
    switch (below(12)) {
    case 0:
      dt = special(rnd_float(0.0f, 2.0f));
      break;
    case 1:
      dt = 0.0f;
      break;
    default:
      dt = rnd_float(0.0f, 0.3f);
      break;
    }
    g_op = "update";
    BOTH(c_ref_status_sys_update(dt), status_sys_update(dt));
  } else if (op < 55) {
    float duration = below(8) == 0 ? 0.0f : special(rnd_float(-1.0f, 5.0f));
    float magnitude = special(rnd_float(-2.0f, 10.0f));
    g_op = "apply";
    BOTH(c_ref_status_sys_apply_effect(id, type, duration, magnitude),
         status_sys_apply_effect(id, type, duration, magnitude));
  } else if (op < 67) {
    float duration = special(rnd_float(-1.0f, 5.0f));
    float magnitude = special(rnd_float(-2.0f, 10.0f));
    uint64_t source = below(4) ? entity_id() : ((uint64_t)rnd() << 32) | rnd();
    g_op = "apply with source";
    BOTH(c_ref_status_sys_apply_effect_with_source(id, type, duration,
                                                   magnitude, source),
         status_sys_apply_effect_with_source(id, type, duration, magnitude,
                                             source));
  } else if (op < 74) {
    g_op = "remove";
    BOTH(c_ref_status_sys_remove_effect(id, type),
         status_sys_remove_effect(id, type));
  } else if (op < 77) {
    g_op = "clear all";
    BOTH(c_ref_status_sys_clear_all_effects(id),
         status_sys_clear_all_effects(id));
  } else if (op < 85) {
    bool bc = false, br = false;
    float fc = 0, fr = 0;
    uint32_t uc = 0, ur = 0;
    switch (below(4)) {
    case 0:
      g_op = "has effect";
      BOTH(bc = c_ref_status_sys_has_effect(id, type),
           br = status_sys_has_effect(id, type));
      same_u64(bc, br, "has effect");
      break;
    case 1:
      g_op = "magnitude";
      BOTH(fc = c_ref_status_sys_get_effect_magnitude(id, type),
           fr = status_sys_get_effect_magnitude(id, type));
      same_float(fc, fr, "magnitude");
      break;
    case 2:
      g_op = "remaining";
      BOTH(fc = c_ref_status_sys_get_effect_remaining_time(id, type),
           fr = status_sys_get_effect_remaining_time(id, type));
      same_float(fc, fr, "remaining");
      break;
    default:
      g_op = "stack count";
      BOTH(uc = c_ref_status_sys_get_effect_stack_count(id, type),
           ur = status_sys_get_effect_stack_count(id, type));
      same_u64(uc, ur, "stack count");
      break;
    }
  } else if (op < 92) {
    ActiveEffectInfo c[20], r[20];
    memset(c, 0xCD, sizeof c);
    memset(r, 0xCD, sizeof r);
    uint32_t max = below(18);
    bool null_out = below(10) == 0;
    uint32_t nc = 0, nr = 0;
    g_op = "active effects";
    BOTH(nc = c_ref_status_sys_get_active_effects(id, null_out ? NULL : c,
                                                  max),
         nr = status_sys_get_active_effects(id, null_out ? NULL : r, max));
    same_u64(nc, nr, "active count");
    for (uint32_t i = 0; i < nc && i < nr; i++) {
      same_u64(c[i].type, r[i].type, "active type");
      same_float(c[i].duration_remaining, r[i].duration_remaining,
                 "active remaining");
      same_float(c[i].magnitude, r[i].magnitude, "active magnitude");
    }
    g_checks++;
    if (memcmp(c + nc, r + nr, sizeof c - (nc > nr ? nc : nr) * sizeof c[0]) !=
            0 &&
        nc == nr)
      report("bytes past the written effects", 0, 1);
  } else if (op < 94) {
    uint32_t a = 9, b = 9, cc = 9, ra = 9, rb = 9, rc = 9;
    uint32_t which = below(3);
    g_op = "statistics with NULL";
    BOTH(c_ref_status_sys_get_statistics(which == 0 ? NULL : &a,
                                         which == 1 ? NULL : &b,
                                         which == 2 ? NULL : &cc),
         status_sys_get_statistics(which == 0 ? NULL : &ra,
                                   which == 1 ? NULL : &rb,
                                   which == 2 ? NULL : &rc));
    same_u64(a, ra, "stat a");
    same_u64(b, rb, "stat b");
    same_u64(cc, rc, "stat c");
  } else if (op < 96) {
    g_op = "debug entity";
    BOTH(c_ref_status_sys_debug_print_entity(id),
         status_sys_debug_print_entity(id));
  } else if (op < 98) {
    bool c = false, r = false;
    g_op = "is initialized";
    BOTH(c = c_ref_status_sys_is_initialized(),
         r = status_sys_is_initialized());
    same_u64(c, r, "initialized");
  } else if (op < 99) {
    /* Fill towards the 1024-entity limit. */
    g_op = "fill entities";
    uint64_t base = (uint64_t)below(4) << 40;
    uint32_t n = 200 + below(1000);
    float duration = rnd_float(0.0f, 3.0f);
    BOTH(for (uint32_t i = 0; i < n; i++) c_ref_status_sys_apply_effect(
             base + i, EFFECT_SHIELD, duration, 1.0f),
         for (uint32_t i = 0; i < n; i++)
             status_sys_apply_effect(base + i, EFFECT_SHIELD, duration, 1.0f));
  } else {
    /* Fill one entity's 16 slots with distinct types. */
    g_op = "fill slots";
    float duration = rnd_float(0.0f, 3.0f);
    BOTH(for (uint32_t t = 0; t < 18; t++) c_ref_status_sys_apply_effect(
             id, (StatusEffectType)(100 + t), duration, 1.0f),
         for (uint32_t t = 0; t < 18; t++) status_sys_apply_effect(
             id, (StatusEffectType)(100 + t), duration, 1.0f));
  }

  compare_statistics();
  uint32_t entities = 0, slots = 0, active = 0;
  c_ref_status_sys_get_statistics(&entities, &slots, &active);
  if (entities <= 64 || g_step % 50 == 0) {
    g_op = "debug dump";
    BOTH(c_ref_status_sys_debug_print_all(), status_sys_debug_print_all());
  }
}

int main(void) {
  const uint32_t seeds = 120, steps = 2500;
  for (g_seed = 1; g_seed <= seeds; g_seed++) {
    g_rng = g_seed * 2246822519u + 101;
    /* Some seeds start uninitialised. */
    if (below(5)) {
      g_op = "init";
      BOTH(c_ref_status_sys_init(), status_sys_init());
    }
    for (g_step = 0; g_step < steps; g_step++)
      step();
    g_op = "final shutdown";
    BOTH(c_ref_status_sys_shutdown(), status_sys_shutdown());
  }
  printf("status effects parity: %u seeds x %u steps, %lu comparisons, %lu "
         "mismatches\n",
         seeds, steps, g_checks, g_fail);
  if (g_fail && !PARITY_REPORT_ONLY)
    return 1;
  return 0;
}
