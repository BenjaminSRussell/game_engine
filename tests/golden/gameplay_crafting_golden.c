/* C golden driver for engine_gameplay_crafting.
 *
 * Includes the C source directly, stubs the logger and clock, replays one
 * fixed scenario and prints every observation. The Rust golden test replays
 * the same calls and must print the same bytes.
 *
 * Output format: one `key value` line per observation; floats as %08x bit
 * patterns; `end 0` last.
 */
#include <stdio.h>
#include <string.h>
#include <stdint.h>
#include <stdbool.h>
#include <stdlib.h>
#include <string.h>

#include "../../src/engine/gameplay/crafting_system.c"

#if defined(_WIN32)
#include <fcntl.h>
#include <io.h>
#endif

/* Stubs for the logger and the engine clock. */
void unified_logger_log(LogLevel level, LogCategory category, const char* file,
                        int line, const char* function, const char* format, ...) {
    (void)level; (void)category; (void)file; (void)line; (void)function; (void)format;
}

/* Allocator stubs: plain malloc/free behind the engine's allocator names. */
void* unified_memory_alloc(size_t size, MemoryStrategy strategy, MemoryFlags flags,
                           const char* file, int line, const char* function) {
    (void)strategy; (void)flags; (void)file; (void)line; (void)function;
    return malloc(size);
}
void unified_memory_free(void* ptr, const char* file, int line, const char* function) {
    (void)file; (void)line; (void)function;
    free(ptr);
}

static uint64_t g_now_ms = 0;
uint64_t get_current_time_ms(void) { return g_now_ms; }

static void kv_u(const char* key, unsigned long long v) { printf("%s %llu\n", key, v); }
static void kv_b(const char* key, int v) { printf("%s %d\n", key, v ? 1 : 0); }
static void kv_f(const char* key, float f) {
    uint32_t bits;
    memcpy(&bits, &f, sizeof bits);
    printf("%s %08x\n", key, (unsigned)bits);
}

int main(void) {
    setvbuf(stdout, NULL, _IONBF, 0);
#if defined(_WIN32)
    _setmode(_fileno(stdout), _O_BINARY);
#endif
    srand(1);

    kv_b("init", crafting_init());

    uint32_t r1 = crafting_add_recipe("plank", 100, STATION_TYPE_WORKBENCH, 0, 1.0f);
    kv_u("recipe_add", r1);
    kv_b("ingredient_add", crafting_add_recipe_ingredient(r1, 10, 2, true));
    kv_b("ingredient_optional_add", crafting_add_recipe_ingredient(r1, 11, 1, false));
    kv_b("result_add", crafting_add_recipe_result(r1, 20, 1, 1.0f));

    uint32_t s1 = crafting_add_station(STATION_TYPE_WORKBENCH, 7, 3, 3);
    kv_u("station_add", s1);
    kv_b("set_item", crafting_set_station_item(s1, 0, 0, 10, 2));
    kv_u("match_before_optional", crafting_find_matching_recipe(s1));
    kv_b("set_optional", crafting_set_station_item(s1, 1, 0, 11, 1));
    kv_u("match_full", crafting_find_matching_recipe(s1));

    g_now_ms = 0;
    kv_b("start", crafting_start_crafting(s1, r1, 5));
    kv_b("active_after_start", crafting_station_is_active(s1));
    g_now_ms = 50;
    kv_b("update_mid", crafting_update(50));
    kv_b("active_mid", crafting_station_is_active(s1));
    g_now_ms = 200;
    kv_b("update_done", crafting_update(200));
    kv_b("active_done", crafting_station_is_active(s1));

    kv_b("cancel_idle", crafting_cancel_crafting(s1));

    uint32_t ing_id = 0, ing_q = 0, res_id = 0, res_q = 0, st = 0, t = 0;
    bool disc = false;
    bool ok = crafting_recipe_get_primary(r1, &ing_id, &ing_q, &res_id, &res_q, &st, &t, &disc);
    kv_b("primary_ok", ok);
    kv_u("primary_ingredient", ing_id);
    kv_u("primary_ingredient_qty", ing_q);
    kv_u("primary_result", res_id);
    kv_u("primary_result_qty", res_q);
    kv_u("primary_station", st);
    kv_u("primary_time_ms", t);
    kv_b("primary_discovered", disc);

    char name[64];
    memset(name, 0, sizeof name);
    kv_b("name_ok", crafting_recipe_get_name(r1, name, sizeof name));
    printf("name %s\n", name);

    kv_b("discover", crafting_discover_recipe(r1));
    kv_b("discovered_after", crafting_recipe_get_primary(r1, NULL, NULL, NULL, NULL, NULL, NULL, &disc) && disc);

    kv_b("missing_recipe_primary", crafting_recipe_get_primary(9999, NULL, NULL, NULL, NULL, NULL, NULL, NULL));
    kv_u("missing_match", crafting_find_matching_recipe(9999));

    crafting_shutdown();
    printf("end 0\n");
    return 0;
}
