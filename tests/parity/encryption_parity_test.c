/*
 * encryption_parity_test.c
 *
 * Runs the original C secure storage (src/engine/network/security/
 * encryption.c) and the Rust replacement (libengine_rs,
 * rust/engine_net_encryption) side by side through the same random
 * operation sequences: init and shutdown, player-data encryption, decryption
 * of real and junk legacy hex (odd lengths, signs, blanks, non-hex), password
 * hashing and verification with high bytes, salts, key rotation by expiry and
 * by hand, rotation checks with the clock going back, and stats.
 *
 * The Rust side writes player data as ChaCha20-Poly1305 format v2 and hashes
 * passwords with Argon2id, so those outputs differ from C by design. What
 * must still match C, and is compared after every call:
 * - Legacy (C-written) player data: Rust decrypts it byte for byte like C,
 *   including junk input. That proves the legacy key schedule (the
 *   time-seeded LCG, advanced where C advances it) is unchanged.
 * - Legacy password hashes: Rust's verify accepts exactly the C hashes C
 *   accepts.
 * - Return values, statistics, key rotations and engine clock reads.
 * - Log lines, except for the operations whose messages changed (init,
 *   encrypt, decrypt, hashing, salts).
 * Checked on the Rust side only:
 * - Every v2 record has the header, the exact length, and untouched bytes
 *   after the terminator. It decrypts to the input, and fails after a flipped
 *   digit or under another player id.
 * - Argon2 hashes and OS salts are 64 lowercase hex digits. Argon2 hashes
 *   verify only for the right password.
 * Argon2id is deliberately slow, so password operations are capped per seed.
 *
 * The driver owns the clocks: `time` (which seeds both key generators) and
 * the engine's `get_current_time_ms`.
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

/* Rust-only (format v2) entry points. */
bool encryption_player_data_is_legacy(const char *encrypted_data);
bool encryption_migrate_player_data(uint64_t player_id,
                                    const char *encrypted_data,
                                    char *migrated_output, size_t output_size);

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

/* Cleared for operations whose log messages changed on the Rust side. */
static bool g_logs = true;

static void compare_records(void) {
  same_u64(g_rec[0].clock_reads, g_rec[1].clock_reads, "clock reads");
  if (!g_logs)
    return;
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

/* Successful decryptions the driver made on the Rust side alone. */
static uint32_t g_rust_decrypts;

static void compare_stats(void) {
  uint32_t c[3], r[3];
  BOTH(c_ref_encryption_get_statistics(&c[0], &c[1], &c[2]),
       encryption_get_statistics(&r[0], &r[1], &r[2]));
  same_u64(c[0], r[0], "stats encryptions");
  same_u64(c[1] + g_rust_decrypts, r[1], "stats decryptions");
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
static int g_password_budget; /* Argon2 operations left in this seed */

/* The v2 record size, terminator included. */
static size_t record_size(size_t len) { return 6 + 2 * (12 + len + 16) + 1; }

static bool lower_hex(const char *s, size_t n) {
  for (size_t i = 0; i < n; i++)
    if (!((s[i] >= '0' && s[i] <= '9') || (s[i] >= 'a' && s[i] <= 'f')))
      return false;
  return true;
}

/* 0xA5 from `from` to `to`: nothing was written there. */
static bool untouched(const char *buf, size_t from, size_t to) {
  for (size_t i = from; i < to; i++)
    if ((uint8_t)buf[i] != 0xA5)
      return false;
  return true;
}

static bool rust_decrypt(uint64_t player, const char *record, char *out,
                         size_t size) {
  bool ok = encryption_decrypt_player_data(player, record, out, size);
  if (ok)
    g_rust_decrypts++;
  return ok;
}

/* Checks a v2 record the Rust side just wrote for `player` from g_in. */
static void check_record(uint64_t player, size_t size) {
  static char tmp[BUF], plain[BUF];
  size_t len = strlen(g_in), need = record_size(len);
  g_checks++;
  if (strncmp(g_out_r, "GEPD2:", 6) != 0 || strlen(g_out_r) != need - 1 ||
      !lower_hex(g_out_r + 6, need - 7) || !untouched(g_out_r, need, size))
    report("v2 record shape", strlen(g_out_r), need - 1);
  same_u64(encryption_player_data_is_legacy(g_out_r), 0, "v2 is not legacy");
  memset(plain, 0, sizeof plain);
  same_u64(rust_decrypt(player, g_out_r, plain, len + 1), 1, "v2 decrypts");
  same_bytes(plain, g_in, len + 1, "v2 round trip");
  memcpy(tmp, g_out_r, need);
  size_t at = 6 + below((uint32_t)(need - 7));
  tmp[at] = tmp[at] == '0' ? '1' : '0';
  same_u64(rust_decrypt(player, tmp, plain, BUF), 0, "tampered v2 rejected");
  same_u64(rust_decrypt(player ^ 1, g_out_r, plain, BUF), 0,
           "v2 under another player rejected");
}

static void step(void) {
  bool rc = false, rr = false;
  g_logs = true;
  switch (below(22)) {
  case 0: {
    g_op = "init";
    g_logs = false;
    uint64_t interval = pick_interval();
    BOTH(rc = c_ref_encryption_init(interval),
         rr = encryption_init(interval));
    g_rust_decrypts = 0; /* init clears the statistics */
    break;
  }
  case 1:
    g_op = "shutdown";
    if (below(4) == 0) {
      BOTH(c_ref_encryption_shutdown(), encryption_shutdown());
      g_rust_decrypts = 0;
    }
    break;
  case 2:
  case 3:
  case 4:
  case 5: {
    g_op = "encrypt";
    g_logs = false;
    uint64_t player = pick_player();
    size_t len = text_length();
    random_text(g_in, len);
    /* v2 needs room for the whole record; smaller buffers are refused by
     * Rust (C cut the hex), which the Rust unit tests cover. */
    size_t size = below(30) == 0 ? 0 : record_size(len) + below(3) * below(40);
    if (size > BUF)
      size = BUF;
    int nulls = below(30);
    memset(g_out_c, 0xA5, BUF);
    memset(g_out_r, 0xA5, BUF);
    BOTH(rc = c_ref_encryption_encrypt_player_data(
             player, nulls == 0 ? NULL : g_in, nulls == 1 ? NULL : g_out_c,
             size),
         rr = encryption_encrypt_player_data(
             player, nulls == 0 ? NULL : g_in, nulls == 1 ? NULL : g_out_r,
             size));
    if (rc && rr && nulls > 1)
      check_record(player, size);
    if (rc && g_out_c[0])
      memcpy(g_last_hex, g_out_c, BUF); /* legacy, for the decrypt case */
    break;
  }
  case 6:
  case 7:
  case 8:
  case 9: {
    g_op = "decrypt";
    g_logs = false; /* Rust warns when it reads legacy data */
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
    g_logs = false;
    if (g_password_budget == 0)
      break;
    g_password_budget--;
    static char password[80], salt[80], original[80], argon[128], argon2[128];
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
    same_u64(rc, rr, "hash return value");
    if (rr) {
      g_checks++;
      if (g_out_r[64] != '\0' || !lower_hex(g_out_r, 64) ||
          !untouched(g_out_r, 65, 128))
        report("argon2 hash shape", strlen(g_out_r), 64);
    }
    if (!rc || !rr)
      break;
    memcpy(g_last_hash, g_out_c, 128);
    memcpy(argon, g_out_r, 128);
    memcpy(argon2, g_out_r, 128);
    strcpy(original, password);
    /* verify: the right hash, a changed one, or the wrong password */
    g_op = "verify_password";
    int how = below(4);
    if (how == 1) {
      size_t at = below(66);
      char ch = (char)(32 + below(95));
      g_last_hash[at] = ch;
      argon2[at] = ch;
    }
    if (how == 2 && password[0])
      password[below((uint32_t)strlen(password))] ^= 1;
    int vnull = below(30);
    /* Legacy (C) hashes: Rust accepts exactly what C accepts. */
    BOTH(rc = c_ref_encryption_verify_password(
             vnull == 0 ? NULL : password, vnull == 1 ? NULL : g_last_hash,
             vnull == 2 ? NULL : salt),
         rr = encryption_verify_password(
             vnull == 0 ? NULL : password, vnull == 1 ? NULL : g_last_hash,
             vnull == 2 ? NULL : salt));
    /* Argon2 hashes: only the right password and the unchanged hash. */
    bool expect = vnull > 2 && strcmp(password, original) == 0 &&
                  strcmp(argon2, argon) == 0;
    same_u64(expect,
             encryption_verify_password(vnull == 0 ? NULL : password,
                                        vnull == 1 ? NULL : argon2,
                                        vnull == 2 ? NULL : salt),
             "argon2 verify");
    break;
  }
  case 13: {
    g_op = "generate_salt";
    g_logs = false;
    size_t size = below(20) == 0 ? 0 : 65 + below(16);
    int nulls = below(30);
    memset(g_out_c, 0xA5, 128);
    memset(g_out_r, 0xA5, 128);
    BOTH(rc = c_ref_encryption_generate_salt(nulls == 0 ? NULL : g_out_c,
                                             size),
         rr = encryption_generate_salt(nulls == 0 ? NULL : g_out_r, size));
    /* Rust salts come from the OS (C's LCG still advances on both sides,
     * which the legacy decryptions check). */
    if (rr) {
      g_checks++;
      if (g_out_r[64] != '\0' || !lower_hex(g_out_r, 64) ||
          !untouched(g_out_r, 65, 128))
        report("salt shape", strlen(g_out_r), 64);
    }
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
    if (mask & 2)
      r[1] -= g_rust_decrypts; /* the driver's Rust-only decryptions */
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
    g_password_budget = 2;
    for (g_step = 0; g_step < steps; g_step++)
      step();
    g_op = "shutdown";
    BOTH(c_ref_encryption_shutdown(), encryption_shutdown());
    g_rust_decrypts = 0;
  }
  printf("encryption parity: %u seeds x %u steps, %lu comparisons, "
         "%lu mismatches\n",
         seeds, steps, g_checks, g_fail);
  if (g_fail && !PARITY_REPORT_ONLY)
    return 1;
  return 0;
}
