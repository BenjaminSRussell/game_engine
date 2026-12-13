/*
 * string_utils_parity_test.c
 *
 * Runs the original C string helpers (src/engine/core/string_utils.c, built
 * with its exported names renamed to c_ref_*) and the Rust port (libengine_rs,
 * rust/engine_core_string) on the same random inputs. Strings are drawn from
 * a small alphabet with delimiters, whitespace (including \v \f \r), mixed
 * case, digits and high bytes (0x80-0xFF), so case folding, trimming,
 * splitting and the signed-char hash are all exercised. Every function except
 * string_format (variadic, kept in C) is compared on its return value and on
 * the full bytes of every returned string or token array; the in-place
 * lower/upper functions are compared on the rewritten buffer.
 */

#include "include/core/string_utils.h"

#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifndef PARITY_REPORT_ONLY
#define PARITY_REPORT_ONLY 0
#endif

/* The port's full export list (the header does not declare all of them). */
#define DECL(p)                                                              \
  char *p##string_duplicate(const char *);                                   \
  char *p##string_concat(const char *, const char *);                        \
  char *p##string_concat_n(const char **, u32);                              \
  bool p##string_equals(const char *, const char *);                         \
  bool p##string_equals_case_insensitive(const char *, const char *);        \
  char *p##string_substring(const char *, u32, u32);                         \
  i32 p##string_find_char(const char *, char);                               \
  i32 p##string_find_substring(const char *, const char *);                  \
  char **p##string_split(const char *, const char *, u32 *);                 \
  char *p##string_trim(const char *);                                        \
  void p##string_to_lower(char *);                                           \
  void p##string_to_upper(char *);                                           \
  u32 p##string_length(const char *);                                        \
  u32 p##string_hash(const char *);                                          \
  void p##string_free_array(char **, u32);
DECL(c_ref_)
DECL()

#define SEEDS 80
#define OPS 3000

static uint64_t g_rng;
static unsigned long g_checks, g_mismatches;
static int g_seed, g_step;
static const char *g_op = "";

static uint32_t next_u32(void) {
  g_rng ^= g_rng << 13;
  g_rng ^= g_rng >> 7;
  g_rng ^= g_rng << 17;
  return (uint32_t)(g_rng >> 16);
}

static uint32_t below(uint32_t n) { return n ? next_u32() % n : 0; }

static void mismatch(const char *what, long long c, long long r) {
  g_mismatches++;
  if (g_mismatches <= 40)
    printf("MISMATCH seed %d step %d (%s) %s: C %lld, Rust %lld\n", g_seed,
           g_step, g_op, what, c, r);
}

static void same_i(long long c, long long r, const char *what) {
  g_checks++;
  if (c != r)
    mismatch(what, c, r);
}

/* Compares two malloc'ed results (or NULLs) and frees both. */
static void same_str(char *c, char *r, const char *what) {
  same_i(c != NULL, r != NULL, what);
  if (c && r) {
    g_checks++;
    if (strcmp(c, r) != 0)
      mismatch(what, (long long)strlen(c), (long long)strlen(r));
  }
  free(c);
  free(r);
}

static const char ALPHABET[] =
    "aAbBzZ09 ,;,;\t\n\v\f\r-_.\xe9\xc9\xff\x80\xa0";

/* Writes a random string of 0..max chars into buf; may return NULL. */
static const char *rand_str(char *buf, int max) {
  int i, n;
  if (below(25) == 0)
    return NULL;
  n = (int)below((uint32_t)max + 1);
  for (i = 0; i < n; i++)
    buf[i] = ALPHABET[below(sizeof(ALPHABET) - 1)];
  buf[n] = '\0';
  return buf;
}

static void compare_split(const char *s, const char *d) {
  u32 nc = 777, nr = 777, i;
  char **ac = c_ref_string_split(s, d, s && d ? &nc : NULL);
  char **ar = string_split(s, d, s && d ? &nr : NULL);
  same_i(ac != NULL, ar != NULL, "split result");
  if (ac && ar) {
    same_i(nc, nr, "split count");
    for (i = 0; i < nc && i < nr; i++) {
      g_checks++;
      if (strcmp(ac[i], ar[i]) != 0)
        mismatch("split token", i, i);
    }
    c_ref_string_free_array(ac, nc);
    string_free_array(ar, nr);
  }
}

static void run_seed(int seed) {
  char a[48], b[48], wc[48], wr[48];
  g_seed = seed;
  g_rng = 0x243F6A8885A308D3ull ^ (uint64_t)(seed + 1) * 0x9E3779B97F4A7C15ull;
  for (g_step = 0; g_step < OPS; g_step++) {
    const char *s = rand_str(a, 40);
    const char *t = rand_str(b, 6);
    switch (below(13)) {
    case 0:
      g_op = "duplicate";
      same_str(c_ref_string_duplicate(s), string_duplicate(s), "dup");
      break;
    case 1:
      g_op = "concat";
      same_str(c_ref_string_concat(s, t), string_concat(s, t), "concat");
      break;
    case 2: {
      const char *list[5] = {s, t, NULL, "x", s};
      u32 n = below(6);
      g_op = "concat_n";
      {
        const char **l = below(10) ? list : NULL;
        same_str(c_ref_string_concat_n(l, n), string_concat_n(l, n),
                 "concat_n");
      }
      break;
    }
    case 3:
      g_op = "equals";
      same_i(c_ref_string_equals(s, t), string_equals(s, t), "equals");
      same_i(c_ref_string_equals(s, s), string_equals(s, s), "equals self");
      break;
    case 4:
      g_op = "equals_ci";
      if (s && below(2)) { /* same text in a different case mix */
        int i;
        strcpy(wc, s);
        for (i = 0; wc[i]; i++)
          if (below(2))
            wc[i] = (char)(wc[i] ^ 0x20);
        t = wc;
      }
      same_i(c_ref_string_equals_case_insensitive(s, t),
             string_equals_case_insensitive(s, t), "equals_ci");
      break;
    case 5: {
      u32 st = below(45), len = below(3) ? below(50) : 200 + below(800);
      g_op = "substring";
      same_str(c_ref_string_substring(s, st, len), string_substring(s, st, len),
               "substring");
      break;
    }
    case 6: {
      char ch = below(8) ? ALPHABET[below(sizeof(ALPHABET) - 1)] : '\0';
      g_op = "find_char";
      same_i(c_ref_string_find_char(s, ch), string_find_char(s, ch), "find_char");
      break;
    }
    case 7:
      g_op = "find_substring";
      same_i(c_ref_string_find_substring(s, t), string_find_substring(s, t),
             "find_substring");
      break;
    case 8:
    case 9:
      g_op = "split";
      compare_split(s, t);
      break;
    case 10:
      g_op = "trim";
      same_str(c_ref_string_trim(s), string_trim(s), "trim");
      break;
    case 11:
      g_op = "lower_upper";
      if (s) {
        strcpy(wc, s);
        strcpy(wr, s);
      }
      if (below(2)) {
        c_ref_string_to_lower(s ? wc : NULL);
        string_to_lower(s ? wr : NULL);
      } else {
        c_ref_string_to_upper(s ? wc : NULL);
        string_to_upper(s ? wr : NULL);
      }
      if (s) {
        g_checks++;
        if (strcmp(wc, wr) != 0)
          mismatch("case buffer", 0, 1);
      }
      break;
    default:
      g_op = "length_hash";
      same_i(c_ref_string_length(s), string_length(s), "length");
      same_i(c_ref_string_hash(s), string_hash(s), "hash");
      break;
    }
  }
}

int main(void) {
  int seed;
  for (seed = 0; seed < SEEDS; seed++)
    run_seed(seed);
  printf("string utils parity: %lu checks, %lu mismatches (%d seeds x %d ops)\n",
         g_checks, g_mismatches, SEEDS, OPS);
  if (PARITY_REPORT_ONLY)
    return 0;
  return g_mismatches ? 1 : 0;
}
