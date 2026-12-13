/*
 * encryption_parity_test.c
 *
 * Runs the original C secure storage (src/engine/network/security/
 * encryption.c) and the Rust port (libengine_rs, rust/engine_net_encryption)
 * side by side through the same random operation sequences: init and
 * shutdown, player-data encryption into buffers of every small size,
 * decryption of real and junk hex (odd lengths, signs, blanks, non-hex),
 * password hashing and verification with high bytes, salts, key rotation by
 * expiry and by hand, rotation checks with the clock going back, and stats.
 *
 * The driver owns the clocks: `time` (which seeds both key generators) and
 * the engine's `get_current_time_ms`. After every call it compares the
 * return value, the whole output buffer, the statistics, how many times
 * each side read the engine clock, and every log line.
 *
 * Inputs where the C code has undefined behaviour (empty salt, hash or salt
 * output under 65 bytes, empty or oversized-for-the-buffer decryption) are
 * not generated; the Rust port refuses them instead.
 */

#include "network/security/encryption.h"
#include "include/core/logger.h"

#include <stdarg.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

#ifndef PARITY_REPORT_ONLY
#define PARITY_REPORT_ONLY 0
#endif

/* ---- the original C implementation, renamed by the build ---- */
bool c_ref_encryption_init(uint64_t key_rotation_interval_ms);
void c_ref_encryption_shutdown(void);
bool c_ref_encryption_encrypt_player_data(uint64_t player_id, const char *data,
                                          char *encrypted_output,
                                          size_t output_size);
bool c_ref_encryption_decrypt_player_data(uint64_t player_id,
                                          const char *encrypted_data,
                                          char *decrypted_output,
                                          size_t output_size);
bool c_ref_encryption_hash_password(const char *password, const char *salt,
                                    char *hash_output, size_t output_size);
bool c_ref_encryption_verify_password(const char *password,
                                      const char *stored_hash,
                                      const char *salt);
bool c_ref_encryption_generate_salt(char *salt_output, size_t output_size);
bool c_ref_encryption_rotate_player_key(uint64_t player_id);
bool c_ref_encryption_rotate_master_key(void);
bool c_ref_encryption_should_rotate_keys(void);
void c_ref_encryption_update_key_rotation_interval(uint64_t interval_ms);
void c_ref_encryption_get_statistics(uint32_t *encryptions,
                                     uint32_t *decryptions,
                                     uint32_t *key_rotations);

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

static void same_bytes(const void *c, const void *r, size_t n,
                       const char *what) {
  g_checks++;
  if (memcmp(c, r, n) != 0) {
    size_t i = 0;
    while (((const uint8_t *)c)[i] == ((const uint8_t *)r)[i])
      i++;
    report(what, ((const uint8_t *)c)[i], ((const uint8_t *)r)[i]);
    if (g_fail <= 30)
      fprintf(stderr, "  first difference at byte %zu of %zu\n", i, n);
  }
}

/* ---- the shared logger and clocks ---- */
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
static time_t g_time;

u64 get_current_time_ms(void) {
  g_rec[g_side].clock_reads++;
  return g_now_ms;
}

/* Both key generators seed from time(NULL); this definition in the test
 * executable is the one both sides link against. */
time_t time(time_t *t) {
  if (t)
    *t = g_time;
  return g_time;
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

static void compare_stats(void) {
  uint32_t c[3], r[3];
  BOTH(c_ref_encryption_get_statistics(&c[0], &c[1], &c[2]),
       encryption_get_statistics(&r[0], &r[1], &r[2]));
  same_u64(c[0], r[0], "stats encryptions");
  same_u64(c[1], r[1], "stats decryptions");
  same_u64(c[2], r[2], "stats key rotations");
}

/* ---- inputs ---- */
#define BUF 9000
static char g_last_hex[BUF]; /* last encryption output (C side) */
static char g_last_hash[BUF];

static void random_text(char *s, size_t n) {
  for (size_t i = 0; i < n; i++) {
    uint8_t b = (uint8_t)(below(4) ? 32 + below(95) : 1 + below(255));
    s[i] = (char)b;
  }
  s[n] = '\0';
}

static size_t text_length(void) {
  switch (below(12)) {
  case 0:
    return 0;
  case 1:
    return 4090 + below(10); /* around the 4096 limit */
  case 2:
    return 100 + below(400);
  default:
    return below(40);
  }
}

static size_t out_size(void) {
  switch (below(6)) {
  case 0:
    return below(8); /* 0..7: cut output, or refused */
  case 1:
    return BUF;
  default:
    return 8 + below(120);
  }
}

static void random_hex(char *s, size_t n) {
  static const char pool[] = "0123456789abcdef0123456789ABCDEF xg-+\t";
  for (size_t i = 0; i < n; i++)
    s[i] = pool[below(sizeof pool - 1)];
  s[n] = '\0';
}

/* ---- operations ---- */
static uint64_t pick_interval(void) {
  static const uint64_t k[] = {0, 1, 500, 1000, 60000, 3600000,
                               UINT64_MAX, UINT64_MAX - 5};
  return below(3) ? k[below(8)] : (uint64_t)rnd() * below(1000);
}

static uint64_t pick_player(void) {
  return below(4) ? below(4) : ((uint64_t)rnd() << 32 | rnd());
}

static char g_in[BUF], g_out_c[BUF], g_out_r[BUF];

static void step(void) {
  bool rc = false, rr = false;
  switch (below(22)) {
  case 0: {
    g_op = "init";
    uint64_t interval = pick_interval();
    BOTH(rc = c_ref_encryption_init(interval),
         rr = encryption_init(interval));
    break;
  }
  case 1:
    g_op = "shutdown";
    if (below(4) == 0)
      BOTH(c_ref_encryption_shutdown(), encryption_shutdown());
    break;
  case 2:
  case 3:
  case 4:
  case 5: {
    g_op = "encrypt";
    uint64_t player = pick_player();
    random_text(g_in, text_length());
    size_t size = out_size();
    int nulls = below(30);
    memset(g_out_c, 0xA5, BUF);
    memset(g_out_r, 0xA5, BUF);
    BOTH(rc = c_ref_encryption_encrypt_player_data(
             player, nulls == 0 ? NULL : g_in, nulls == 1 ? NULL : g_out_c,
             size),
         rr = encryption_encrypt_player_data(
             player, nulls == 0 ? NULL : g_in, nulls == 1 ? NULL : g_out_r,
             size));
    same_bytes(g_out_c, g_out_r, BUF, "encrypted output");
    if (rc && g_out_c[0])
      memcpy(g_last_hex, g_out_c, BUF);
    break;
  }
  case 6:
  case 7:
  case 8:
  case 9: {
    g_op = "decrypt";
    uint64_t player = pick_player();
    size_t len;
    if (below(2) && g_last_hex[0]) {
      memcpy(g_in, g_last_hex, BUF);
      len = strlen(g_in);
      if (below(4) == 0 && len > 1) /* cut it, maybe to an odd length */
        g_in[len = 1 + below((uint32_t)len - 1)] = '\0';
    } else if (below(20) == 0) {
      len = 8190 + below(5); /* around the 8192 limit */
      random_hex(g_in, len);
    } else {
      len = 1 + below(80);
      random_hex(g_in, len);
    }
    /* C writes len/2 bytes and a terminator whatever the size: keep it in
     * bounds. Size 0 is refused before any write. */
    size_t size = below(30) == 0 ? 0 : len / 2 + 1 + below(10);
    int nulls = below(30);
    memset(g_out_c, 0xA5, BUF);
    memset(g_out_r, 0xA5, BUF);
    BOTH(rc = c_ref_encryption_decrypt_player_data(
             player, nulls == 0 ? NULL : g_in, nulls == 1 ? NULL : g_out_c,
             size),
         rr = encryption_decrypt_player_data(
             player, nulls == 0 ? NULL : g_in, nulls == 1 ? NULL : g_out_r,
             size));
    same_bytes(g_out_c, g_out_r, BUF, "decrypted output");
    break;
  }
  case 10:
  case 11:
  case 12: {
    g_op = "hash_password";
    static char password[80], salt[80];
    random_text(password, below(5) == 0 ? 0 : below(60));
    random_text(salt, 1 + below(below(4) ? 70 : 3));
    size_t size = 65 + below(16);
    int nulls = below(30);
    memset(g_out_c, 0xA5, 128);
    memset(g_out_r, 0xA5, 128);
    BOTH(rc = c_ref_encryption_hash_password(
             nulls == 0 ? NULL : password, nulls == 1 ? NULL : salt,
             nulls == 2 ? NULL : g_out_c, nulls == 3 ? 0 : size),
         rr = encryption_hash_password(
             nulls == 0 ? NULL : password, nulls == 1 ? NULL : salt,
             nulls == 2 ? NULL : g_out_r, nulls == 3 ? 0 : size));
    same_bytes(g_out_c, g_out_r, 128, "hash output");
    if (!rc)
      break;
    memcpy(g_last_hash, g_out_c, 128);
    /* verify: the right hash, a changed one, or the wrong password */
    g_op = "verify_password";
    int how = below(4);
    if (how == 1)
      g_last_hash[below(66)] = (char)(32 + below(95));
    if (how == 2 && password[0])
      password[below((uint32_t)strlen(password))] ^= 1;
    int vnull = below(30);
    BOTH(rc = c_ref_encryption_verify_password(
             vnull == 0 ? NULL : password, vnull == 1 ? NULL : g_last_hash,
             vnull == 2 ? NULL : salt),
         rr = encryption_verify_password(
             vnull == 0 ? NULL : password, vnull == 1 ? NULL : g_last_hash,
             vnull == 2 ? NULL : salt));
    break;
  }
  case 13: {
    g_op = "generate_salt";
    size_t size = below(20) == 0 ? 0 : 65 + below(16);
    int nulls = below(30);
    memset(g_out_c, 0xA5, 128);
    memset(g_out_r, 0xA5, 128);
    BOTH(rc = c_ref_encryption_generate_salt(nulls == 0 ? NULL : g_out_c,
                                             size),
         rr = encryption_generate_salt(nulls == 0 ? NULL : g_out_r, size));
    same_bytes(g_out_c, g_out_r, 128, "salt");
    break;
  }
  case 14: {
    g_op = "rotate_player_key";
    uint64_t player = pick_player();
    BOTH(rc = c_ref_encryption_rotate_player_key(player),
         rr = encryption_rotate_player_key(player));
    break;
  }
  case 15:
    g_op = "rotate_master_key";
    BOTH(rc = c_ref_encryption_rotate_master_key(),
         rr = encryption_rotate_master_key());
    break;
  case 16:
    g_op = "should_rotate_keys";
    BOTH(rc = c_ref_encryption_should_rotate_keys(),
         rr = encryption_should_rotate_keys());
    break;
  case 17: {
    g_op = "update_interval";
    uint64_t interval = pick_interval();
    BOTH(c_ref_encryption_update_key_rotation_interval(interval),
         encryption_update_key_rotation_interval(interval));
    break;
  }
  case 18: {
    g_op = "statistics (nulls)";
    uint32_t c[3] = {7, 7, 7}, r[3] = {7, 7, 7};
    int mask = below(8);
    BOTH(c_ref_encryption_get_statistics(mask & 1 ? &c[0] : NULL,
                                         mask & 2 ? &c[1] : NULL,
                                         mask & 4 ? &c[2] : NULL),
         encryption_get_statistics(mask & 1 ? &r[0] : NULL,
                                   mask & 2 ? &r[1] : NULL,
                                   mask & 4 ? &r[2] : NULL));
    same_bytes(c, r, sizeof c, "statistics");
    break;
  }
  default:
    g_op = "clock";
    switch (below(5)) {
    case 0:
      g_now_ms += 1000ull * below(7200); /* past most intervals */
      break;
    case 1:
      g_now_ms = g_now_ms > 5000 ? g_now_ms - below(5000) : 0; /* back */
      break;
    default:
      g_now_ms += below(800);
      break;
    }
    if (below(10) == 0)
      g_time += 1;
    break;
  }
  same_u64(rc, rr, "return value");
  compare_stats();
}

int main(void) {
  const uint32_t seeds = 150, steps = 1200;
  for (g_seed = 1; g_seed <= seeds; g_seed++) {
    g_rng = g_seed * 2246822519u + 77;
    g_now_ms = below(4) ? 1000000ull * below(100) : 0;
    g_time = below(10) == 0 ? 0 : (time_t)(1700000000 + below(100000000));
    g_last_hex[0] = '\0';
    for (g_step = 0; g_step < steps; g_step++)
      step();
    g_op = "shutdown";
    BOTH(c_ref_encryption_shutdown(), encryption_shutdown());
  }
  printf("encryption parity: %u seeds x %u steps, %lu comparisons, "
         "%lu mismatches\n",
         seeds, steps, g_checks, g_fail);
  if (g_fail && !PARITY_REPORT_ONLY)
    return 1;
  return 0;
}
