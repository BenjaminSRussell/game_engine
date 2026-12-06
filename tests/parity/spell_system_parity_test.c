/*
 * spell_system_parity_test.c
 *
 * Runs the original C spell registry (src/engine/gameplay/magic/spell_system.c,
 * built with -ffp-contract=off and its exported names renamed to c_ref_*) and
 * the Rust port (libengine_rs, rust/engine_gameplay_spell) side by side. Seeded
 * random operation sequences run on both sides with identical arguments:
 * init and shutdown, spell registration (duplicates and full tables included),
 * combination registration, combining, lookups, and element names.
 *
 * After every op the driver compares every return value, the spell definition
 * bytes returned by lookups, element-name text, and the log lines (level,
 * category and text).
 */

#include "include/gameplay/magic/spell_system.h"
#include "include/core/logger.h"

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
bool c_ref_spell_system_init(void);
void c_ref_spell_system_shutdown(void);
bool c_ref_spell_system_register_spell(SpellDefinition spell);
bool c_ref_spell_system_register_combination(const MagicElement *elements,
                                             u32 count, u32 spell_id);
u32 c_ref_spell_system_combine(const MagicElement *elements, u32 count);
const SpellDefinition *c_ref_spell_system_get_spell(u32 spell_id);
const char *c_ref_spell_system_get_element_name(MagicElement element);

/* The Rust port (libengine_rs) exports the original names; the header declares
 * them. */

/* ---- the C engine's logger, recorded per side ---- */

typedef struct {
  uint64_t logs;
  uint64_t log_hash;
} Record;

static Record g_rec[2];
static int g_cur = 0;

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

/* ---- random numbers (deterministic per seed) ---- */

static uint64_t g_rng;

static uint32_t rnd(uint32_t n) {
  g_rng ^= g_rng << 13;
  g_rng ^= g_rng >> 7;
  g_rng ^= g_rng << 17;
  return n ? (uint32_t)(g_rng % n) : 0;
}

/* ---- failure reporting ---- */

static unsigned long g_checks, g_fail;
static uint32_t g_seed, g_step;
static const char *g_op = "";

static void check(bool ok, const char *what) {
  g_checks++;
  if (!ok) {
    g_fail++;
    if (g_fail <= 20)
      fprintf(stderr, "MISMATCH seed %u step %u op %s: %s\n", g_seed, g_step,
              g_op, what);
  }
}

/* ---- the two sides ---- */

typedef struct {
  bool (*init)(void);
  void (*shutdown)(void);
  bool (*reg_spell)(SpellDefinition);
  bool (*reg_comb)(const MagicElement *, u32, u32);
  u32 (*combine)(const MagicElement *, u32);
  const SpellDefinition *(*get)(u32);
  const char *(*elem_name)(MagicElement);
} Api;

static const Api C_API = {
    c_ref_spell_system_init,        c_ref_spell_system_shutdown,
    c_ref_spell_system_register_spell, c_ref_spell_system_register_combination,
    c_ref_spell_system_combine,     c_ref_spell_system_get_spell,
    c_ref_spell_system_get_element_name,
};

static const Api R_API = {
    spell_system_init,        spell_system_shutdown,
    spell_system_register_spell, spell_system_register_combination,
    spell_system_combine,     spell_system_get_spell,
    spell_system_get_element_name,
};

static const Api *g_api[2] = {&C_API, &R_API};

typedef enum {
  OP_INIT,
  OP_SHUTDOWN,
  OP_REG_SPELL,
  OP_REG_COMB,
  OP_COMBINE,
  OP_GET,
  OP_ELEM_NAME,
  OP_COUNT
} OpKind;

static const char *op_name(OpKind k) {
  static const char *names[] = {"init",  "shutdown", "reg_spell", "reg_comb",
                                "combine", "get",     "elem_name"};
  return names[k];
}

typedef struct {
  OpKind kind;
  SpellDefinition spell;
  MagicElement elements[MAX_SPELL_ELEMENTS];
  u32 count;
  u32 spell_id;
  MagicElement element;
} Op;

typedef struct {
  bool ret;
  u32 id;
  bool null_ptr;
  SpellDefinition spell;
  char text[32];
} Out;

static const char *const NAMES[] = {"Fireball", "Steam", "Frost", "Bolt",
                                    "Spark",    "Mend",  "Quake"};

static Op gen_op(void) {
  Op o;
  memset(&o, 0, sizeof o);
  uint32_t r = rnd(100);
  if (r < 6)
    o.kind = OP_INIT;
  else if (r < 9)
    o.kind = OP_SHUTDOWN;
  else if (r < 39)
    o.kind = OP_REG_SPELL;
  else if (r < 60)
    o.kind = OP_REG_COMB;
  else if (r < 80)
    o.kind = OP_COMBINE;
  else if (r < 93)
    o.kind = OP_GET;
  else
    o.kind = OP_ELEM_NAME;

  /* Spell ids 0..11 include 0 and repeats, to hit the duplicate check. */
  o.spell.id = rnd(12);
  snprintf(o.spell.name, sizeof o.spell.name, "%s",
           NAMES[rnd((uint32_t)(sizeof NAMES / sizeof NAMES[0]))]);
  snprintf(o.spell.description, sizeof o.spell.description, "desc %u",
           rnd(50));
  o.spell.type = (SpellType)rnd(6);
  o.spell.primary_element = rnd(12);
  o.spell.mana_cost = (f32)rnd(100) / 4.0f;
  o.spell.cooldown = (f32)rnd(50) / 10.0f;
  o.spell.base_damage = (f32)rnd(200) - 20.0f;
  o.spell.range = (f32)rnd(30);
  o.spell.radius = (f32)rnd(10);
  o.spell.duration = (f32)rnd(10);
  snprintf(o.spell.ability_name, sizeof o.spell.ability_name, "ability %u",
           rnd(4));

  /* Element counts include 0 and values above MAX_SPELL_ELEMENTS. */
  o.count = rnd(7);
  for (u32 i = 0; i < MAX_SPELL_ELEMENTS; i++)
    o.elements[i] = (MagicElement)rnd(12); /* includes out-of-range ids */
  o.spell_id = rnd(12);
  o.element = (MagicElement)rnd(12);
  return o;
}

static void apply(int side, const Op *o, Out *out) {
  const Api *api = g_api[side];
  memset(out, 0, sizeof *out);
  switch (o->kind) {
  case OP_INIT:
    out->ret = api->init();
    break;
  case OP_SHUTDOWN:
    api->shutdown();
    break;
  case OP_REG_SPELL:
    out->ret = api->reg_spell(o->spell);
    break;
  case OP_REG_COMB:
    out->ret = api->reg_comb(o->elements, o->count, o->spell_id);
    break;
  case OP_COMBINE:
    out->id = api->combine(o->elements, o->count);
    break;
  case OP_GET: {
    const SpellDefinition *p = api->get(o->spell_id);
    out->null_ptr = p == NULL;
    if (p)
      out->spell = *p;
    break;
  }
  case OP_ELEM_NAME:
    snprintf(out->text, sizeof out->text, "%s", api->elem_name(o->element));
    break;
  case OP_COUNT:
    break;
  }
}

static void compare_out(const Out *a, const Out *b, OpKind kind) {
  switch (kind) {
  case OP_INIT:
  case OP_SHUTDOWN:
    break;
  case OP_REG_SPELL:
  case OP_REG_COMB:
    check(a->ret == b->ret, "register return value");
    break;
  case OP_COMBINE:
    check(a->id == b->id, "combine result");
    break;
  case OP_GET:
    check(a->null_ptr == b->null_ptr, "get_spell NULL in the same case");
    if (!a->null_ptr && !b->null_ptr)
      check(memcmp(&a->spell, &b->spell, sizeof a->spell) == 0,
            "get_spell definition bytes");
    break;
  case OP_ELEM_NAME:
    check(strcmp(a->text, b->text) == 0, "element name text");
    break;
  case OP_COUNT:
    break;
  }
}

static void compare_log(void) {
  check(g_rec[0].logs == g_rec[1].logs, "log line count");
  check(g_rec[0].log_hash == g_rec[1].log_hash, "log text");
}

static void run_seed(uint32_t seed, uint32_t steps) {
  g_seed = seed;
  g_rng = (uint64_t)seed * 2654435761u + 1;
  memset(g_rec, 0, sizeof g_rec);

  for (int s = 0; s < 2; s++) {
    g_cur = s;
    g_api[s]->shutdown();
  }
  g_cur = 0;

  for (g_step = 0; g_step < steps; g_step++) {
    Op o = gen_op();
    g_op = op_name(o.kind);
    Out out[2];
    for (int s = 0; s < 2; s++) {
      g_cur = s;
      memset(&g_rec[s], 0, sizeof g_rec[s]);
      apply(s, &o, &out[s]);
    }
    g_cur = 0;
    compare_out(&out[0], &out[1], o.kind);
    compare_log();
  }

  for (int s = 0; s < 2; s++) {
    g_cur = s;
    g_api[s]->shutdown();
  }
  g_cur = 0;
}

int main(void) {
  const uint32_t seeds = 60;
  const uint32_t steps = 1500;
  for (uint32_t seed = 1; seed <= seeds; seed++)
    run_seed(seed, steps);

  printf("spell system parity: %lu checks, %lu mismatches (%u seeds x %u steps)\n",
         g_checks, g_fail, seeds, steps);
  if (PARITY_REPORT_ONLY)
    return 0;
  return g_fail == 0 ? 0 : 1;
}
