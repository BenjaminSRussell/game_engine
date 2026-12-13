/* C golden driver for engine_gameplay_status.
 *
 * Includes the C source directly, stubs the logger and the damage queue, replays
 * one scenario and prints every observation. The Rust golden test replays the
 * same calls and must print the same bytes.
 *
 * Output format: one `key value` line per observation; floats as %08x bit
 * patterns; `end 0` last.
 */
#include <stdio.h>
#include <string.h>
#include <stdint.h>
#include <stdbool.h>
#include <stdlib.h>

#include "../../src/engine/gameplay/combat/status_effects.c"

#if defined(_WIN32)
#include <fcntl.h>
#include <io.h>
#endif

/* Logger stub. */
void unified_logger_log(LogLevel level, LogCategory category, const char* file,
                        int line, const char* function, const char* format, ...) {
    (void)level; (void)category; (void)file; (void)line; (void)function; (void)format;
}

/* Damage queue stub: records each call and returns a writable event. */
#define MAX_DAMAGE_RECORDS 256
typedef struct {
    uint64_t source;
    uint64_t target;
    float amount;
    uint32_t type;
    DamageEvent event;
} DamageRecord;
static DamageRecord g_damage[MAX_DAMAGE_RECORDS];
static uint32_t g_damage_count = 0;

DamageEvent* damage_event_create(Entity source, Entity target, f32 amount, DamageType type) {
    if (g_damage_count >= MAX_DAMAGE_RECORDS) return NULL;
    DamageRecord* r = &g_damage[g_damage_count++];
    memset(r, 0, sizeof *r);
    r->source = source.id;
    r->target = target.id;
    r->amount = amount;
    r->type = (uint32_t)type;
    return &r->event;
}

static void kv_u(const char* key, unsigned long long v) { printf("%s %llu\n", key, v); }
static void kv_b(const char* key, int v) { printf("%s %d\n", key, v ? 1 : 0); }
static void kv_f(const char* key, float f) {
    uint32_t bits;
    memcpy(&bits, &f, sizeof bits);
    printf("%s %08x\n", key, (unsigned)bits);
}

static void print_effect(const char* tag, uint64_t entity, StatusEffectType type) {
    char key[64];
    snprintf(key, sizeof key, "%s_has", tag);
    kv_b(key, status_sys_has_effect(entity, type));
    snprintf(key, sizeof key, "%s_magnitude", tag);
    kv_f(key, status_sys_get_effect_magnitude(entity, type));
    snprintf(key, sizeof key, "%s_remaining", tag);
    kv_f(key, status_sys_get_effect_remaining_time(entity, type));
    snprintf(key, sizeof key, "%s_stacks", tag);
    kv_u(key, status_sys_get_effect_stack_count(entity, type));
}

static void print_active(const char* tag, uint64_t entity) {
    ActiveEffectInfo infos[16];
    memset(infos, 0, sizeof infos);
    uint32_t n = status_sys_get_active_effects(entity, infos, 16);
    char key[64];
    snprintf(key, sizeof key, "%s_active_count", tag);
    kv_u(key, n);
    for (uint32_t i = 0; i < n; i++) {
        snprintf(key, sizeof key, "%s_active_%u_type", tag, (unsigned)i);
        kv_u(key, (unsigned long long)infos[i].type);
        snprintf(key, sizeof key, "%s_active_%u_remaining", tag, (unsigned)i);
        kv_f(key, infos[i].duration_remaining);
        snprintf(key, sizeof key, "%s_active_%u_magnitude", tag, (unsigned)i);
        kv_f(key, infos[i].magnitude);
    }
}

static void print_stats(const char* tag) {
    uint32_t entities = 0, effects = 0, active = 0;
    status_sys_get_statistics(&entities, &effects, &active);
    char key[64];
    snprintf(key, sizeof key, "%s_entities", tag);
    kv_u(key, entities);
    snprintf(key, sizeof key, "%s_effects", tag);
    kv_u(key, effects);
    snprintf(key, sizeof key, "%s_active", tag);
    kv_u(key, active);
}

int main(void) {
    setvbuf(stdout, NULL, _IONBF, 0);
#if defined(_WIN32)
    _setmode(_fileno(stdout), _O_BINARY);
#endif

    status_sys_init();
    kv_b("init", status_sys_is_initialized());

    status_sys_apply_effect(1, EFFECT_BURNING, 1.0f, 2.0f);
    status_sys_apply_effect_with_source(1, EFFECT_POISON, 3.0f, 1.5f, 9);
    status_sys_apply_effect(2, EFFECT_HEALING, 0.5f, 4.0f);
    print_effect("burn1", 1, EFFECT_BURNING);
    print_effect("poison1", 1, EFFECT_POISON);
    print_effect("heal2", 2, EFFECT_HEALING);
    print_stats("stats_a");

    status_sys_update(0.25f);
    kv_u("damage_after_tick", g_damage_count);
    print_effect("burn1_tick", 1, EFFECT_BURNING);
    print_effect("poison1_tick", 1, EFFECT_POISON);

    /* Stack the burn: same type on the same entity. */
    status_sys_apply_effect(1, EFFECT_BURNING, 1.0f, 2.0f);
    print_effect("burn1_stacked", 1, EFFECT_BURNING);
    print_active("entity1", 1);

    status_sys_update(0.5f);
    kv_u("damage_after_update", g_damage_count);
    print_effect("burn1_late", 1, EFFECT_BURNING);
    print_effect("heal2_late", 2, EFFECT_HEALING);

    status_sys_remove_effect(1, EFFECT_POISON);
    print_effect("poison1_removed", 1, EFFECT_POISON);
    status_sys_clear_all_effects(1);
    print_active("entity1_cleared", 1);

    status_sys_update(2.0f);
    print_active("entity2_expired", 2);
    print_stats("stats_b");

    for (uint32_t i = 0; i < g_damage_count; i++) {
        printf("damage %u source %llu target %llu amount ", (unsigned)i,
               (unsigned long long)g_damage[i].source, (unsigned long long)g_damage[i].target);
        uint32_t bits;
        memcpy(&bits, &g_damage[i].amount, sizeof bits);
        printf("%08x type %u flags %u\n", (unsigned)bits, (unsigned)g_damage[i].type,
               (unsigned)g_damage[i].event.flags);
    }

    status_sys_shutdown();
    kv_b("after_shutdown", status_sys_is_initialized());
    printf("end 0\n");
    return 0;
}
