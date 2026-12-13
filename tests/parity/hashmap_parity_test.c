/*
 * hashmap_parity_test.c
 *
 * Runs the original C hash map (src/engine/core/containers/hashmap.c, built
 * with its exported names renamed to c_ref_*) and the Rust port (libengine_rs,
 * rust/engine_core_hashmap) side by side. Per seed, both sides get an integer
 * map (identity, weak or constant hash, so probe runs and collisions are
 * common) and a string map (hash_string / equals_string, keys with high bytes,
 * an empty string and a NULL key), then the same random operations: insert
 * (new and overwrite), get, contains, remove, size, clear and explicit rehash
 * to larger and smaller capacities.
 *
 * After every op the driver compares the return values and the whole table:
 * capacity, count, and for every slot its used flag and, when used, its key
 * and value bytes. hash_string is also compared directly on random strings.
 *
 * Not compared: hashmap_destroy (the Rust port frees stored keys and values,
 * the C version leaked them) and capacity 0 (division by zero in C).
 */

#include "include/core/containers/hashmap.h"

#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifndef PARITY_REPORT_ONLY
#define PARITY_REPORT_ONLY 0
#endif

HashMap *c_ref_hashmap_create(u32, u32, u32, u32 (*)(const void *),
                              bool (*)(const void *, const void *));
void c_ref_hashmap_insert(HashMap *, const void *, const void *);
void *c_ref_hashmap_get(HashMap *, const void *);
void c_ref_hashmap_remove(HashMap *, const void *);
bool c_ref_hashmap_contains(HashMap *, const void *);
void c_ref_hashmap_clear(HashMap *);
u32 c_ref_hashmap_size(HashMap *);
void c_ref_hashmap_rehash(HashMap *, u32);
u32 c_ref_hash_string(const void *);
bool c_ref_equals_string(const void *, const void *);
void c_ref_hashmap_insert_string(HashMap *, const char *, const void *);
void *c_ref_hashmap_get_string(HashMap *, const char *);

#define SEEDS 60
#define OPS 2000
#define VALUE_SIZE 12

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

static void mismatch(const char *what, unsigned long long c,
                     unsigned long long r) {
  g_mismatches++;
  if (g_mismatches <= 40)
    printf("MISMATCH seed %d step %d (%s) %s: C %llu, Rust %llu\n", g_seed,
           g_step, g_op, what, c, r);
}

static void same_u64(unsigned long long c, unsigned long long r,
                     const char *what) {
  g_checks++;
  if (c != r)
    mismatch(what, c, r);
}

static void same_bytes(const void *c, const void *r, size_t n,
                       const char *what) {
  g_checks++;
  if (memcmp(c, r, n) != 0)
    mismatch(what, 0, 1);
}

/* Integer keys. */
static u32 hash_identity(const void *k) { return *(const u32 *)k; }
static u32 hash_weak(const void *k) { return *(const u32 *)k & 7u; }
static u32 hash_const(const void *k) {
  (void)k;
  return 3;
}
static bool eq_u32(const void *a, const void *b) {
  return *(const u32 *)a == *(const u32 *)b;
}

/* String keys: shared pointers, so stored key bytes compare equal. */
static const char *const POOL[] = {
    "alpha", "beta", "gamma", "delta", "epsilon", "zeta", "eta", "theta",
    "iota", "kappa", "lambda", "mu", "", "a", "aa", "aaa", "\xe9t\xe9",
    "\xff\xfe\x80", "na\xefve", "same", "Same", "SAME", "x\x7f", NULL};
#define POOL_N (sizeof(POOL) / sizeof(POOL[0]))

static void compare_tables(const HashMap *c, const HashMap *r,
                           const char *which) {
  u32 i;
  (void)which;
  same_u64(c->capacity, r->capacity, "capacity");
  same_u64(c->count, r->count, "count");
  if (c->capacity != r->capacity)
    return;
  for (i = 0; i < c->capacity; i++) {
    const HashEntry *ec = &c->entries[i], *er = &r->entries[i];
    same_u64(ec->used, er->used, "slot used");
    if (ec->used && er->used) {
      same_bytes(ec->key, er->key, c->key_size, "slot key");
      same_bytes(ec->value, er->value, c->value_size, "slot value");
    }
  }
}

static void compare_value(const void *c, const void *r, size_t n) {
  same_u64(c != NULL, r != NULL, "found");
  if (c && r)
    same_bytes(c, r, n, "value");
}

static void fill_value(unsigned char *v) {
  int i;
  for (i = 0; i < VALUE_SIZE; i++)
    v[i] = (unsigned char)next_u32();
}

static u32 pick_capacity(void) {
  static const u32 caps[] = {1, 2, 3, 4, 5, 8, 16, 33};
  return caps[below(sizeof(caps) / sizeof(caps[0]))];
}

static void run_seed(int seed) {
  u32 (*hashes[])(const void *) = {hash_identity, hash_weak, hash_const};
  u32 (*h)(const void *) = hashes[seed % 3];
  HashMap *ic, *ir, *sc, *sr;
  u32 key_space;

  g_seed = seed;
  g_rng = 0x9E3779B97F4A7C15ull ^ (uint64_t)(seed + 1) * 0xD1B54A32D192ED03ull;
  key_space = 4 + below(60);

  ic = c_ref_hashmap_create(pick_capacity(), sizeof(u32), VALUE_SIZE, h, eq_u32);
  ir = hashmap_create(ic->capacity, sizeof(u32), VALUE_SIZE, h, eq_u32);
  sc = c_ref_hashmap_create(pick_capacity(), sizeof(char *), VALUE_SIZE,
                            c_ref_hash_string, c_ref_equals_string);
  sr = hashmap_create(sc->capacity, sizeof(char *), VALUE_SIZE, hash_string,
                      equals_string);
  if (!ic || !ir || !sc || !sr) {
    printf("FAIL: create\n");
    exit(1);
  }

  for (g_step = 0; g_step < OPS; g_step++) {
    unsigned char v[VALUE_SIZE];
    u32 k = below(key_space);
    const char *s = POOL[below((u32)POOL_N)];
    switch (below(10)) {
    case 0:
    case 1:
    case 2:
      g_op = "insert";
      fill_value(v);
      c_ref_hashmap_insert(ic, &k, v);
      hashmap_insert(ir, &k, v);
      break;
    case 3:
      g_op = "insert_string";
      fill_value(v);
      c_ref_hashmap_insert_string(sc, s, v);
      hashmap_insert_string(sr, s, v);
      break;
    case 4:
      g_op = "get";
      compare_value(c_ref_hashmap_get(ic, &k), hashmap_get(ir, &k), VALUE_SIZE);
      g_op = "get_string";
      compare_value(c_ref_hashmap_get_string(sc, s), hashmap_get_string(sr, s),
                    VALUE_SIZE);
      break;
    case 5:
      g_op = "contains";
      same_u64(c_ref_hashmap_contains(ic, &k), hashmap_contains(ir, &k),
               "contains");
      same_u64(c_ref_hashmap_size(sc), hashmap_size(sr), "size");
      break;
    case 6:
    case 7:
      g_op = "remove";
      c_ref_hashmap_remove(ic, &k);
      hashmap_remove(ir, &k);
      if (below(2)) {
        c_ref_hashmap_remove(sc, &s);
        hashmap_remove(sr, &s);
      }
      break;
    case 8:
      if (below(8) == 0) {
        g_op = "clear";
        c_ref_hashmap_clear(ic);
        hashmap_clear(ir);
      } else {
        g_op = "hash_string";
        same_u64(c_ref_hash_string(&s), hash_string(&s), "hash_string");
        {
          char buf[8];
          const char *p = buf;
          int i, n = (int)below(7);
          for (i = 0; i < n; i++)
            buf[i] = (char)(1 + below(255));
          buf[n] = '\0';
          same_u64(c_ref_hash_string(&p), hash_string(&p), "hash_string bytes");
        }
      }
      break;
    default: {
      /* Never below the live count, which would lose entries in both. */
      u32 nc = ic->count + 1 + below(40);
      g_op = "rehash";
      c_ref_hashmap_rehash(ic, nc);
      hashmap_rehash(ir, nc);
      if (below(4) == 0) {
        nc = sc->count + 1 + below(20);
        c_ref_hashmap_rehash(sc, nc);
        hashmap_rehash(sr, nc);
      }
      break;
    }
    }
    compare_tables(ic, ir, "int");
    compare_tables(sc, sr, "string");
    same_u64(c_ref_hashmap_size(ic), hashmap_size(ir), "size");
  }
  /* Not compared: destroy (see the header). Only the Rust maps are freed. */
  hashmap_destroy(ir);
  hashmap_destroy(sr);
}

int main(void) {
  int seed;
  for (seed = 0; seed < SEEDS; seed++)
    run_seed(seed);
  printf("hashmap parity: %lu checks, %lu mismatches (%d seeds x %d ops)\n",
         g_checks, g_mismatches, SEEDS, OPS);
  if (PARITY_REPORT_ONLY)
    return 0;
  return g_mismatches ? 1 : 0;
}
