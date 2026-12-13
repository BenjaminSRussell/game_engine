/*
 * Golden transcript generator for engine_gameplay_abilities.
 *
 * Includes the C reference (src/engine/gameplay/gameplay_abilities.c) and runs
 * a fixed scenario, printing every observable result. Floats are printed as
 * raw IEEE-754 bit patterns. rust/engine_gameplay_abilities/src/golden_tests.rs
 * replays the same calls and must match tests/golden/abilities.golden byte for
 * byte.
 *
 * Build (MinGW, from the repository root):
 *   gcc -std=c11 -O0 -Isrc/engine/include -Isrc/engine -Isrc \
 *       tests/golden/abilities_golden.c -o abilities_golden.exe -lm
 */
#include "../../src/engine/gameplay/gameplay_abilities.c"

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
static void pf2(const char *a, const char *b, float v) {
  char k[160];
  snprintf(k, sizeof k, "  %s.%s", a, b);
  pf(k, v);
}
static void pu2(const char *a, const char *b, unsigned v) {
  char k[160];
  snprintf(k, sizeof k, "  %s.%s", a, b);
  pu(k, v);
}

static unsigned activations, ends;

static bool can_yes(void *o, const AbilitySpec *s) { (void)o; (void)s; return true; }
static bool can_no(void *o, const AbilitySpec *s) { (void)o; (void)s; return false; }
static void on_act(void *o, AbilitySpec *s) { (void)o; (void)s; activations++; }
static void on_end_cb(void *o, AbilitySpec *s) { (void)o; (void)s; ends++; }

static void mk_effect(GameplayEffect *e, const char *name, EffectDurationType type,
                      float duration, const char *target, float magnitude) {
  memset(e, 0, sizeof *e);
  strncpy(e->name, name, 63);
  e->duration_type = type;
  e->duration = duration;
  strncpy(e->target_attribute, target, 31);
  e->magnitude = magnitude;
}

static void mk_ability(GameplayAbility *a, const char *name, GameplayEffect *cost,
                       GameplayEffect *cooldown,
                       bool (*can)(void *, const AbilitySpec *),
                       void (*end)(void *, AbilitySpec *)) {
  memset(a, 0, sizeof *a);
  strncpy(a->name, name, 63);
  a->cost_effect = cost;
  a->cooldown_effect = cooldown;
  a->can_activate = can;
  a->on_activate = on_act;
  a->on_end = end;
}

static void dump(const char *k, const AbilitySystemComponent *c) {
  printf("%s\n", k);
  const AttributeSet *set = c->attribute_set;
  pu("  attribute_count", set->attribute_count);
  for (unsigned i = 0; i < set->attribute_count; i++) {
    const GameplayAttribute *a = &set->attributes[i];
    pf2(a->name, "base", a->base_value);
    pf2(a->name, "current", a->current_value);
    pf2(a->name, "min", a->min_value);
    pf2(a->name, "max", a->max_value);
  }
  pu("  ability_count", c->ability_count);
  for (unsigned i = 0; i < c->ability_count; i++) {
    const AbilitySpec *s = &c->abilities[i];
    pu2(s->ability->name, "active", s->is_active ? 1 : 0);
    pf2(s->ability->name, "cooldown", s->cooldown_remaining);
    pu2(s->ability->name, "activations", s->stats.activation_count);
    pf2(s->ability->name, "active_time", s->stats.total_active_time);
  }
  pu("  effect_count", c->active_effect_count);
  for (unsigned i = 0; i < c->active_effect_count; i++) {
    const ActiveGameplayEffect *e = &c->active_effects[i];
    pf2(e->effect->name, "start_time", e->start_time);
    pf2(e->effect->name, "time_remaining", e->time_remaining);
    pu2(e->effect->name, "stack_count", e->stack_count);
    pb("  source_is_owner", e->source_actor == c->owner_actor);
  }
  pu("  on_activate_calls", activations);
  pu("  on_end_calls", ends);
}

int main(void) {
  setvbuf(stdout, NULL, _IONBF, 0);
#ifdef _WIN32
  _setmode(_fileno(stdout), _O_BINARY); /* LF only, as the Rust side prints */
#endif
  static int owner;
  AbilitySystemComponent *c = gas_create_component(&owner);
  pb("owner_stored", c->owner_actor == &owner);

  /* Attributes: add, truncate a long name to 31 bytes, clamp on set. */
  gas_add_attribute(c, "mana", 50.0f, 100.0f);
  gas_add_attribute(c, "stamina", 30.0f, 30.0f);
  gas_add_attribute(c, "abcdefghijklmnopqrstuvwxyz0123456789", 1.0f, 2.0f);
  gas_add_attribute(c, NULL, 9.0f, 9.0f);
  dump("after_attributes", c);
  pf("get_mana", gas_get_attribute_value(c, "mana"));
  pf("get_missing", gas_get_attribute_value(c, "missing"));
  pf("get_truncated", gas_get_attribute_value(c, "abcdefghijklmnopqrstuvwxyz01234"));
  pf("get_untruncated", gas_get_attribute_value(c, "abcdefghijklmnopqrstuvwxyz0123456789"));
  gas_set_attribute_value(c, "mana", 150.0f);
  pf("set_over_max", gas_get_attribute_value(c, "mana"));
  gas_set_attribute_value(c, "mana", -5.0f);
  pf("set_under_min", gas_get_attribute_value(c, "mana"));
  gas_set_attribute_value(c, "mana", 42.5f);
  pf("set_42_5", gas_get_attribute_value(c, "mana"));
  gas_set_attribute_value(c, "missing", 1.0f);
  gas_set_attribute_value(c, NULL, 1.0f);

  /* Instant effects change the attribute and clamp; others are no-ops. */
  static GameplayEffect potion, drain, ghost, blank, buff, aura, cost, cooldown;
  mk_effect(&potion, "Potion", EFFECT_INSTANT, 0.0f, "mana", 30.0f);
  mk_effect(&drain, "Drain", EFFECT_INSTANT, 0.0f, "mana", -500.0f);
  mk_effect(&ghost, "Ghost", EFFECT_INSTANT, 0.0f, "missing", 5.0f);
  mk_effect(&blank, "Blank", EFFECT_INSTANT, 0.0f, "", 5.0f);
  mk_effect(&buff, "Buff", EFFECT_DURATION, 3.0f, "stamina", 5.0f);
  mk_effect(&aura, "Aura", EFFECT_INFINITE, 0.0f, "stamina", 1.0f);
  mk_effect(&cost, "Cost", EFFECT_INSTANT, 0.0f, "mana", -25.0f);
  mk_effect(&cooldown, "Cooldown", EFFECT_DURATION, 1.5f, "", 0.0f);

  gas_apply_effect_to_self(c, &potion, &owner);
  pf("after_potion", gas_get_attribute_value(c, "mana"));
  gas_apply_effect_to_self(c, &drain, &owner);
  pf("after_drain", gas_get_attribute_value(c, "mana"));
  gas_apply_effect_to_self(c, &ghost, &owner);
  gas_apply_effect_to_self(c, &blank, &owner);
  gas_apply_effect_to_self(c, NULL, &owner);
  gas_apply_effect_to_self(NULL, &potion, &owner);
  gas_set_attribute_value(c, "mana", 60.0f);
  gas_apply_effect_to_self(c, &buff, NULL);
  gas_apply_effect_to_self(c, &aura, &owner);
  dump("after_effects", c);

  /* Abilities. */
  static GameplayAbility fireball, dash, locked;
  mk_ability(&fireball, "Fireball", &cost, &cooldown, can_yes, on_end_cb);
  mk_ability(&dash, "Dash", NULL, NULL, can_yes, NULL);
  mk_ability(&locked, "Locked", NULL, NULL, can_no, on_end_cb);
  gas_give_ability(c, &fireball);
  gas_grant_ability(c, &dash);
  gas_grant_ability(c, &locked);
  gas_grant_ability(c, NULL);
  gas_grant_ability(NULL, &dash);
  dump("after_grant", c);

  pb("can_fireball", gas_can_activate(c, "Fireball"));
  pb("activate_fireball", gas_activate_ability(c, "Fireball"));
  dump("after_fireball", c);
  pb("can_fireball_cooling", gas_can_activate(c, "Fireball"));
  pb("activate_fireball_cooling", gas_activate_ability(c, "Fireball"));
  pb("try_fireball_cooling", gas_try_activate_ability(c, "Fireball"));
  pb("activate_dash", gas_activate_ability(c, "Dash"));
  pb("can_dash_active", gas_can_activate(c, "Dash"));
  pb("activate_dash_active", gas_activate_ability(c, "Dash"));
  pb("try_dash_active", gas_try_activate_ability(c, "Dash"));
  pb("can_locked", gas_can_activate(c, "Locked"));
  pb("activate_locked", gas_activate_ability(c, "Locked"));
  pb("try_locked", gas_try_activate_ability(c, "Locked"));
  pb("can_missing", gas_can_activate(c, "Missing"));
  pb("activate_missing", gas_activate_ability(c, "Missing"));
  pb("try_missing", gas_try_activate_ability(c, "Missing"));
  dump("after_activations", c);

  gas_update(c, 0.5f);
  dump("after_update_0_5", c);
  gas_update(c, 1.0f);
  dump("after_update_1_0", c);

  gas_cancel_ability(c, "Fireball");
  gas_cancel_ability(c, "Dash");
  gas_cancel_ability(c, "Fireball");
  gas_cancel_ability(c, "Missing");
  dump("after_cancel", c);

  AbilityStats st = {7, 7.0f};
  pb("stats_fireball", gas_get_ability_stats(c, "Fireball", &st));
  pu("  activation_count", st.activation_count);
  pf("  total_active_time", st.total_active_time);
  pb("stats_dash", gas_get_ability_stats(c, "Dash", &st));
  pu("  activation_count", st.activation_count);
  pf("  total_active_time", st.total_active_time);
  pb("stats_missing", gas_get_ability_stats(c, "Missing", &st));
  pb("stats_null_out", gas_get_ability_stats(c, "Fireball", NULL));

  gas_set_attribute_value(c, "mana", 10.0f);
  pb("can_fireball_poor", gas_can_activate(c, "Fireball"));
  pb("activate_fireball_poor", gas_activate_ability(c, "Fireball"));
  gas_set_attribute_value(c, "mana", 25.0f);
  pb("can_fireball_exact", gas_can_activate(c, "Fireball"));
  pb("activate_fireball_exact", gas_activate_ability(c, "Fireball"));
  dump("after_exact_cost", c);

  gas_update(c, 2.0f);
  dump("after_update_2_0", c);

  gas_apply_effect_to_self(c, &buff, &owner);
  gas_apply_effect_to_self(c, &aura, &owner);
  gas_apply_effect_to_self(c, &buff, &owner);
  dump("before_remove", c);
  gas_remove_effect(c, "Buff");
  dump("after_remove_buff", c);
  gas_remove_effect(c, "Missing");
  gas_remove_effect(c, "Aura");
  dump("after_remove_aura", c);

  pb("has_tag", gas_has_tag(c, "Any"));
  pb("has_tag_null_comp", gas_has_tag(NULL, "Any"));

  pf("null_get", gas_get_attribute_value(NULL, "mana"));
  pf("null_name_get", gas_get_attribute_value(c, NULL));
  pb("null_can", gas_can_activate(NULL, "Dash"));
  pb("null_name_can", gas_can_activate(c, NULL));
  pb("null_activate", gas_activate_ability(NULL, "Dash"));
  pb("null_name_activate", gas_activate_ability(c, NULL));
  pb("null_stats", gas_get_ability_stats(NULL, "Dash", &st));
  gas_update(NULL, 1.0f);
  gas_add_attribute(NULL, "x", 1.0f, 1.0f);
  gas_set_attribute_value(NULL, "x", 1.0f);
  gas_remove_effect(NULL, "Buff");
  gas_destroy_component(NULL);

  gas_destroy_component(c);
  pu("end", 0);
  return 0;
}
