/*
 * anticheat_parity_test.c
 *
 * Runs the original C anti-cheat (src/engine/network/security/
 * authentication.c, built with -ffp-contract=off) and the Rust port
 * (libengine_rs, rust/engine_net_anticheat) side by side through the same
 * random operation sequences: init and shutdown, settings (zero, negative,
 * NaN and infinite limits; thresholds from 0), movement updates (random
 * walks, jumps, NaN and infinite coordinates, repeated and earlier
 * timestamps), hits and misses, client hashes, kicks and bans (known and
 * unknown players, NULL names and reasons, names over 63 characters).
 *
 * After every call it compares the return value, the statistics, the ban
 * state of every player id in play, how many times each side read the
 * engine clock, and every log line (which carries the speeds and distances
 * to two decimals).
 */

#include "network/security/authentication.h"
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

/* ---- the original C implementation, renamed by the build ---- */
bool c_ref_anticheat_init(uint32_t max_players);
void c_ref_anticheat_shutdown(void);
bool c_ref_anticheat_validate_movement(uint64_t player_id,
                                       const char *username,
                                       Vec3 new_position, Vec3 new_velocity,
                                       uint64_t timestamp);
bool c_ref_anticheat_validate_combat(uint64_t player_id, const char *username,
                                     uint64_t timestamp, bool hit_registered);
bool c_ref_anticheat_validate_client(uint64_t player_id, const char *username,
                                     uint64_t timestamp, uint32_t client_hash);
void c_ref_anticheat_ban_player(uint64_t player_id, const char *reason);
void c_ref_anticheat_kick_player(uint64_t player_id, const char *reason);
bool c_ref_anticheat_is_player_banned(uint64_t player_id);
void c_ref_anticheat_get_statistics(uint32_t *total_bans,
                                    uint32_t *total_kicks,
                                    uint32_t *speed_hacks, uint32_t *fly_hacks,
                                    uint32_t *combat_hacks);
void c_ref_anticheat_update_settings(float max_speed, float max_vertical_speed,
                                     uint32_t max_attacks_per_second,
                                     uint32_t violation_threshold);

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

/* ---- the shared logger and clock ---- */
enum { SIDE_C = 0, SIDE_RUST = 1 };
static int g_side = SIDE_C;

typedef struct {
  uint64_t log_hash;
  uint32_t logs, clock_reads;
  char first_log[200];
} Record;
static Record g_rec[2];

static uint64_t fnv(uint64_t h, const void *p, size_t n) {
  const uint8_t *b = p;
  for (size_t i = 0; i < n; i++)
    h = (h ^ b[i]) * 1099511628211ull;
  return h;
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

static void compare_records(void) {
  same_u64(g_rec[0].clock_reads, g_rec[1].clock_reads, "clock reads");
  same_u64(g_rec[0].logs, g_rec[1].logs, "log lines");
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

/* ---- inputs ---- */
#define PLAYERS 6
static uint64_t player_id(int k) {
  return k == PLAYERS - 1 ? 0xFFFFFFFFFFFFFFFFull : (uint64_t)k * 1000 + 7;
}

static char g_long_name[120];
static const char *pick_name(void) {
  static const char *const names[] = {"alice", "bob", "", "x y z"};
  switch (below(8)) {
  case 0:
    return NULL;
  case 1:
    return g_long_name;
  default:
    return names[below(4)];
  }
}

static float special(float normal) {
  switch (below(60)) {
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
  default:
    return normal;
  }
}

static Vec3 vec(float x, float y, float z) {
  Vec3 v;
  memset(&v, 0, sizeof v);
  v.x = x;
  v.y = y;
  v.z = z;
  return v;
}

static Vec3 g_pos[PLAYERS];
static uint64_t g_last_t[PLAYERS];

static void compare_state(void) {
  uint32_t c[5], r[5];
  BOTH(c_ref_anticheat_get_statistics(&c[0], &c[1], &c[2], &c[3], &c[4]),
       anticheat_get_statistics(&r[0], &r[1], &r[2], &r[3], &r[4]));
  static const char *const what[5] = {"stats bans", "stats kicks",
                                      "stats speed", "stats fly",
                                      "stats combat"};
  for (int i = 0; i < 5; i++)
    same_u64(c[i], r[i], what[i]);
  for (int k = 0; k < PLAYERS; k++) {
    bool bc = false, br = false;
    BOTH(bc = c_ref_anticheat_is_player_banned(player_id(k)),
         br = anticheat_is_player_banned(player_id(k)));
    same_u64(bc, br, "is_player_banned");
  }
}

static void step(void) {
  bool rc = false, rr = false;
  int k = (int)below(PLAYERS);
  uint64_t id = player_id(k);
  const char *name = pick_name();
  switch (below(24)) {
  case 0: {
    g_op = "init";
    if (below(3))
      break;
    uint32_t max = below(4) ? below(100) : 0;
    BOTH(rc = c_ref_anticheat_init(max), rr = anticheat_init(max));
    break;
  }
  case 1:
    g_op = "shutdown";
    if (below(6) == 0)
      BOTH(c_ref_anticheat_shutdown(), anticheat_shutdown());
    break;
  case 2: {
    g_op = "update_settings";
    float speed = special(rnd_float(-1.0f, 30.0f));
    float vertical = special(rnd_float(-1.0f, 12.0f));
    uint32_t attacks = below(8);
    uint32_t threshold = below(5) == 0 ? 0 : below(14);
    BOTH(c_ref_anticheat_update_settings(speed, vertical, attacks, threshold),
         anticheat_update_settings(speed, vertical, attacks, threshold));
    break;
  }
  case 3:
  case 4:
  case 5:
  case 6:
  case 7:
  case 8:
  case 9: {
    g_op = "validate_movement";
    float scale = below(4) == 0 ? 80.0f : 8.0f;
    Vec3 pos = vec(special(g_pos[k].x + rnd_float(-scale, scale)),
                   g_pos[k].y + rnd_float(-2.0f, 2.0f),
                   special(g_pos[k].z + rnd_float(-scale, scale)));
    Vec3 vel = vec(rnd_float(-5.0f, 5.0f), special(rnd_float(-9.0f, 9.0f)),
                   rnd_float(-5.0f, 5.0f));
    uint64_t t;
    switch (below(10)) {
    case 0:
      t = g_last_t[k]; /* same timestamp */
      break;
    case 1:
      t = g_last_t[k] > 500 ? g_last_t[k] - below(500) : 0; /* back */
      break;
    case 2:
      t = g_last_t[k] + 1000 + below(5000);
      break;
    default:
      t = g_last_t[k] + 1 + below(1200);
      break;
    }
    BOTH(rc = c_ref_anticheat_validate_movement(id, name, pos, vel, t),
         rr = anticheat_validate_movement(id, name, pos, vel, t));
    g_pos[k] = pos;
    g_last_t[k] = t;
    break;
  }
  case 10:
  case 11:
  case 12:
  case 13: {
    g_op = "validate_combat";
    uint64_t t = g_last_t[k] + below(400);
    if (below(10) == 0)
      t = below(3000);
    bool hit_registered = below(6) != 0;
    BOTH(rc = c_ref_anticheat_validate_combat(id, name, t, hit_registered),
         rr = anticheat_validate_combat(id, name, t, hit_registered));
    g_last_t[k] = t;
    break;
  }
  case 14: {
    g_op = "validate_client";
    uint32_t hash = below(3) ? 0 : rnd();
    uint64_t t = g_last_t[k];
    BOTH(rc = c_ref_anticheat_validate_client(id, name, t, hash),
         rr = anticheat_validate_client(id, name, t, hash));
    break;
  }
  case 15: {
    g_op = "ban";
    if (below(4))
      break;
    const char *reason = below(5) == 0 ? NULL : "manual ban";
    uint64_t who = below(5) == 0 ? 424242 : id;
    BOTH(c_ref_anticheat_ban_player(who, reason),
         anticheat_ban_player(who, reason));
    break;
  }
  case 16: {
    g_op = "kick";
    const char *reason = below(5) == 0 ? NULL : "afk";
    uint64_t who = below(5) == 0 ? 424242 : id;
    BOTH(c_ref_anticheat_kick_player(who, reason),
         anticheat_kick_player(who, reason));
    break;
  }
  case 17: {
    g_op = "statistics (nulls)";
    uint32_t c[5], r[5];
    for (int i = 0; i < 5; i++)
      c[i] = r[i] = 77;
    int m = (int)below(32);
    BOTH(c_ref_anticheat_get_statistics(m & 1 ? &c[0] : NULL,
                                        m & 2 ? &c[1] : NULL,
                                        m & 4 ? &c[2] : NULL,
                                        m & 8 ? &c[3] : NULL,
                                        m & 16 ? &c[4] : NULL),
         anticheat_get_statistics(m & 1 ? &r[0] : NULL, m & 2 ? &r[1] : NULL,
                                  m & 4 ? &r[2] : NULL, m & 8 ? &r[3] : NULL,
                                  m & 16 ? &r[4] : NULL));
    for (int i = 0; i < 5; i++)
      same_u64(c[i], r[i], "statistics out");
    break;
  }
  default:
    g_op = "clock";
    g_now_ms += below(3) ? below(300) : below(20000);
    break;
  }
  same_u64(rc, rr, "return value");
  compare_state();
}

int main(void) {
  const uint32_t seeds = 200, steps = 1500;
  memset(g_long_name, 'L', sizeof g_long_name - 1);
  for (g_seed = 1; g_seed <= seeds; g_seed++) {
    g_rng = g_seed * 2246822519u + 101;
    g_now_ms = below(3) ? 1000ull * below(100000) : 0;
    for (int k = 0; k < PLAYERS; k++) {
      g_pos[k] = vec(0.0f, 0.0f, 0.0f);
      g_last_t[k] = g_now_ms + below(2000);
    }
    g_op = "init";
    if (below(8)) {
      uint32_t max = below(64);
      bool rc = false, rr = false;
      BOTH(rc = c_ref_anticheat_init(max), rr = anticheat_init(max));
      same_u64(rc, rr, "init");
    }
    for (g_step = 0; g_step < steps; g_step++)
      step();
    g_op = "shutdown";
    BOTH(c_ref_anticheat_shutdown(), anticheat_shutdown());
  }
  printf("anticheat parity: %u seeds x %u steps, %lu comparisons, "
         "%lu mismatches\n",
         seeds, steps, g_checks, g_fail);
  if (g_fail && !PARITY_REPORT_ONLY)
    return 1;
  return 0;
}
