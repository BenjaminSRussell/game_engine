/*
 * Golden transcript generator for engine_gameplay_health.
 *
 * Includes the C reference (src/engine/gameplay/combat/health.c) and runs a
 * fixed scenario, printing every observable result. Floats are printed as raw
 * IEEE-754 bit patterns. rust/engine_gameplay_health/src/golden_tests.rs
 * replays the same calls and must match tests/golden/health.golden byte for byte.
 *
 * Build (MinGW, from the repository root):
 *   gcc -std=c11 -O0 -Isrc/engine/include -Isrc/engine -Isrc \
 *       tests/golden/health_golden.c -o health_golden.exe -lm
 */
#include "../../src/engine/gameplay/combat/health.c"

#include <stdio.h>
#ifdef _WIN32
#include <fcntl.h>
#include <io.h>
#endif

void unified_logger_log(LogLevel level, LogCategory category, const char *file,
                        int line, const char *func, const char *fmt, ...) {
  (void)level; (void)category; (void)file; (void)line; (void)func; (void)fmt;
}

static void pf(const char *k, float v) {
  uint32_t b;
  memcpy(&b, &v, sizeof b);
  printf("%s %08x\n", k, (unsigned)b);
}
static void pu(const char *k, unsigned v) { printf("%s %u\n", k, v); }
static void pb(const char *k, int v) { printf("%s %d\n", k, v ? 1 : 0); }

static void dump(const char *k, const HealthComponent *h) {
  printf("%s\n", k);
  if (!h) { printf("  null\n"); return; }
  pf("  health", h->health);
  pf("  max_health", h->max_health);
  pf("  regeneration_rate", h->regeneration_rate);
  pf("  last_damage_time", h->last_damage_time);
  pb("  is_alive", h->is_alive);
}

int main(void) {
  setvbuf(stdout, NULL, _IONBF, 0);
#ifdef _WIN32
  _setmode(_fileno(stdout), _O_BINARY); /* LF only, as the Rust side prints */
#endif
  static World world;
  pb("system_init_null", health_system_init(NULL));
  pb("system_init", health_system_init(&world));

  HealthComponent *h = health_create_component(100.0f);
  dump("created", h);
  pb("damage_30", health_apply_damage(h, 30.0f));
  dump("after_damage_30", h);
  pb("damage_zero", health_apply_damage(h, 0.0f));
  pb("damage_negative", health_apply_damage(h, -5.0f));
  pb("heal_10", health_apply_healing(h, 10.0f));
  dump("after_heal_10", h);
  pb("heal_over_max", health_apply_healing(h, 500.0f));
  dump("after_heal_over_max", h);
  pb("heal_zero", health_apply_healing(h, 0.0f));
  pf("percentage_full", health_get_percentage(h));
  pb("at_full", health_is_at_full_health(h));

  health_apply_damage(h, 40.0f);
  pf("percentage_60", health_get_percentage(h));
  pb("at_full_after_damage", health_is_at_full_health(h));

  h->regeneration_rate = 2.5f;
  health_update(h, 0.5f);
  dump("after_regen_0_5", h);
  health_update(h, 0.2f);
  dump("after_regen_0_2", h);
  h->regeneration_rate = 0.0f;
  health_update(h, 1.0f);
  dump("after_regen_off", h);

  pb("damage_kills", health_apply_damage(h, 1000.0f));
  dump("after_kill", h);
  pb("heal_when_dead", health_apply_healing(h, 10.0f));
  pb("damage_when_dead", health_apply_damage(h, 10.0f));
  pb("is_alive", health_is_alive(h));
  pf("percentage_dead", health_get_percentage(h));

  health_revive(h);
  dump("after_revive", h);
  pb("is_alive_revived", health_is_alive(h));

  HealthComponent *z = health_create_component(0.0f);
  pf("percentage_zero_max", health_get_percentage(z));
  pb("zero_max_full", health_is_at_full_health(z));
  health_destroy_component(z);

  pb("null_damage", health_apply_damage(NULL, 1.0f));
  pb("null_heal", health_apply_healing(NULL, 1.0f));
  pb("null_alive", health_is_alive(NULL));
  pb("null_full", health_is_at_full_health(NULL));
  pf("null_percentage", health_get_percentage(NULL));
  health_update(NULL, 1.0f);
  health_revive(NULL);
  health_destroy_component(NULL);

  health_destroy_component(h);
  health_system_shutdown();
  pu("end", 0);
  return 0;
}
