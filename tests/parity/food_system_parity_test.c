/*
 * food_system_parity_test.c
 *
 * Runs the original C food system (src/engine/gameplay/food_system.c, built
 * with -ffp-contract=off and its exported names renamed to c_ref_*) against
 * the Rust port (libengine_rs, rust/engine_gameplay_food). Seeded random
 * operation sequences cover food items, nutrients, preparation, buffs,
 * consumption, cooking, furnace recipes, nutrition updates and queries.
 *
 * The food system calls the item database and the crafting system. Both are
 * the Rust ports on both sides, so the two sides would share that state if
 * they ran interleaved. Each seed therefore runs in two phases: the C side
 * runs every step and records its results, the item database, crafting and
 * food state are shut down, and then the Rust side runs the same steps and
 * the results are compared step by step. Every op is seeded identically
 * (rand() and the engine clock), so both phases see the same inputs.
 *
 * After every op the driver compares the return values, the outputs (the
 * food snapshot hashes, nutrition values and status flags) and the log lines
 * (level, category and text).
 */

#include "include/core/utils.h"
#include "include/core/logger.h"
#include "include/gameplay/food_system.h"
#include "include/gameplay/crafting_system.h"
#include "include/gameplay/inventory/item_database.h"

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
bool c_ref_food_system_init(void);
void c_ref_food_system_shutdown(void);
uint32_t c_ref_food_add_item(const char *name, const char *description,
                             float health_restore, float stamina_restore,
                             float hunger_reduction, float thirst_reduction);
bool c_ref_food_add_nutrient(uint32_t item_id, nutrient_type_t type, float amount,
                             float quality);
bool c_ref_food_set_preparation(uint32_t item_id, bool requires_cooking,
                                uint32_t prep_time_ms, bool is_perishable,
                                uint32_t spoil_time_ms);
bool c_ref_food_set_buff(uint32_t item_id, uint32_t buff_id, float duration);
bool c_ref_food_consume_item(uint32_t player_id, uint32_t item_id, uint32_t quantity);
bool c_ref_food_cook_item(uint32_t player_id, uint32_t raw_item_id,
                          uint32_t cooked_item_id);
bool c_ref_food_set_cooking_result(uint32_t raw_item_id, uint32_t cooked_item_id);
void c_ref_food_register_furnace_recipes(void);
bool c_ref_food_set_cooking_recipe(uint32_t raw_item_id, uint32_t cooked_item_id,
                                   uint32_t station_type, uint32_t cook_time_ms);
void c_ref_food_update_player(uint32_t player_id, float delta_time);
void c_ref_food_set_activity_level(uint32_t player_id, float activity_multiplier);
void c_ref_food_set_metabolism(uint32_t player_id, float metabolism_rate);
bool c_ref_food_is_spoiled(uint32_t item_id, uint32_t creation_time_ms);
float c_ref_food_get_nutrition_level(uint32_t player_id, nutrient_type_t nutrient_type);
void c_ref_food_get_nutrition_status(uint32_t player_id, bool *is_hungry,
                                     bool *is_thirsty, bool *is_overfed,
                                     float *health_bonus, float *stamina_bonus);
const food_item_t *c_ref_food_get_item(uint32_t item_id);
void c_ref_food_get_all_items(const food_item_t **items, uint32_t *item_count);

/* The Rust port (libengine_rs) exports the original names; the headers declare
 * them. */

/* ---- the engine services the C file calls, provided by the driver ---- */

static uint64_t g_now;

u64 get_current_time_ms(void) { return g_now; }

/* ---- the C engine's logger, recorded per side ---- */

typedef struct {
  uint64_t logs;
  uint64_t log_hash;
} Record;

static Record g_rec;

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
  int fields[2] = {(int)level, (int)category};
  g_rec.log_hash = fnv(g_rec.log_hash, fields, sizeof fields);
  g_rec.log_hash = fnv(g_rec.log_hash, format, strlen(format) + 1);
  g_rec.logs++;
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

/* ---- test data ---- */

static const char *const NAMES[] = {"Apple",      "Bread",      "Stew",
                                    "Raw Fish",   "Cooked Fish", "Berries",
                                    "A food name that is much longer than the thirty-two byte name field",
                                    "Nope"};
#define N_NAMES (sizeof NAMES / sizeof NAMES[0])

typedef enum {
  OP_INIT,
  OP_SHUTDOWN,
  OP_ADD_ITEM,
  OP_ADD_NUTRIENT,
  OP_SET_PREP,
  OP_SET_BUFF,
  OP_CONSUME,
  OP_COOK,
  OP_SET_COOK_RESULT,
  OP_REG_FURNACE,
  OP_SET_COOK_RECIPE,
  OP_UPDATE_PLAYER,
  OP_ACTIVITY,
  OP_METABOLISM,
  OP_IS_SPOILED,
  OP_NUT_LEVEL,
  OP_NUT_STATUS,
  OP_GET_ITEM,
  OP_GET_ALL,
  OP_KIND_COUNT
} OpKind;

static const char *op_name(OpKind k) {
  static const char *names[] = {
      "init",          "shutdown",       "add_item",     "add_nutrient",
      "set_prep",      "set_buff",       "consume",      "cook",
      "set_cook_result", "reg_furnace",  "set_cook_recipe", "update_player",
      "activity",      "metabolism",     "is_spoiled",   "nut_level",
      "nut_status",    "get_item",       "get_all"};
  return names[k];
}

typedef struct {
  OpKind kind;
  uint32_t now;
  uint32_t id;      /* food id */
  uint32_t id2;     /* second food or cooked id */
  uint32_t a, b;    /* quantities, types, flags */
  uint32_t player;
  bool flag;
  float f;
  const char *name;
  bool null_name;
} Op;

typedef struct {
  bool ret;
  uint32_t num;
  bool null_ptr;
  uint64_t hash;
  float f[2];
  bool b[3];
} Out;

static Op gen_op(void) {
  Op o;
  memset(&o, 0, sizeof o);
  uint32_t r = rnd(100);
  if (r < 3)
    o.kind = OP_INIT;
  else if (r < 5)
    o.kind = OP_SHUTDOWN;
  else if (r < 14)
    o.kind = OP_ADD_ITEM;
  else if (r < 24)
    o.kind = OP_ADD_NUTRIENT;
  else if (r < 30)
    o.kind = OP_SET_PREP;
  else if (r < 34)
    o.kind = OP_SET_BUFF;
  else if (r < 42)
    o.kind = OP_CONSUME;
  else if (r < 46)
    o.kind = OP_COOK;
  else if (r < 51)
    o.kind = OP_SET_COOK_RESULT;
  else if (r < 53)
    o.kind = OP_REG_FURNACE;
  else if (r < 57)
    o.kind = OP_SET_COOK_RECIPE;
  else if (r < 67)
    o.kind = OP_UPDATE_PLAYER;
  else if (r < 70)
    o.kind = OP_ACTIVITY;
  else if (r < 72)
    o.kind = OP_METABOLISM;
  else if (r < 77)
    o.kind = OP_IS_SPOILED;
  else if (r < 83)
    o.kind = OP_NUT_LEVEL;
  else if (r < 88)
    o.kind = OP_NUT_STATUS;
  else if (r < 94)
    o.kind = OP_GET_ITEM;
  else
    o.kind = OP_GET_ALL;

  o.now = rnd(6000);
  o.id = rnd(7);
  o.id2 = rnd(8);
  o.a = rnd(9);
  o.b = rnd(4);
  o.player = rnd(3);
  o.flag = rnd(2) != 0;
  o.f = (float)rnd(9) / 4.0f;
  o.name = NAMES[rnd((uint32_t)N_NAMES)];
  o.null_name = rnd(20) == 0;
  return o;
}

/* A hash of every observable field of a food item, so the outputs compare
 * without comparing padding bytes. */
static uint64_t hash_food(uint64_t h, const food_item_t *f) {
  h = fnv(h, &f->item_id, sizeof f->item_id);
  h = fnv(h, f->name, strnlen(f->name, FOOD_NAME_LENGTH));
  h = fnv(h, f->description, strnlen(f->description, FOOD_DESCRIPTION_LENGTH));
  h = fnv(h, &f->nutrient_count, sizeof f->nutrient_count);
  for (int i = 0; i < MAX_NUTRIENTS; i++) {
    h = fnv(h, &f->nutrients[i].type, sizeof f->nutrients[i].type);
    h = fnv(h, &f->nutrients[i].amount, sizeof f->nutrients[i].amount);
    h = fnv(h, &f->nutrients[i].quality, sizeof f->nutrients[i].quality);
  }
  h = fnv(h, &f->health_restore, sizeof f->health_restore);
  h = fnv(h, &f->stamina_restore, sizeof f->stamina_restore);
  h = fnv(h, &f->hunger_reduction, sizeof f->hunger_reduction);
  h = fnv(h, &f->thirst_reduction, sizeof f->thirst_reduction);
  h = fnv(h, &f->preparation_time_ms, sizeof f->preparation_time_ms);
  h = fnv(h, &f->requires_cooking, sizeof f->requires_cooking);
  h = fnv(h, &f->cooked_item_id, sizeof f->cooked_item_id);
  h = fnv(h, &f->crafting_recipe_registered, sizeof f->crafting_recipe_registered);
  h = fnv(h, &f->is_perishable, sizeof f->is_perishable);
  h = fnv(h, &f->spoil_time_ms, sizeof f->spoil_time_ms);
  h = fnv(h, &f->buff_id, sizeof f->buff_id);
  h = fnv(h, &f->buff_duration, sizeof f->buff_duration);
  h = fnv(h, &f->weight, sizeof f->weight);
  h = fnv(h, &f->stack_size, sizeof f->stack_size);
  h = fnv(h, &f->enabled, sizeof f->enabled);
  return h;
}

/* Every op applies to one side: 0 is the C reference, 1 the Rust port. */
static void apply(int side, const Op *o, Out *out) {
  memset(out, 0, sizeof *out);
  switch (o->kind) {
  case OP_INIT:
    /* The item database and the crafting table are shared Rust state; each
     * phase brings them up in the same order. */
    item_database_init(0);
    crafting_init();
    out->ret = side == 0 ? c_ref_food_system_init() : food_system_init();
    break;
  case OP_SHUTDOWN:
    if (side == 0)
      c_ref_food_system_shutdown();
    else
      food_system_shutdown();
    item_database_shutdown();
    crafting_shutdown();
    break;
  case OP_ADD_ITEM: {
    const char *name = o->null_name ? NULL : o->name;
    const char *desc = NAMES[(o->a + 1) % N_NAMES];
    out->num = side == 0
                   ? c_ref_food_add_item(name, desc, o->f, o->f * 2.0f, o->f * 3.0f,
                                         o->f)
                   : food_add_item(name, desc, o->f, o->f * 2.0f, o->f * 3.0f, o->f);
    break;
  }
  case OP_ADD_NUTRIENT:
    out->ret = side == 0
                   ? c_ref_food_add_nutrient(o->id, (nutrient_type_t)(o->a % 8),
                                             o->f * 10.0f, o->f)
                   : food_add_nutrient(o->id, (nutrient_type_t)(o->a % 8),
                                       o->f * 10.0f, o->f);
    break;
  case OP_SET_PREP:
    out->ret = side == 0
                   ? c_ref_food_set_preparation(o->id, o->flag, o->now % 3000,
                                                o->b % 2 == 0, o->now)
                   : food_set_preparation(o->id, o->flag, o->now % 3000,
                                          o->b % 2 == 0, o->now);
    break;
  case OP_SET_BUFF:
    out->ret = side == 0 ? c_ref_food_set_buff(o->id, o->a, o->f * 60.0f)
                         : food_set_buff(o->id, o->a, o->f * 60.0f);
    break;
  case OP_CONSUME:
    out->ret = side == 0 ? c_ref_food_consume_item(o->player, o->id, o->a % 5)
                         : food_consume_item(o->player, o->id, o->a % 5);
    break;
  case OP_COOK:
    out->ret = side == 0 ? c_ref_food_cook_item(o->player, o->id, o->id2)
                         : food_cook_item(o->player, o->id, o->id2);
    break;
  case OP_SET_COOK_RESULT:
    out->ret = side == 0 ? c_ref_food_set_cooking_result(o->id, o->id2)
                         : food_set_cooking_result(o->id, o->id2);
    break;
  case OP_REG_FURNACE:
    if (side == 0)
      c_ref_food_register_furnace_recipes();
    else
      food_register_furnace_recipes();
    break;
  case OP_SET_COOK_RECIPE:
    out->ret = side == 0
                   ? c_ref_food_set_cooking_recipe(o->id, o->id2, o->a % 3,
                                                   o->now % 2000)
                   : food_set_cooking_recipe(o->id, o->id2, o->a % 3, o->now % 2000);
    break;
  case OP_UPDATE_PLAYER:
    if (side == 0)
      c_ref_food_update_player(o->player, o->f);
    else
      food_update_player(o->player, o->f);
    break;
  case OP_ACTIVITY:
    if (side == 0)
      c_ref_food_set_activity_level(o->player, o->f * 2.0f);
    else
      food_set_activity_level(o->player, o->f * 2.0f);
    break;
  case OP_METABOLISM:
    if (side == 0)
      c_ref_food_set_metabolism(o->player, o->f + 0.5f);
    else
      food_set_metabolism(o->player, o->f + 0.5f);
    break;
  case OP_IS_SPOILED:
    out->ret = side == 0 ? c_ref_food_is_spoiled(o->id, o->now)
                         : food_is_spoiled(o->id, o->now);
    break;
  case OP_NUT_LEVEL:
    out->f[0] = side == 0 ? c_ref_food_get_nutrition_level(o->player, o->a % 8)
                          : food_get_nutrition_level(o->player, o->a % 8);
    break;
  case OP_NUT_STATUS: {
    bool hungry = false, thirsty = false, overfed = false;
    float health = 0.0f, stamina = 0.0f;
    if (side == 0)
      c_ref_food_get_nutrition_status(o->player, &hungry, &thirsty, &overfed,
                                      &health, &stamina);
    else
      food_get_nutrition_status(o->player, &hungry, &thirsty, &overfed, &health,
                                &stamina);
    out->b[0] = hungry;
    out->b[1] = thirsty;
    out->b[2] = overfed;
    out->f[0] = health;
    out->f[1] = stamina;
    break;
  }
  case OP_GET_ITEM: {
    const food_item_t *f = side == 0 ? c_ref_food_get_item(o->id)
                                     : food_get_item(o->id);
    out->null_ptr = f == NULL;
    if (f)
      out->hash = hash_food(0, f);
    break;
  }
  case OP_GET_ALL: {
    const food_item_t *items = NULL;
    uint32_t count = 0;
    if (side == 0)
      c_ref_food_get_all_items(&items, &count);
    else
      food_get_all_items(&items, &count);
    out->num = count;
    out->null_ptr = items == NULL;
    for (uint32_t i = 0; items && i < count; i++)
      out->hash = hash_food(out->hash, &items[i]);
    break;
  }
  case OP_KIND_COUNT:
    break;
  }
}

static void compare_out(const Out *a, const Out *b, OpKind kind) {
  switch (kind) {
  case OP_INIT:
  case OP_SHUTDOWN:
  case OP_ADD_NUTRIENT:
  case OP_SET_PREP:
  case OP_SET_BUFF:
  case OP_CONSUME:
  case OP_COOK:
  case OP_SET_COOK_RESULT:
  case OP_SET_COOK_RECIPE:
  case OP_IS_SPOILED:
    check(a->ret == b->ret, "bool return value");
    break;
  case OP_ADD_ITEM:
    check(a->num == b->num, "food id return value");
    break;
  case OP_NUT_LEVEL:
    check(memcmp(&a->f[0], &b->f[0], sizeof(float)) == 0,
          "nutrition level value");
    break;
  case OP_NUT_STATUS:
    check(a->b[0] == b->b[0] && a->b[1] == b->b[1] && a->b[2] == b->b[2],
          "nutrition status flags");
    check(memcmp(&a->f[0], &b->f[0], sizeof(float)) == 0, "health bonus");
    check(memcmp(&a->f[1], &b->f[1], sizeof(float)) == 0, "stamina bonus");
    break;
  case OP_GET_ITEM:
    check(a->null_ptr == b->null_ptr, "food lookup NULL in the same case");
    check(a->hash == b->hash, "food item contents");
    break;
  case OP_GET_ALL:
    check(a->num == b->num, "food item count");
    check(a->null_ptr == b->null_ptr, "food list NULL in the same case");
    check(a->hash == b->hash, "food list contents");
    break;
  case OP_REG_FURNACE:
  case OP_UPDATE_PLAYER:
  case OP_ACTIVITY:
  case OP_METABOLISM:
  case OP_KIND_COUNT:
    break;
  }
}

/* Brings every Rust table and the C food state to empty. */
static void reset_state(void) {
  c_ref_food_system_shutdown();
  food_system_shutdown();
  item_database_shutdown();
  crafting_shutdown();
}

/* One phase of a seed: runs the ops on one side and records what it saw. */
typedef struct {
  Out out;
  uint64_t logs;
  uint64_t log_hash;
} StepRecord;

#define MAX_STEPS 1500
static Op g_ops[MAX_STEPS];
static StepRecord g_c[MAX_STEPS], g_r[MAX_STEPS];

static void run_phase(int side, uint32_t seed, uint32_t steps, StepRecord *rec) {
  reset_state();
  for (g_step = 0; g_step < steps; g_step++) {
    memset(&g_rec, 0, sizeof g_rec);
    g_now = g_ops[g_step].now;
    srand(seed * 7919u + g_step);
    apply(side, &g_ops[g_step], &rec[g_step].out);
    rec[g_step].logs = g_rec.logs;
    rec[g_step].log_hash = g_rec.log_hash;
  }
  reset_state();
}

static void run_seed(uint32_t seed, uint32_t steps) {
  g_seed = seed;
  g_rng = (uint64_t)seed * 2654435761u + 1;
  for (uint32_t s = 0; s < steps; s++)
    g_ops[s] = gen_op();

  run_phase(0, seed, steps, g_c);
  run_phase(1, seed, steps, g_r);

  for (g_step = 0; g_step < steps; g_step++) {
    g_op = op_name(g_ops[g_step].kind);
    compare_out(&g_c[g_step].out, &g_r[g_step].out, g_ops[g_step].kind);
    check(g_c[g_step].logs == g_r[g_step].logs, "log line count");
    check(g_c[g_step].log_hash == g_r[g_step].log_hash, "log text");
  }
}

int main(void) {
  const uint32_t seeds = 60;
  const uint32_t steps = 1500;
  for (uint32_t seed = 1; seed <= seeds; seed++)
    run_seed(seed, steps);

  printf("food parity: %lu checks, %lu mismatches (%u seeds x %u steps)\n",
         g_checks, g_fail, seeds, steps);
  if (PARITY_REPORT_ONLY)
    return 0;
  return g_fail == 0 ? 0 : 1;
}
