/* Allocation-failure tests for src/engine/materials/shader_permutations.c.
 *
 * Compiled directly with the unit under test (tests/registry/
 * test_shader_permutations_alloc.cmake); the file is not part of Engine.
 * MALLOC/REALLOC/FREE expand to unified_memory_alloc/realloc/free, so this
 * test provides those functions with a switch that makes the Nth allocation
 * fail. The logger entry point LOG_* expands to is stubbed as well.
 *
 * Before the fix every case below dereferenced a NULL allocation and crashed.
 */

#include "core/logging/unified_logger.h"
#include "core/memory/unified_memory_allocator.h"
#include "materials/shader_permutations.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

void unified_logger_log(LogLevel level, LogCategory category, const char *file,
                        int line, const char *function, const char *format, ...) {
  (void)level;
  (void)category;
  (void)file;
  (void)line;
  (void)function;
  (void)format;
}

/* 0 = never fail; N = the Nth allocation or reallocation from now fails. */
static int g_fail_at = 0;
static int g_alloc_calls = 0;
static int g_live = 0;

static int should_fail(void) {
  g_alloc_calls++;
  return g_fail_at != 0 && g_alloc_calls == g_fail_at;
}

static void arm_failure(int nth) {
  g_fail_at = nth;
  g_alloc_calls = 0;
}

void *unified_memory_alloc(size_t size, MemoryStrategy strategy, MemoryFlags flags,
                           const char *file, int line, const char *function) {
  (void)strategy;
  (void)flags;
  (void)file;
  (void)line;
  (void)function;
  if (should_fail()) return NULL;
  void *p = malloc(size);
  if (p) g_live++;
  return p;
}

void *unified_memory_realloc(void *ptr, size_t new_size, MemoryFlags flags,
                             const char *file, int line, const char *function) {
  (void)flags;
  (void)file;
  (void)line;
  (void)function;
  if (should_fail()) return NULL;
  void *p = realloc(ptr, new_size);
  if (p && !ptr) g_live++;
  return p;
}

void unified_memory_free(void *ptr, const char *file, int line, const char *function) {
  (void)file;
  (void)line;
  (void)function;
  if (ptr) g_live--;
  free(ptr);
}

static int g_failed = 0;

#define EXPECT(cond)                                                           \
  do {                                                                         \
    if (!(cond)) {                                                             \
      fprintf(stderr, "FAIL %s:%d: %s\n", __FILE__, __LINE__, #cond);          \
      g_failed++;                                                              \
      return;                                                                  \
    }                                                                          \
  } while (0)

static const ShaderFeatureFlags kFeatures =
    SHADER_FEATURE_NORMAL_MAP | SHADER_FEATURE_EMISSIVE;

static void test_defines_alloc_failure(void) {
  ShaderPermutation perm = shader_permutation_create(kFeatures, SHADER_QUALITY_HIGH);
  char *defines = (char *)"sentinel";
  u32 count = 77;
  int live_before = g_live;
  arm_failure(1);
  shader_permutation_to_defines(perm, &defines, &count);
  arm_failure(0);
  EXPECT(defines == NULL);
  EXPECT(count == 0);
  EXPECT(g_live == live_before);
}

static void test_generate_source_defines_failure(void) {
  ShaderPermutation perm = shader_permutation_create(kFeatures, SHADER_QUALITY_LOW);
  int live_before = g_live;
  arm_failure(1); /* the defines buffer */
  char *src = shader_generate_source("void main() {}\n", perm, true);
  arm_failure(0);
  EXPECT(src == NULL);
  EXPECT(g_live == live_before);
}

static void test_generate_source_output_failure(void) {
  ShaderPermutation perm = shader_permutation_create(kFeatures, SHADER_QUALITY_LOW);
  int live_before = g_live;
  arm_failure(2); /* the output buffer; the defines buffer must be freed */
  char *src = shader_generate_source("void main() {}\n", perm, true);
  arm_failure(0);
  EXPECT(src == NULL);
  EXPECT(g_live == live_before);
}

static void test_generate_source_success(void) {
  ShaderPermutation perm = shader_permutation_create(kFeatures, SHADER_QUALITY_LOW);
  int live_before = g_live;
  char *src = shader_generate_source("void main() {}\n", perm, true);
  EXPECT(src != NULL);
  EXPECT(strstr(src, "#define USE_NORMAL_MAP 1\n") != NULL);
  EXPECT(strstr(src, "#define QUALITY_LOW 1\n") != NULL);
  EXPECT(strstr(src, "void main() {}\n") != NULL);
  FREE(src);
  EXPECT(g_live == live_before);
}

static void test_variant_realloc_failure(void) {
  ShaderVariantCache *cache = shader_variant_cache_create("shaders/pbr");
  EXPECT(cache != NULL);
  ShaderPermutation perm = shader_permutation_create(kFeatures, SHADER_QUALITY_HIGH);

  arm_failure(1); /* growing the variant array */
  ShaderVariant *v = shader_variant_get_or_compile(cache, perm);
  arm_failure(0);
  EXPECT(v == NULL);
  EXPECT(cache->variants == NULL);
  EXPECT(cache->variant_count == 0);
  EXPECT(cache->variant_capacity == 0);

  /* The cache is still usable once memory is available again. */
  v = shader_variant_get_or_compile(cache, perm);
  EXPECT(v != NULL);
  EXPECT(v->is_compiled);
  EXPECT(cache->variant_count == 1);
  EXPECT(shader_variant_get_or_compile(cache, perm) == v);

  shader_variant_cache_destroy(cache);
}

static void test_variant_realloc_failure_keeps_existing(void) {
  ShaderVariantCache *cache = shader_variant_cache_create("shaders/pbr");
  EXPECT(cache != NULL);
  for (u32 i = 0; i < 4; ++i) {
    EXPECT(shader_variant_get_or_compile(
               cache, shader_permutation_create(BIT(i), SHADER_QUALITY_LOW)) != NULL);
  }
  EXPECT(cache->variant_capacity == 4);
  ShaderVariant *old = cache->variants;

  arm_failure(1); /* growing from 4 to 8 */
  ShaderVariant *v = shader_variant_get_or_compile(
      cache, shader_permutation_create(BIT(5), SHADER_QUALITY_LOW));
  arm_failure(0);
  EXPECT(v == NULL);
  EXPECT(cache->variants == old);
  EXPECT(cache->variant_count == 4);
  EXPECT(cache->variant_capacity == 4);
  EXPECT(cache->variants[3].permutation.features == BIT(3));

  shader_variant_cache_destroy(cache);
}

int main(void) {
  test_defines_alloc_failure();
  test_generate_source_defines_failure();
  test_generate_source_output_failure();
  test_generate_source_success();
  test_variant_realloc_failure();
  test_variant_realloc_failure_keeps_existing();
  if (g_failed) {
    fprintf(stderr, "%d test(s) failed\n", g_failed);
    return 1;
  }
  printf("shader_permutations alloc tests passed\n");
  return 0;
}
