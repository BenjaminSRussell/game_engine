/*
 * gameplay_abilities_parity_test.c
 *
 * Runs the original C ability system (src/engine/gameplay/gameplay_abilities.c,
 * built with -ffp-contract=off and its exported names renamed to c_ref_*) and
 * the Rust port (libengine_rs, rust/engine_gameplay_abilities) side by side.
 *
 * The ability system holds no process-wide state, so the two sides run
 * interleaved on their own components, with their own copies of the abilities
 * and effects. Seeded random operations cover attributes (add, set, get,
 * clamping, long names), instant and duration effects, granting, activation
 * with costs and cooldowns, cancellation, expiry on update, removal, stats and
 * component recreation. The ability callbacks record their calls per side.
 *
 * After every operation the driver compares the return values, the attribute
 * and ability state (a hash of the component), the callback calls, and the
 * log lines (count and text).
 */

#include "include/core/logger.h"
#include "include/gameplay/gameplay_abilities.h"

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifndef PARITY_REPORT_ONLY
#define PARITY_REPORT_ONLY 0
#endif

/* ---- the original C implementation (exported names renamed by the build) ---- */
AbilitySystemComponent *c_ref_gas_create_component(void *owner);
void c_ref_gas_destroy_component(AbilitySystemComponent *comp);
void c_ref_gas_give_ability(AbilitySystemComponent *comp, GameplayAbility *ability);
void c_ref_gas_grant_ability(AbilitySystemComponent *comp, GameplayAbility *ability);
void c_ref_gas_apply_effect_to_self(AbilitySystemComponent *comp, GameplayEffect *effect,
                                    void *source);
bool c_ref_gas_try_activate_ability(AbilitySystemComponent *comp, const char *ability_name);
bool c_ref_gas_activate_ability(AbilitySystemComponent *comp, const char *ability_name);
bool c_ref_gas_can_activate(AbilitySystemComponent *comp, const char *ability_name);
void c_ref_gas_cancel_ability(AbilitySystemComponent *comp, const char *ability_name);
bool c_ref_gas_get_ability_stats(AbilitySystemComponent *comp, const char *ability_name,
                                 AbilityStats *out_stats);
void c_ref_gas_update(AbilitySystemComponent *comp, f32 delta_time);
void c_ref_gas_add_attribute(AbilitySystemComponent *comp, const char *name, f32 value,
                             f32 max);
void c_ref_gas_set_attribute_value(AbilitySystemComponent *comp, const char *name, f32 value);
f32 c_ref_gas_get_attribute_value(AbilitySystemComponent *comp, const char *name);
void c_ref_gas_remove_effect(AbilitySystemComponent *comp, const char *effect_name);
bool c_ref_gas_has_tag(AbilitySystemComponent *comp, const char *tag_string);

/* The Rust port (libengine_rs) exports the original names; the header declares
 * them. */

/* ---- the C engine's logger, recorded per side ---- */

typedef struct {
  uint64_t logs;
  uint64_t log_hash;
} Record;

static Record g_rec[2];
static int g_cur;

static uint64_t fnv(uint64_t h, const void *p, size_t n) {
  const unsigned char *b = (const unsigned char *)p;
  if (h == 0)
    h = 1469598103934665603ull;
  for (size_t i = 0; i < n; i++) {
    h ^= b[i];
    h *= 1099511628211ull;
  }
  return h;
}

void unified_logger_log(LogLevel level, LogCategory category, const char *file,
                        int line, const char *function, const char *format,
                        ...) {
  (void)file;
  (void)line;
  (void)function;
  Record *rec = &g_rec[g_cur];
  int fields[2] = {(int)level, (int)category};
  rec->log_hash = fnv(rec->log_hash, fields, sizeof fields);
  rec->log_hash = fnv(rec->log_hash, format, strlen(format) + 1);
  rec->logs++;
}

/* ---- callbacks: record their calls per side ---- */

static char g_owner_tag[2];
static uint64_t g_cb[2];
static bool g_can_result = true;

static int side_of(void *owner) { return owner == &g_owner_tag[1] ? 1 : 0; }

static bool can_activate_cb(void *owner, const AbilitySpec *spec) {
  int s = side_of(owner);
  g_cb[s] = fnv(g_cb[s], "can", 3);
  g_cb[s] = fnv(g_cb[s], spec->ability->name, strlen(spec->ability->name));
  return g_can_result;
}

static void activate_cb(void *owner, AbilitySpec *spec) {
  int s = side_of(owner);
  g_cb[s] = fnv(g_cb[s], "act", 3);
  g_cb[s] = fnv(g_cb[s], spec->ability->name, strlen(spec->ability->name));
  g_cb[s] = fnv(g_cb[s], &spec->stats.activation_count, sizeof spec->stats.activation_count);
}

static void end_cb(void *owner, AbilitySpec *spec) {
  int s = side_of(owner);
  g_cb[s] = fnv(g_cb[s], "end", 3);
  g_cb[s] = fnv(g_cb[s], spec->ability->name, strlen(spec->ability->name));
}

/* ---- failure reporting and randomness ---- */

static unsigned long g_checks, g_fail;
static uint32_t g_seed, g_step;
static const char *g_op = "";

static void check(bool ok, const char *what) {
  g_checks++;
  if (!ok) {
    g_fail++;
    if (g_fail <= 20)
      fprintf(stderr, "MISMATCH seed %u step %u op %s: %s\n", g_seed, g_step, g_op,
              what);
  }
}

static uint64_t g_rng;

static uint32_t rnd(uint32_t n) {
  g_rng ^= g_rng << 13;
  g_rng ^= g_rng >> 7;
  g_rng ^= g_rng << 17;
  return n ? (uint32_t)(g_rng % n) : 0;
}

static float rnd_f(float lo, float hi) {
  return lo + (hi - lo) * (float)rnd(1000) / 1000.0f;
}

/* ---- the content: attributes, effects and abilities (per side) ---- */

#define N_ATTR_NAMES 4
static const char *const ATTR_NAMES[N_ATTR_NAMES] = {
    "mana", "stamina", "health", "a_very_long_attribute_name_over_thirty_two_chars"};
#define N_ABILITY_NAMES 4
static const char *const ABILITY_NAMES[N_ABILITY_NAMES] = {"Fireball", "Dash", "Heal",
                                                           "Nope"};
#define N_EFFECT_NAMES 4
static const char *const EFFECT_NAMES[N_EFFECT_NAMES] = {"Cooldown", "Regen", "Burn",
                                                         "Nope"};

#define N_EFFECTS 6
#define N_ABILITIES 3

typedef struct {
  GameplayEffect effects[N_EFFECTS];
  GameplayAbility abilities[N_ABILITIES];
  AbilitySystemComponent *comp;
} Side;

static Side g_side[2];

static void set_name(char *dst, size_t n, const char *src) {
  memset(dst, 0, n);
  strncpy(dst, src, n - 1);
}

static void build_content(Side *side) {
  memset(side->effects, 0, sizeof side->effects);
  memset(side->abilities, 0, sizeof side->abilities);

  GameplayEffect *e = side->effects;
  set_name(e[0].name, sizeof e[0].name, "Cost");
  e[0].duration_type = EFFECT_INSTANT;
  set_name(e[0].target_attribute, sizeof e[0].target_attribute, "mana");
  e[0].magnitude = -10.0f;

  set_name(e[1].name, sizeof e[1].name, "Cooldown");
  e[1].duration_type = EFFECT_DURATION;
  e[1].duration = 2.0f;

  set_name(e[2].name, sizeof e[2].name, "Regen");
  e[2].duration_type = EFFECT_DURATION;
  e[2].duration = 3.0f;
  set_name(e[2].target_attribute, sizeof e[2].target_attribute, "mana");
  e[2].magnitude = 1.0f;

  set_name(e[3].name, sizeof e[3].name, "Potion");
  e[3].duration_type = EFFECT_INSTANT;
  set_name(e[3].target_attribute, sizeof e[3].target_attribute, "mana");
  e[3].magnitude = 5.0f;

  set_name(e[4].name, sizeof e[4].name, "Drain");
  e[4].duration_type = EFFECT_INSTANT;
  set_name(e[4].target_attribute, sizeof e[4].target_attribute, "stamina");
  e[4].magnitude = -20.0f;

  set_name(e[5].name, sizeof e[5].name, "Burn");
  e[5].duration_type = EFFECT_DURATION;
  e[5].duration = 1.5f;

  GameplayAbility *a = side->abilities;
  set_name(a[0].name, sizeof a[0].name, "Fireball");
  a[0].cost_effect = &e[0];
  a[0].cooldown_effect = &e[1];
  a[0].can_activate = can_activate_cb;
  a[0].on_activate = activate_cb;
  a[0].on_end = end_cb;

  set_name(a[1].name, sizeof a[1].name, "Dash");
  a[1].cost_effect = &e[4];
  a[1].can_activate = can_activate_cb;
  a[1].on_activate = activate_cb;

  set_name(a[2].name, sizeof a[2].name, "Heal");
  a[2].cooldown_effect = &e[1];
  a[2].can_activate = can_activate_cb;
  a[2].on_activate = activate_cb;
  a[2].on_end = end_cb;
}

/* ---- operations ---- */

typedef enum {
  OP_RECREATE,
  OP_ADD_ATTR,
  OP_SET_ATTR,
  OP_GET_ATTR,
  OP_APPLY,
  OP_GIVE,
  OP_GRANT,
  OP_TRY_ACTIVATE,
  OP_ACTIVATE,
  OP_CAN_ACTIVATE,
  OP_CANCEL,
  OP_UPDATE,
  OP_REMOVE_EFFECT,
  OP_STATS,
  OP_HAS_TAG,
  OP_SET_CAN,
  OP_KIND_COUNT
} OpKind;

static const char *op_name(OpKind k) {
  static const char *names[] = {
      "recreate", "add_attr", "set_attr", "get_attr", "apply",   "give",
      "grant",    "try_activate", "activate", "can_activate", "cancel",
      "update",   "remove_effect", "stats",   "has_tag",    "set_can"};
  return names[k];
}

typedef struct {
  OpKind kind;
  uint32_t a, b;
  float f, g;
  bool flag;
} Op;

static Op gen_op(void) {
  Op o;
  memset(&o, 0, sizeof o);
  uint32_t r = rnd(100);
  if (r < 3)
    o.kind = OP_RECREATE;
  else if (r < 12)
    o.kind = OP_ADD_ATTR;
  else if (r < 22)
    o.kind = OP_SET_ATTR;
  else if (r < 28)
    o.kind = OP_GET_ATTR;
  else if (r < 36)
    o.kind = OP_APPLY;
  else if (r < 40)
    o.kind = OP_GIVE;
  else if (r < 43)
    o.kind = OP_GRANT;
  else if (r < 50)
    o.kind = OP_TRY_ACTIVATE;
  else if (r < 56)
    o.kind = OP_ACTIVATE;
  else if (r < 62)
    o.kind = OP_CAN_ACTIVATE;
  else if (r < 66)
    o.kind = OP_CANCEL;
  else if (r < 76)
    o.kind = OP_UPDATE;
  else if (r < 80)
    o.kind = OP_REMOVE_EFFECT;
  else if (r < 84)
    o.kind = OP_STATS;
  else if (r < 86)
    o.kind = OP_HAS_TAG;
  else
    o.kind = OP_SET_CAN;
  o.a = rnd(N_ATTR_NAMES + 1);
  o.b = rnd(N_EFFECTS + 1);
  o.f = rnd_f(-30.0f, 40.0f);
  o.g = rnd_f(0.0f, 2.0f);
  o.flag = rnd(3) != 0;
  return o;
}

typedef struct {
  bool ret;
  float value;
  AbilityStats stats;
} Result;

static const char *attr_name(uint32_t i) { return ATTR_NAMES[i % N_ATTR_NAMES]; }

/* Runs one operation on one side (0 is the C reference, 1 the Rust port). */
static Result apply(int side, const Op *o) {
  Result r;
  memset(&r, 0, sizeof r);
  Side *s = &g_side[side];
  void *owner = &g_owner_tag[side];
  AbilitySystemComponent *comp = s->comp;
  bool c_side = side == 0;
  const char *ability = ABILITY_NAMES[o->a % N_ABILITY_NAMES];
  const char *effect = EFFECT_NAMES[o->b % N_EFFECT_NAMES];

  switch (o->kind) {
  case OP_RECREATE:
    if (c_side)
      c_ref_gas_destroy_component(comp);
    else
      gas_destroy_component(comp);
    s->comp = c_side ? c_ref_gas_create_component(owner) : gas_create_component(owner);
    break;
  case OP_ADD_ATTR:
    if (c_side)
      c_ref_gas_add_attribute(comp, attr_name(o->a), o->f, o->g * 50.0f);
    else
      gas_add_attribute(comp, attr_name(o->a), o->f, o->g * 50.0f);
    break;
  case OP_SET_ATTR:
    if (c_side)
      c_ref_gas_set_attribute_value(comp, attr_name(o->a), o->f);
    else
      gas_set_attribute_value(comp, attr_name(o->a), o->f);
    break;
  case OP_GET_ATTR:
    r.value = c_side ? c_ref_gas_get_attribute_value(comp, attr_name(o->a))
                     : gas_get_attribute_value(comp, attr_name(o->a));
    break;
  case OP_APPLY:
    if (c_side)
      c_ref_gas_apply_effect_to_self(comp, &s->effects[o->b % N_EFFECTS], owner);
    else
      gas_apply_effect_to_self(comp, &s->effects[o->b % N_EFFECTS], owner);
    break;
  case OP_GIVE:
    if (c_side)
      c_ref_gas_give_ability(comp, &s->abilities[o->a % N_ABILITIES]);
    else
      gas_give_ability(comp, &s->abilities[o->a % N_ABILITIES]);
    break;
  case OP_GRANT:
    if (c_side)
      c_ref_gas_grant_ability(comp, &s->abilities[o->a % N_ABILITIES]);
    else
      gas_grant_ability(comp, &s->abilities[o->a % N_ABILITIES]);
    break;
  case OP_TRY_ACTIVATE:
    r.ret = c_side ? c_ref_gas_try_activate_ability(comp, ability)
                   : gas_try_activate_ability(comp, ability);
    break;
  case OP_ACTIVATE:
    r.ret = c_side ? c_ref_gas_activate_ability(comp, ability)
                   : gas_activate_ability(comp, ability);
    break;
  case OP_CAN_ACTIVATE:
    r.ret = c_side ? c_ref_gas_can_activate(comp, ability)
                   : gas_can_activate(comp, ability);
    break;
  case OP_CANCEL:
    if (c_side)
      c_ref_gas_cancel_ability(comp, ability);
    else
      gas_cancel_ability(comp, ability);
    break;
  case OP_UPDATE:
    if (c_side)
      c_ref_gas_update(comp, o->g);
    else
      gas_update(comp, o->g);
    break;
  case OP_REMOVE_EFFECT:
    if (c_side)
      c_ref_gas_remove_effect(comp, effect);
    else
      gas_remove_effect(comp, effect);
    break;
  case OP_STATS:
    r.ret = c_side ? c_ref_gas_get_ability_stats(comp, ability, &r.stats)
                   : gas_get_ability_stats(comp, ability, &r.stats);
    break;
  case OP_HAS_TAG:
    r.ret = c_side ? c_ref_gas_has_tag(comp, ability) : gas_has_tag(comp, ability);
    break;
  case OP_SET_CAN:
    g_can_result = o->flag;
    break;
  case OP_KIND_COUNT:
    break;
  }
  return r;
}

/* Hashes the component's observable state (not its addresses). */
static uint64_t snapshot(AbilitySystemComponent *comp) {
  uint64_t h = 0;
  if (comp->attribute_set) {
    h = fnv(h, &comp->attribute_set->attribute_count, sizeof(uint32_t));
    for (uint32_t i = 0; i < comp->attribute_set->attribute_count; i++) {
      GameplayAttribute *a = &comp->attribute_set->attributes[i];
      h = fnv(h, a->name, strlen(a->name) + 1);
      h = fnv(h, &a->base_value, sizeof a->base_value);
      h = fnv(h, &a->current_value, sizeof a->current_value);
      h = fnv(h, &a->min_value, sizeof a->min_value);
      h = fnv(h, &a->max_value, sizeof a->max_value);
    }
  }
  h = fnv(h, &comp->ability_count, sizeof comp->ability_count);
  for (uint32_t i = 0; i < comp->ability_count; i++) {
    AbilitySpec *spec = &comp->abilities[i];
    h = fnv(h, spec->ability->name, strlen(spec->ability->name) + 1);
    h = fnv(h, &spec->is_active, sizeof spec->is_active);
    h = fnv(h, &spec->cooldown_remaining, sizeof spec->cooldown_remaining);
    h = fnv(h, &spec->stats, sizeof spec->stats);
  }
  h = fnv(h, &comp->active_effect_count, sizeof comp->active_effect_count);
  for (uint32_t i = 0; i < comp->active_effect_count; i++) {
    ActiveGameplayEffect *ae = &comp->active_effects[i];
    h = fnv(h, ae->effect->name, strlen(ae->effect->name) + 1);
    h = fnv(h, &ae->time_remaining, sizeof ae->time_remaining);
    h = fnv(h, &ae->stack_count, sizeof ae->stack_count);
  }
  return h;
}

static void run_seed(uint32_t seed, uint32_t steps) {
  g_seed = seed;
  g_rng = (uint64_t)seed * 2654435761u + 1;
  g_can_result = true;
  memset(g_cb, 0, sizeof g_cb);
  memset(g_rec, 0, sizeof g_rec);

  for (int s = 0; s < 2; s++) {
    build_content(&g_side[s]);
    g_side[s].comp = s == 0 ? c_ref_gas_create_component(&g_owner_tag[0])
                            : gas_create_component(&g_owner_tag[1]);
  }

  for (g_step = 0; g_step < steps; g_step++) {
    Op o = gen_op();
    g_op = op_name(o.kind);
    Result out[2];
    uint64_t snap[2];
    uint64_t cb[2];
    Record rec[2];
    for (int s = 0; s < 2; s++) {
      g_cur = s;
      memset(&g_rec[s], 0, sizeof g_rec[s]);
      g_cb[s] = 0;
      out[s] = apply(s, &o);
      snap[s] = snapshot(g_side[s].comp);
      cb[s] = g_cb[s];
      rec[s] = g_rec[s];
    }
    g_cur = 0;
    check(out[0].ret == out[1].ret, "bool return value");
    check(memcmp(&out[0].value, &out[1].value, sizeof(float)) == 0, "attribute value");
    check(memcmp(&out[0].stats, &out[1].stats, sizeof(AbilityStats)) == 0,
          "ability stats");
    check(snap[0] == snap[1], "component state");
    check(cb[0] == cb[1], "ability callbacks");
    check(rec[0].logs == rec[1].logs, "log line count");
    check(rec[0].log_hash == rec[1].log_hash, "log text");
  }

  c_ref_gas_destroy_component(g_side[0].comp);
  gas_destroy_component(g_side[1].comp);
}

int main(void) {
  const uint32_t seeds = 60;
  const uint32_t steps = 1000;
  for (uint32_t seed = 1; seed <= seeds; seed++)
    run_seed(seed, steps);

  printf("gameplay abilities parity: %lu checks, %lu mismatches (%u seeds x %u steps)\n",
         g_checks, g_fail, seeds, steps);
  if (PARITY_REPORT_ONLY)
    return 0;
  return g_fail == 0 ? 0 : 1;
}
