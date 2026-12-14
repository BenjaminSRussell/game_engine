/*
 * weather_system_parity_test.c
 *
 * Runs the original weather system
 * (src/engine/scene/world_building/weather/weather_system.c, built with its
 * 24 exports renamed to c_ref_*) and the Rust port
 * (rust/engine_world_weather_system) side by side.
 *
 * Both sides keep their own copy of the file's private LCG state
 * (weather_rng_state, seeded 0x6a09e667), and every operation runs on both
 * sides, so the two states advance in lockstep. The driver itself only uses
 * its own splitmix64.
 *
 * Per seed, one WeatherManager per side (each initialised by its own side)
 * goes through random operations: update (dt from tiny to huge, negative,
 * NaN), set_weather, transition_to (zero and negative durations),
 * random_weather (weights with negatives, zeros, all zero), direct field
 * changes (presets, probabilities, auto weather, lightning intervals and
 * timers, precipitation capacity, clouds) and get_at_position against random
 * zones (override, zero/negative/NaN blend distances, NaN positions), plus
 * shutdown / re-init. Thunderstorms force lightning strikes, bolt ageing and
 * swap-removal. After every operation every field of both managers is
 * compared (floats by bits, any NaN matches any NaN; pointers by NULL-ness),
 * including all max_bolts bolts.
 *
 * Standalone calls cover cloud_weather_map (negative wind and time, NaN,
 * odd sizes), cloud_temporal_reprojection, cloud_render (with and without a
 * map), every precipitation_* function (out-of-range types, NaN intensity,
 * full capacity), lightning_generate_bolt (NULL bolts, full array),
 * lightning_subdivide (segment counts 0..32), lightning_flash, and the two
 * scalar helpers.
 *
 * unified_memory_free is defined here (UNIFIED_FREE in shutdown expands to
 * it): it records the side, which array was freed (bolts, zones, NULL) and the
 * function name, then frees. Both sides' records are compared.
 */

#include "scene/world_building/weather/weather_system.h"

#include <math.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifndef PARITY_REPORT_ONLY
#define PARITY_REPORT_ONLY 0
#endif

#define SEEDS 2000
#define OPS 60

_Static_assert(sizeof(WeatherParameters) == 304, "WeatherParameters layout");
_Static_assert(sizeof(WeatherZone) == 132, "WeatherZone layout");
_Static_assert(sizeof(LightningBolt) == 432, "LightningBolt layout");
_Static_assert(sizeof(PrecipitationSystem) == 76, "PrecipitationSystem layout");
_Static_assert(sizeof(VolumetricCloudSettings) == 76, "VolumetricCloudSettings layout");
_Static_assert(offsetof(WeatherManager, lightning) == 5256, "WeatherManager layout");
_Static_assert(sizeof(WeatherManager) == 5400, "WeatherManager layout");

#define DECL(ret, name, args) ret c_ref_##name args;
DECL(void, cloud_weather_map, (const VolumetricCloudSettings *, float, float *, uint32_t, uint32_t))
DECL(void, cloud_temporal_reprojection, (const float *, float *, uint32_t, uint32_t, float))
DECL(void, cloud_render, (const VolumetricCloudSettings *, const float *, uint32_t, uint32_t, float *))
DECL(void, precipitation_init, (PrecipitationSystem *, WeatherType))
DECL(void, precipitation_update, (PrecipitationSystem *, float))
DECL(void, precipitation_emit, (PrecipitationSystem *, uint32_t))
DECL(void, precipitation_simulate, (PrecipitationSystem *, float))
DECL(void, precipitation_render, (PrecipitationSystem *))
DECL(void, precipitation_collision, (PrecipitationSystem *, float))
DECL(void, precipitation_splash, (PrecipitationSystem *, uint32_t))
DECL(float, precipitation_accumulation, (float, const PrecipitationSystem *, float))
DECL(bool, lightning_generate_bolt, (LightningSystem *, const float[3], const float[3]))
DECL(void, lightning_subdivide, (LightningBolt *, float))
DECL(void, lightning_render, (LightningSystem *))
DECL(void, lightning_flash, (LightningBolt *, float, float))
DECL(float, lightning_thunder_delay, (float))
DECL(float, lightning_damage, (float, float))
DECL(void, weather_manager_init, (WeatherManager *))
DECL(void, weather_manager_shutdown, (WeatherManager *))
DECL(void, weather_manager_update, (WeatherManager *, float))
DECL(void, weather_manager_set_weather, (WeatherManager *, WeatherType))
DECL(void, weather_manager_transition_to, (WeatherManager *, WeatherType, float))
DECL(WeatherType, weather_manager_random_weather, (WeatherManager *))
DECL(bool, weather_manager_get_at_position, (const WeatherManager *, const float[3], WeatherParameters *))

/* Call the C reference (side 0) or the Rust port (side 1). */
#define CALL(side, name, ...) ((side) == 0 ? c_ref_##name(__VA_ARGS__) : name(__VA_ARGS__))

static unsigned long g_checks, g_mismatches, g_ops, g_updates, g_strikes, g_frees, g_zone_queries;
static int g_seed, g_step;
static const char *g_op = "";
static uint64_t g_rng;

static void mismatch(const char *what, double a, double b) {
    g_mismatches++;
    if (g_mismatches <= 40)
        fprintf(stderr, "MISMATCH seed %d step %d op %s: %s: C %.9g vs Rust %.9g\n", g_seed, g_step,
                g_op, what, a, b);
}

static int fsame(float a, float b) {
    uint32_t x, y;
    if (isnan(a) && isnan(b))
        return 1;
    memcpy(&x, &a, 4);
    memcpy(&y, &b, 4);
    return x == y;
}

#define CF(what, a, b)                     \
    do {                                   \
        g_checks++;                        \
        if (!fsame((a), (b)))              \
            mismatch((what), (a), (b));    \
    } while (0)
#define CU(what, a, b)                                      \
    do {                                                    \
        g_checks++;                                         \
        if ((int64_t)(a) != (int64_t)(b))                   \
            mismatch((what), (double)(a), (double)(b));     \
    } while (0)
#define CB(what, a, b, n)                         \
    do {                                          \
        g_checks++;                               \
        if (memcmp((a), (b), (n)) != 0)           \
            mismatch((what), 0, 1);               \
    } while (0)
#define CV(what, a, b, n)                         \
    do {                                          \
        for (int _i = 0; _i < (n); _i++)          \
            CF((what), (a)[_i], (b)[_i]);         \
    } while (0)

/* splitmix64 */
static uint64_t next64(void) {
    uint64_t z = (g_rng += 0x9E3779B97F4A7C15ull);
    z = (z ^ (z >> 30)) * 0xBF58476D1CE4E5B9ull;
    z = (z ^ (z >> 27)) * 0x94D049BB133111EBull;
    return z ^ (z >> 31);
}
static uint32_t rnd(uint32_t n) { return (uint32_t)(next64() % n); }
static float rndf(float lo, float hi) { return lo + (hi - lo) * (float)((next64() >> 40) / 16777216.0); }
/* Mostly ordinary values, sometimes edge values. */
static float wildf(float lo, float hi) {
    switch (rnd(24)) {
    case 0: return NAN;
    case 1: return 0.0f;
    case 2: return -0.0f;
    case 3: return 1.0f;
    case 4: return -1.0f;
    case 5: return 0.5f;
    case 6: return 1e30f;
    case 7: return -1e30f;
    case 8: return INFINITY;
    default: return rndf(lo, hi);
    }
}
static WeatherType rtype(void) { return (WeatherType)rnd(15); }

/* ---- unified_memory_free stub-and-record ---- */
#define MAX_FREES 8
typedef struct {
    int count;
    int what[MAX_FREES]; /* 0 NULL, 1 bolts, 2 zones, 3 other */
    int func_ok[MAX_FREES];
} FreeLog;
static FreeLog g_free[2];
static int g_side;
static void *g_bolts_ptr[2], *g_zones_ptr[2];

void unified_memory_free(void *ptr, const char *file, int line, const char *function) {
    (void)file;
    (void)line;
    FreeLog *l = &g_free[g_side];
    if (l->count < MAX_FREES) {
        int w = ptr == NULL ? 0 : ptr == g_bolts_ptr[g_side] ? 1 : ptr == g_zones_ptr[g_side] ? 2 : 3;
        l->what[l->count] = w;
        /* The C reference is built with -Dweather_manager_shutdown=c_ref_..., which
         * renames its __func__ too, so accept either spelling. */
        l->func_ok[l->count] = function && (strcmp(function, "weather_manager_shutdown") == 0 ||
                                            strcmp(function, "c_ref_weather_manager_shutdown") == 0);
    }
    l->count++;
    g_frees++;
    free(ptr);
}

static void compare_frees(void) {
    CU("free count", g_free[0].count, g_free[1].count);
    for (int i = 0; i < g_free[0].count && i < g_free[1].count && i < MAX_FREES; i++) {
        CU("free target", g_free[0].what[i], g_free[1].what[i]);
        CU("free function name C", g_free[0].func_ok[i], 1);
        CU("free function name Rust", g_free[1].func_ok[i], 1);
    }
    memset(g_free, 0, sizeof(g_free));
}

/* ---- field comparisons ---- */
static void cmp_params(const WeatherParameters *a, const WeatherParameters *b) {
    CU("params.type", a->type, b->type);
    CB("params.name", a->name, b->name, sizeof(a->name));
    CV("params.sky_color", a->sky_color, b->sky_color, 3);
    CV("params.horizon_color", a->horizon_color, b->horizon_color, 3);
    CF("params.cloud_coverage", a->cloud_coverage, b->cloud_coverage);
    CF("params.cloud_speed", a->cloud_speed, b->cloud_speed);
    CF("params.cloud_height", a->cloud_height, b->cloud_height);
    CU("params.cloud_texture", a->cloud_texture, b->cloud_texture);
    CU("params.has_precipitation", a->has_precipitation, b->has_precipitation);
    CF("params.precipitation_intensity", a->precipitation_intensity, b->precipitation_intensity);
    CU("params.precipitation_texture", a->precipitation_texture, b->precipitation_texture);
    CF("params.precipitation_size", a->precipitation_size, b->precipitation_size);
    CF("params.precipitation_speed", a->precipitation_speed, b->precipitation_speed);
    CU("params.precipitation_affects_water", a->precipitation_affects_water, b->precipitation_affects_water);
    CF("params.fog_density", a->fog_density, b->fog_density);
    CF("params.fog_height_falloff", a->fog_height_falloff, b->fog_height_falloff);
    CV("params.fog_color", a->fog_color, b->fog_color, 3);
    CF("params.fog_start_distance", a->fog_start_distance, b->fog_start_distance);
    CF("params.fog_end_distance", a->fog_end_distance, b->fog_end_distance);
    CF("params.sun_intensity_multiplier", a->sun_intensity_multiplier, b->sun_intensity_multiplier);
    CF("params.ambient_intensity_multiplier", a->ambient_intensity_multiplier, b->ambient_intensity_multiplier);
    CF("params.shadow_intensity_multiplier", a->shadow_intensity_multiplier, b->shadow_intensity_multiplier);
    CF("params.wind_speed", a->wind_speed, b->wind_speed);
    CV("params.wind_direction", a->wind_direction, b->wind_direction, 3);
    CF("params.wind_gustiness", a->wind_gustiness, b->wind_gustiness);
    CB("params.ambient_sound", a->ambient_sound, b->ambient_sound, sizeof(a->ambient_sound));
    CF("params.ambient_volume", a->ambient_volume, b->ambient_volume);
    CF("params.visibility_range", a->visibility_range, b->visibility_range);
    CF("params.movement_speed_modifier", a->movement_speed_modifier, b->movement_speed_modifier);
    CF("params.fire_extinguish_rate", a->fire_extinguish_rate, b->fire_extinguish_rate);
}

static void cmp_clouds(const VolumetricCloudSettings *a, const VolumetricCloudSettings *b) {
    CU("clouds.enabled", a->enabled, b->enabled);
    CF("clouds.coverage", a->coverage, b->coverage);
    CF("clouds.cloud_type", a->cloud_type, b->cloud_type);
    CF("clouds.density", a->density, b->density);
    CF("clouds.altitude_min", a->altitude_min, b->altitude_min);
    CF("clouds.altitude_max", a->altitude_max, b->altitude_max);
    CF("clouds.detail_scale", a->detail_scale, b->detail_scale);
    CF("clouds.weather_scale", a->weather_scale, b->weather_scale);
    CF("clouds.wind_speed", a->wind_speed, b->wind_speed);
    CV("clouds.wind_direction", a->wind_direction, b->wind_direction, 2);
    CF("clouds.light_absorption", a->light_absorption, b->light_absorption);
    CF("clouds.ambient_occlusion", a->ambient_occlusion, b->ambient_occlusion);
    CF("clouds.shadow_strength", a->shadow_strength, b->shadow_strength);
    CU("clouds.shape_noise", a->shape_noise, b->shape_noise);
    CU("clouds.detail_noise", a->detail_noise, b->detail_noise);
    CU("clouds.weather_map", a->weather_map, b->weather_map);
    CU("clouds.ray_march_steps", a->ray_march_steps, b->ray_march_steps);
    CU("clouds.light_march_steps", a->light_march_steps, b->light_march_steps);
}

static void cmp_precip(const PrecipitationSystem *a, const PrecipitationSystem *b) {
    CU("precip.active", a->active, b->active);
    CU("precip.type", a->type, b->type);
    CF("precip.intensity", a->intensity, b->intensity);
    CF("precip.precipitation_amount", a->precipitation_amount, b->precipitation_amount);
    CF("precip.precipitation_rate", a->precipitation_rate, b->precipitation_rate);
    CU("precip.particle_buffer", a->particle_buffer, b->particle_buffer);
    CU("precip.max_particles", a->max_particles, b->max_particles);
    CU("precip.active_particles", a->active_particles, b->active_particles);
    CU("precip.particle_texture", a->particle_texture, b->particle_texture);
    CF("precip.particle_size", a->particle_size, b->particle_size);
    CF("precip.streak_length", a->streak_length, b->streak_length);
    CF("precip.opacity", a->opacity, b->opacity);
    CF("precip.fall_speed", a->fall_speed, b->fall_speed);
    CF("precip.wind_influence", a->wind_influence, b->wind_influence);
    CF("precip.collision_offset", a->collision_offset, b->collision_offset);
    CU("precip.spawn_splashes", a->spawn_splashes, b->spawn_splashes);
    CU("precip.splash_texture", a->splash_texture, b->splash_texture);
    CF("precip.splash_rate", a->splash_rate, b->splash_rate);
    CF("precip.splash_size", a->splash_size, b->splash_size);
}

static void cmp_bolt(const LightningBolt *a, const LightningBolt *b) {
    CV("bolt.start", a->start, b->start, 3);
    CV("bolt.end", a->end, b->end, 3);
    for (int i = 0; i < 32; i++)
        CV("bolt.segments", a->segments[i], b->segments[i], 3);
    CU("bolt.segment_count", a->segment_count, b->segment_count);
    CF("bolt.intensity", a->intensity, b->intensity);
    CF("bolt.lifetime", a->lifetime, b->lifetime);
    CF("bolt.age", a->age, b->age);
    CU("bolt.has_flash", a->has_flash, b->has_flash);
    CF("bolt.flash_intensity", a->flash_intensity, b->flash_intensity);
}

static void cmp_lightning(const LightningSystem *a, const LightningSystem *b, uint32_t bolts_len) {
    CU("lightning.bolts NULL", a->bolts == NULL, b->bolts == NULL);
    CU("lightning.bolt_count", a->bolt_count, b->bolt_count);
    CU("lightning.max_bolts", a->max_bolts, b->max_bolts);
    CF("lightning.strike_frequency", a->strike_frequency, b->strike_frequency);
    CF("lightning.next_strike_time", a->next_strike_time, b->next_strike_time);
    CF("lightning.strike_interval_min", a->strike_interval_min, b->strike_interval_min);
    CF("lightning.strike_interval_max", a->strike_interval_max, b->strike_interval_max);
    CF("lightning.bolt_lifetime", a->bolt_lifetime, b->bolt_lifetime);
    CF("lightning.flash_duration", a->flash_duration, b->flash_duration);
    CU("lightning.trigger_thunder", a->trigger_thunder, b->trigger_thunder);
    if (a->bolts && b->bolts)
        for (uint32_t i = 0; i < bolts_len; i++)
            cmp_bolt(&a->bolts[i], &b->bolts[i]);
}

static WeatherManager *g_m[2];

static void cmp_managers(void) {
    const WeatherManager *a = g_m[0], *b = g_m[1];
    for (int i = 0; i < 15; i++)
        cmp_params(&a->weather_presets[i], &b->weather_presets[i]);
    CU("current_weather", a->current_weather, b->current_weather);
    CU("transition.from", a->transition.from_weather, b->transition.from_weather);
    CU("transition.to", a->transition.to_weather, b->transition.to_weather);
    CF("transition.duration", a->transition.duration, b->transition.duration);
    CF("transition.progress", a->transition.progress, b->transition.progress);
    CU("transition.is_active", a->transition.is_active, b->transition.is_active);
    cmp_params(&a->transition.current_params, &b->transition.current_params);
    CB("time_of_day", &a->time_of_day, &b->time_of_day, sizeof(a->time_of_day));
    cmp_clouds(&a->clouds, &b->clouds);
    cmp_precip(&a->precipitation, &b->precipitation);
    uint32_t len = a->lightning.max_bolts < b->lightning.max_bolts ? a->lightning.max_bolts : b->lightning.max_bolts;
    if (len > 8)
        len = 8;
    cmp_lightning(&a->lightning, &b->lightning, len);
    CU("zones NULL", a->zones == NULL, b->zones == NULL);
    CU("zone_count", a->zone_count, b->zone_count);
    CU("auto_weather_enabled", a->auto_weather_enabled, b->auto_weather_enabled);
    CF("weather_change_interval", a->weather_change_interval, b->weather_change_interval);
    CF("next_weather_change", a->next_weather_change, b->next_weather_change);
    CV("weather_probabilities", a->weather_probabilities, b->weather_probabilities, 15);
    CU("seasonal_weather", a->seasonal_weather, b->seasonal_weather);
    CU("current_season", a->current_season, b->current_season);
}

/* ---- manager operations ---- */
static void init_both(void) {
    for (int s = 0; s < 2; s++) {
        g_side = s;
        CALL(s, weather_manager_init, g_m[s]);
        g_bolts_ptr[s] = g_m[s]->lightning.bolts;
        g_zones_ptr[s] = NULL;
    }
}

static void shutdown_both(void) {
    for (int s = 0; s < 2; s++) {
        g_side = s;
        g_bolts_ptr[s] = g_m[s]->lightning.bolts;
        g_zones_ptr[s] = g_m[s]->zones;
        CALL(s, weather_manager_shutdown, g_m[s]);
    }
    compare_frees();
}

static void op_update(void) {
    float dt;
    switch (rnd(10)) {
    case 0: dt = wildf(-5.0f, 5.0f); break;
    case 1: dt = rndf(50.0f, 700.0f); break; /* auto weather change */
    case 2: dt = rndf(0.0f, 30.0f); break;
    default: dt = rndf(0.0f, 1.5f); break;
    }
    g_op = "update";
    g_updates++;
    uint32_t before = g_m[0]->lightning.bolt_count;
    for (int s = 0; s < 2; s++) {
        g_side = s;
        CALL(s, weather_manager_update, g_m[s], dt);
    }
    if (g_m[0]->lightning.bolt_count > before)
        g_strikes++;
}

static void op_set_weather(void) {
    WeatherType t = rnd(3) == 0 ? WEATHER_THUNDERSTORM : rtype();
    g_op = "set_weather";
    for (int s = 0; s < 2; s++)
        CALL(s, weather_manager_set_weather, g_m[s], t);
}

static void op_transition(void) {
    WeatherType t = rnd(3) == 0 ? WEATHER_THUNDERSTORM : rtype();
    float d = rnd(4) == 0 ? wildf(-3.0f, 3.0f) : rndf(0.0f, 40.0f);
    g_op = "transition_to";
    for (int s = 0; s < 2; s++)
        CALL(s, weather_manager_transition_to, g_m[s], t, d);
}

static void op_random(void) {
    g_op = "random_weather";
    WeatherType r[2];
    for (int s = 0; s < 2; s++)
        r[s] = CALL(s, weather_manager_random_weather, g_m[s]);
    CU("random_weather result", r[0], r[1]);
}

/* Apply the same random change to both managers. */
static void op_fields(void) {
    g_op = "fields";
    uint32_t what = rnd(9);
    uint64_t saved = g_rng;
    for (int s = 0; s < 2; s++) {
        g_rng = saved;
        WeatherManager *m = g_m[s];
        switch (what) {
        case 0: { /* weights */
            int mode = (int)rnd(4);
            for (int i = 0; i < 15; i++)
                m->weather_probabilities[i] = mode == 0   ? 0.0f
                                              : mode == 1 ? wildf(-2.0f, 3.0f)
                                                          : (rnd(3) == 0 ? 0.0f : rndf(-0.5f, 4.0f));
            break;
        }
        case 1:
            m->auto_weather_enabled = rnd(2);
            m->weather_change_interval = rndf(0.0f, 50.0f);
            m->next_weather_change = wildf(-1.0f, 20.0f);
            break;
        case 2:
            m->lightning.strike_interval_min = rndf(0.0f, 2.0f);
            m->lightning.strike_interval_max = rndf(-1.0f, 6.0f);
            m->lightning.next_strike_time = wildf(-1.0f, 2.0f);
            m->lightning.bolt_lifetime = wildf(-0.5f, 3.0f);
            break;
        case 3: { /* a preset */
            WeatherParameters *p = &m->weather_presets[rnd(15)];
            p->cloud_height = wildf(-500.0f, 3000.0f);
            p->wind_speed = wildf(-5.0f, 30.0f);
            for (int i = 0; i < 3; i++)
                p->wind_direction[i] = wildf(-1.0f, 1.0f);
            p->precipitation_intensity = wildf(-0.5f, 1.5f);
            p->has_precipitation = rnd(2);
            p->fog_density = wildf(0.0f, 0.3f);
            p->cloud_texture = (uint32_t)next64();
            p->precipitation_affects_water = rnd(2);
            p->type = rnd(5) == 0 ? (WeatherType)(int)(rnd(40) - 20) : rtype();
            break;
        }
        case 4: { /* preset strings: up to 31 chars, junk after the NUL */
            WeatherParameters *p = &m->weather_presets[rnd(15)];
            uint32_t n = rnd(32);
            for (uint32_t i = 0; i < 32; i++)
                p->name[i] = (char)('A' + rnd(26));
            p->name[n] = 0;
            p->name[31] = 0;
            uint32_t k = rnd(128);
            for (uint32_t i = 0; i < 128; i++)
                p->ambient_sound[i] = (char)('a' + rnd(26));
            p->ambient_sound[k] = 0;
            p->ambient_sound[127] = 0;
            break;
        }
        case 5:
            m->precipitation.max_particles = rnd(4) == 0 ? 0xFFFFFFFFu : rnd(50000);
            m->precipitation.active_particles = rnd(60000);
            m->precipitation.splash_rate = wildf(-1.0f, 1.0f);
            m->precipitation.spawn_splashes = rnd(2);
            m->precipitation.fall_speed = wildf(0.0f, 30.0f);
            break;
        case 6:
            m->clouds.coverage = wildf(-1.0f, 2.0f);
            m->clouds.wind_direction[0] = wildf(-1.0f, 1.0f);
            break;
        case 7: { /* lerp names on the current params as well */
            WeatherParameters *p = &m->transition.current_params;
            p->fog_density = wildf(0.0f, 1.0f);
            p->name[rnd(31)] = 'z';
            break;
        }
        default:
            m->transition.progress = wildf(-1.0f, 1.0f);
            m->transition.duration = wildf(-1.0f, 10.0f);
            break;
        }
    }
}

static WeatherZone g_zone_template[4];
static void op_zones(void) {
    g_op = "get_at_position";
    uint32_t n = rnd(5);
    for (uint32_t i = 0; i < n; i++) {
        WeatherZone *z = &g_zone_template[i];
        memset(z, 0, sizeof(*z));
        z->id = i;
        for (int k = 0; k < 3; k++) {
            float c = rndf(-50.0f, 50.0f);
            float h = rndf(0.0f, 40.0f);
            z->bounds_min[k] = c - h;
            z->bounds_max[k] = c + h;
        }
        if (rnd(8) == 0)
            z->bounds_min[rnd(3)] = NAN;
        z->blend_distance = rnd(4) == 0 ? wildf(-5.0f, 5.0f) : rndf(0.0f, 30.0f);
        z->forced_weather = rtype();
        z->override_global = rnd(4) == 0;
    }
    for (int s = 0; s < 2; s++) {
        WeatherManager *m = g_m[s];
        if (m->zones) {
            free(m->zones);
            m->zones = NULL;
        }
        if (n > 0) {
            m->zones = malloc(sizeof(WeatherZone) * n);
            memcpy(m->zones, g_zone_template, sizeof(WeatherZone) * n);
        }
        m->zone_count = n;
    }
    int queries = 1 + (int)rnd(6);
    for (int q = 0; q < queries; q++) {
        float pos[3];
        for (int k = 0; k < 3; k++)
            pos[k] = rnd(20) == 0 ? NAN : rndf(-90.0f, 90.0f);
        if (n > 0 && rnd(2)) { /* inside a zone, near its edge */
            const WeatherZone *z = &g_zone_template[rnd(n)];
            for (int k = 0; k < 3; k++)
                pos[k] = z->bounds_min[k] + (z->bounds_max[k] - z->bounds_min[k]) * rndf(0.0f, 1.0f);
        }
        WeatherParameters out[2];
        bool r[2];
        memset(out, 0x5A, sizeof(out));
        int null_arg = rnd(30) == 0;
        for (int s = 0; s < 2; s++)
            r[s] = CALL(s, weather_manager_get_at_position, g_m[s], null_arg ? NULL : pos, &out[s]);
        g_zone_queries++;
        CU("get_at_position result", r[0], r[1]);
        cmp_params(&out[0], &out[1]);
    }
}

/* ---- standalone functions ---- */
static void standalone(void) {
    g_op = "clouds";
    VolumetricCloudSettings cs;
    memset(&cs, 0, sizeof(cs));
    cs.coverage = wildf(-0.5f, 1.5f);
    cs.cloud_type = wildf(0.0f, 1.0f);
    cs.density = wildf(0.0f, 2.0f);
    cs.detail_scale = wildf(0.0f, 3.0f);
    cs.wind_speed = rnd(6) == 0 ? wildf(-100.0f, 100.0f) : rndf(0.0f, 20.0f);
    cs.wind_direction[0] = rndf(-1.0f, 1.0f);
    cs.wind_direction[1] = rndf(-1.0f, 1.0f);
    cs.ambient_occlusion = wildf(0.0f, 1.0f);
    float time = rnd(6) == 0 ? wildf(-1000.0f, 1000.0f) : rndf(-50.0f, 500.0f);
    uint32_t w = rnd(17), h = rnd(17);
    float map[2][16 * 16], rgba[2][16 * 16 * 4], prev[16 * 16];
    memset(map, 0, sizeof(map));
    memset(rgba, 0, sizeof(rgba));
    const VolumetricCloudSettings *csp = rnd(40) == 0 ? NULL : &cs;
    for (int s = 0; s < 2; s++)
        CALL(s, cloud_weather_map, csp, time, map[s], w, h);
    CV("cloud_weather_map", map[0], map[1], 256);
    for (int i = 0; i < 256; i++)
        prev[i] = wildf(0.0f, 1.0f);
    float blend = wildf(-0.5f, 1.5f);
    for (int s = 0; s < 2; s++)
        CALL(s, cloud_temporal_reprojection, prev, map[s], w, h, blend);
    CV("cloud_temporal_reprojection", map[0], map[1], 256);
    int no_map = rnd(3) == 0;
    for (int s = 0; s < 2; s++)
        CALL(s, cloud_render, &cs, no_map ? NULL : map[s], w, h, rgba[s]);
    CV("cloud_render", rgba[0], rgba[1], 1024);

    g_op = "precipitation";
    PrecipitationSystem ps[2];
    WeatherType pt = rnd(6) == 0 ? (WeatherType)(int)(rnd(40) - 20) : rtype();
    for (int s = 0; s < 2; s++) {
        memset(&ps[s], 0x33, sizeof(ps[s]));
        CALL(s, precipitation_init, &ps[s], pt);
    }
    cmp_precip(&ps[0], &ps[1]);
    for (int k = 0; k < 12; k++) {
        uint32_t which = rnd(8);
        float f = wildf(-2.0f, 4.0f);
        uint32_t u = rnd(4) == 0 ? (uint32_t)next64() : rnd(20000);
        if (which == 0) {
            float in = wildf(-0.5f, 1.5f);
            for (int s = 0; s < 2; s++)
                ps[s].intensity = in;
        } else if (which == 1) {
            uint32_t mp = rnd(4) == 0 ? 0xFFFFFFFFu : rnd(30000);
            for (int s = 0; s < 2; s++)
                ps[s].max_particles = mp;
        }
        for (int s = 0; s < 2; s++) {
            switch (which) {
            case 2: CALL(s, precipitation_emit, &ps[s], u); break;
            case 3: CALL(s, precipitation_simulate, &ps[s], f); break;
            case 4: CALL(s, precipitation_render, &ps[s]); break;
            case 5: CALL(s, precipitation_collision, &ps[s], f); break;
            case 6: CALL(s, precipitation_splash, &ps[s], u); break;
            default: CALL(s, precipitation_update, &ps[s], f); break;
            }
        }
        cmp_precip(&ps[0], &ps[1]);
        float acc = wildf(-1.0f, 10.0f);
        CF("precipitation_accumulation", c_ref_precipitation_accumulation(acc, &ps[0], f),
           precipitation_accumulation(acc, &ps[1], f));
    }
    CF("precipitation_accumulation NULL", c_ref_precipitation_accumulation(2.5f, NULL, 1.0f),
       precipitation_accumulation(2.5f, NULL, 1.0f));

    g_op = "lightning";
    LightningBolt bolts[2][4];
    LightningSystem ls[2];
    uint32_t maxb = rnd(5);
    memset(bolts, 0x11, sizeof(bolts));
    int null_bolts = rnd(8) == 0;
    for (int s = 0; s < 2; s++) {
        memset(&ls[s], 0, sizeof(ls[s]));
        ls[s].bolts = null_bolts ? NULL : bolts[s];
        ls[s].max_bolts = maxb;
    }
    float lt = wildf(-1.0f, 2.0f);
    ls[0].bolt_lifetime = ls[1].bolt_lifetime = lt;
    for (int k = 0; k < 6; k++) {
        float st[3], en[3];
        for (int i = 0; i < 3; i++) {
            st[i] = wildf(-100.0f, 100.0f);
            en[i] = wildf(-100.0f, 100.0f);
        }
        bool r[2];
        for (int s = 0; s < 2; s++)
            r[s] = CALL(s, lightning_generate_bolt, &ls[s], st, en);
        CU("lightning_generate_bolt result", r[0], r[1]);
        cmp_lightning(&ls[0], &ls[1], ls[0].bolts ? maxb : 0);
    }
    for (int s = 0; s < 2; s++)
        CALL(s, lightning_render, &ls[s]);
    {
        LightningBolt b[2];
        memset(&b[0], 0, sizeof(b[0]));
        for (int i = 0; i < 32; i++)
            for (int k = 0; k < 3; k++)
                b[0].segments[i][k] = wildf(-50.0f, 50.0f);
        b[0].segment_count = rnd(34);
        if (b[0].segment_count > 32)
            b[0].segment_count = 32;
        b[1] = b[0];
        float disp = wildf(-5.0f, 5.0f);
        for (int s = 0; s < 2; s++)
            CALL(s, lightning_subdivide, &b[s], disp);
        cmp_bolt(&b[0], &b[1]);
        b[0].lifetime = b[1].lifetime = wildf(0.0f, 2.0f);
        float fi = wildf(0.0f, 2.0f), fd = wildf(-1.0f, 3.0f);
        for (int s = 0; s < 2; s++)
            CALL(s, lightning_flash, &b[s], fi, fd);
        cmp_bolt(&b[0], &b[1]);
        for (int s = 0; s < 2; s++)
            CALL(s, lightning_subdivide, NULL, 1.0f);
        for (int s = 0; s < 2; s++)
            CALL(s, lightning_flash, NULL, 1.0f, 1.0f);
    }
    float d = wildf(-10.0f, 2000.0f), bd = wildf(-5.0f, 100.0f);
    CF("lightning_thunder_delay", c_ref_lightning_thunder_delay(d), lightning_thunder_delay(d));
    CF("lightning_damage", c_ref_lightning_damage(d * 0.01f, bd), lightning_damage(d * 0.01f, bd));
    float near = rndf(-0.2f, 0.2f);
    CF("lightning_damage near", c_ref_lightning_damage(near, bd), lightning_damage(near, bd));
}

int main(void) {
    g_m[0] = calloc(1, sizeof(WeatherManager));
    g_m[1] = calloc(1, sizeof(WeatherManager));
    /* NULL managers are ignored on both sides. */
    for (int s = 0; s < 2; s++) {
        CALL(s, weather_manager_init, NULL);
        CALL(s, weather_manager_update, NULL, 1.0f);
        CALL(s, weather_manager_set_weather, NULL, WEATHER_RAIN);
        CALL(s, weather_manager_transition_to, NULL, WEATHER_RAIN, 1.0f);
        CALL(s, weather_manager_shutdown, NULL);
        CALL(s, precipitation_init, NULL, WEATHER_RAIN);
        CALL(s, precipitation_update, NULL, 1.0f);
        CALL(s, precipitation_emit, NULL, 5);
        CALL(s, precipitation_simulate, NULL, 1.0f);
        CALL(s, precipitation_render, NULL);
        CALL(s, precipitation_collision, NULL, 1.0f);
        CALL(s, precipitation_splash, NULL, 5);
        CALL(s, lightning_render, NULL);
    }
    CU("random_weather NULL", c_ref_weather_manager_random_weather(NULL), weather_manager_random_weather(NULL));
    CU("generate_bolt NULL", c_ref_lightning_generate_bolt(NULL, NULL, NULL), lightning_generate_bolt(NULL, NULL, NULL));
    CU("get_at_position NULL", c_ref_weather_manager_get_at_position(NULL, NULL, NULL),
       weather_manager_get_at_position(NULL, NULL, NULL));
    compare_frees();

    for (g_seed = 0; g_seed < SEEDS; g_seed++) {
        g_rng = 0x3EA7ull * 1000003ull + (uint64_t)g_seed;
        g_step = -1;
        g_op = "init";
        init_both();
        cmp_managers();
        for (g_step = 0; g_step < OPS; g_step++) {
            uint32_t r = rnd(20);
            g_ops++;
            if (r < 8)
                op_update();
            else if (r < 10)
                op_set_weather();
            else if (r < 12)
                op_transition();
            else if (r < 13)
                op_random();
            else if (r < 16)
                op_fields();
            else if (r < 18)
                op_zones();
            else if (r < 19)
                standalone();
            else {
                g_op = "shutdown+init";
                shutdown_both();
                init_both();
            }
            cmp_managers();
            compare_frees();
        }
        g_op = "shutdown";
        shutdown_both();
        cmp_managers();
    }
    free(g_m[0]);
    free(g_m[1]);
    printf("weather_system parity: %d seeds x %d ops (%lu updates, %lu lightning strikes, %lu zone "
           "queries, %lu unified_memory_free calls), %lu checks, %lu mismatches\n",
           SEEDS, OPS, g_updates, g_strikes, g_zone_queries, g_frees, g_checks, g_mismatches);
    if (g_mismatches && !PARITY_REPORT_ONLY)
        return 1;
    return 0;
}
