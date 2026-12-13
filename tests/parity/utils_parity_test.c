/*
 * utils_parity_test.c
 *
 * Runs the original C array and error helpers (src/engine/core/utils.c,
 * built with array_shuffle, array_bsearch and error_code_to_string renamed
 * to c_ref_*) and the Rust port (libengine_rs, rust/engine_core_utils) on
 * the same inputs.
 *  - array_shuffle: both sides shuffle a copy of the same random buffer
 *    after the same srand() seed, with element sizes from 1 to 24 bytes; the
 *    buffers must match byte for byte, and the next rand() value must match
 *    too, so both consumed the same number of draws.
 *  - array_bsearch: sorted arrays (with duplicates) of 4-byte and 12-byte
 *    records, searched for present and absent keys; the returned index and
 *    the number of compare calls must match, so both probe the same order.
 *  - error_code_to_string: every code from -4 to 12, compared as strings.
 * Null array, null key and count 0 are compared as well.
 */

#include "include/core/utils.h"

#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifndef PARITY_REPORT_ONLY
#define PARITY_REPORT_ONLY 0
#endif

#define SEEDS 200
#define ROUNDS 400

void c_ref_array_shuffle(void *array, u32 count, u32 element_size);
int c_ref_array_bsearch(void *array, u32 count, u32 element_size, void *key,
                        int (*compare)(const void *, const void *));
const char *c_ref_error_code_to_string(ErrorCode code);

static uint64_t g_rng;
static unsigned long g_checks, g_mismatches;
static int g_seed;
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
    fprintf(stderr, "MISMATCH seed %d op %s: %s: C %lld, Rust %lld\n", g_seed,
            g_op, what, c, r);
}

static void same_i(long long c, long long r, const char *what) {
  g_checks++;
  if (c != r)
    mismatch(what, c, r);
}

/* Records of 4 bytes compare as u32; records of 12 bytes compare on their
 * first u32 only, so equal keys with different payloads exist. */
static unsigned long g_calls;

static int cmp_u32(const void *a, const void *b) {
  uint32_t x, y;
  g_calls++;
  memcpy(&x, a, 4);
  memcpy(&y, b, 4);
  return x < y ? -1 : (x > y ? 1 : 0);
}

static int cmp_u32_sorting(const void *a, const void *b) {
  uint32_t x, y;
  memcpy(&x, a, 4);
  memcpy(&y, b, 4);
  return x < y ? -1 : (x > y ? 1 : 0);
}

static void check_shuffle(void) {
  static const u32 sizes[] = {1, 2, 3, 4, 7, 8, 12, 16, 24};
  u32 size = sizes[below(sizeof(sizes) / sizeof(sizes[0]))];
  u32 count = below(5) == 0 ? below(4) : 1 + below(300);
  size_t bytes = (size_t)count * size;
  unsigned char *src = malloc(bytes + 1), *a = malloc(bytes + 1),
                *b = malloc(bytes + 1);
  size_t k;
  unsigned seed = next_u32();
  int c_next, r_next;
  int null_array = below(20) == 0;

  for (k = 0; k < bytes; k++)
    src[k] = (unsigned char)next_u32();
  memcpy(a, src, bytes);
  memcpy(b, src, bytes);

  g_op = "shuffle";
  srand(seed);
  c_ref_array_shuffle(null_array ? NULL : a, count, size);
  c_next = rand();
  srand(seed);
  array_shuffle(null_array ? NULL : b, count, size);
  r_next = rand();
  same_i(c_next, r_next, "rand() after shuffle");
  g_checks++;
  if (bytes && memcmp(a, b, bytes) != 0)
    mismatch("shuffled bytes", 0, 1);
  free(src);
  free(a);
  free(b);
}

static void check_shuffle_null(void) {
  unsigned seed = next_u32();
  unsigned char buf[8] = {1, 2, 3, 4, 5, 6, 7, 8};
  int c_next, r_next;
  g_op = "shuffle_null";
  srand(seed);
  c_ref_array_shuffle(NULL, 8, 1);
  c_ref_array_shuffle(buf, 0, 1);
  c_next = rand();
  srand(seed);
  array_shuffle(NULL, 8, 1);
  array_shuffle(buf, 0, 1);
  r_next = rand();
  same_i(c_next, r_next, "rand() after null shuffle");
}

static void check_bsearch(void) {
  u32 size = below(2) ? 4 : 12;
  u32 count = below(6) == 0 ? below(3) : 1 + below(400);
  u32 spread = 1 + below(4) * 1000;
  unsigned char *arr = malloc((size_t)count * size + 1);
  u32 i;
  int round;

  for (i = 0; i < count; i++) {
    uint32_t v = below(spread);
    memcpy(arr + (size_t)i * size, &v, 4);
    if (size > 4) {
      uint64_t payload = ((uint64_t)next_u32() << 32) | next_u32();
      memcpy(arr + (size_t)i * size + 4, &payload, 8);
    }
  }
  if (count > 1)
    qsort(arr, count, size, cmp_u32_sorting);

  g_op = "bsearch";
  for (round = 0; round < 16; round++) {
    uint32_t key[3] = {0, 0, 0};
    void *keyp = key;
    void *arrp = arr;
    unsigned long c_calls, r_calls;
    int c_res, r_res;
    if (count && below(2))
      memcpy(key, arr + (size_t)below(count) * size, 4);
    else
      key[0] = below(spread + 2);
    if (below(30) == 0)
      keyp = NULL;
    if (below(30) == 0)
      arrp = NULL;

    g_calls = 0;
    c_res = c_ref_array_bsearch(arrp, count, size, keyp, cmp_u32);
    c_calls = g_calls;
    g_calls = 0;
    r_res = array_bsearch(arrp, count, size, keyp, cmp_u32);
    r_calls = g_calls;
    same_i(c_res, r_res, "bsearch index");
    same_i((long long)c_calls, (long long)r_calls, "bsearch compare calls");
  }
  free(arr);
}

static void check_error_strings(void) {
  int code;
  g_op = "error_code_to_string";
  for (code = -4; code <= 12; code++) {
    const char *c = c_ref_error_code_to_string((ErrorCode)code);
    const char *r = error_code_to_string((ErrorCode)code);
    g_checks++;
    if (!c || !r || strcmp(c, r) != 0)
      mismatch("error string", code, code);
  }
}

static void run_seed(int seed) {
  int round;
  g_seed = seed;
  g_rng = 0x9E3779B97F4A7C15ull ^ ((uint64_t)seed * 0x100000001B3ull);
  if (!g_rng)
    g_rng = 1;
  check_error_strings();
  check_shuffle_null();
  for (round = 0; round < ROUNDS; round++) {
    if (below(2))
      check_shuffle();
    else
      check_bsearch();
  }
}

int main(void) {
  int seed;
  for (seed = 0; seed < SEEDS; seed++)
    run_seed(seed);
  printf("utils parity: %lu checks, %lu mismatches (%d seeds x %d rounds)\n",
         g_checks, g_mismatches, SEEDS, ROUNDS);
  if (PARITY_REPORT_ONLY)
    return 0;
  return g_mismatches ? 1 : 0;
}
