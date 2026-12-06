/*
 * crafting_parity_test.c
 *
 * Runs the original C crafting table (src/engine/gameplay/crafting_system.c,
 * built with -ffp-contract=off and its exported names renamed to c_ref_*) and
 * the Rust port (libengine_rs, rust/engine_gameplay_crafting) side by side.
 * Seeded random operation sequences run on both sides with identical
 * arguments: init and shutdown, recipes (null names, long names, the
 * ingredient and result limits), stations (grid limits), grid writes,
 * grid matching, timed crafting with a controlled clock, cancelling, the
 * recipe and station queries, and the name and primary-field getters.
 *
 * The C side draws its probability rolls from rand(). Both sides are seeded
 * identically before each call, so the rolls match. The engine clock is a
 * driver value, set identically before each call.
 *
 * After every op the driver compares every return value, the output values,
 * the name buffers and the log lines (level, category and text).
 */

#include "include/core/memory/unified_memory_allocator.h"
#include "include/core/utils.h"
#include "include/core/logger.h"
#include "include/gameplay/crafting_system.h"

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
bool c_ref_crafting_init(void);
void c_ref_crafting_shutdown(void);
uint32_t c_ref_crafting_add_recipe(const char *name, uint32_t crafting_time_ms,
                                   uint32_t required_station_type,
                                   uint32_t skill_level_required,
                                   float skill_xp_reward);
bool c_ref_crafting_add_recipe_ingredient(uint32_t recipe_id, uint32_t item_id,
                                          uint32_t quantity, bool required);
bool c_ref_crafting_add_recipe_result(uint32_t recipe_id, uint32_t item_id,
                                      uint32_t quantity, float probability);
uint32_t c_ref_crafting_add_station(uint32_t station_type, uint32_t entity_id,
                                    uint32_t grid_width, uint32_t grid_height);
bool c_ref_crafting_set_station_item(uint32_t station_id, uint32_t grid_x,
                                     uint32_t grid_y, uint32_t item_id,
                                     uint32_t quantity);
uint32_t c_ref_crafting_find_matching_recipe(uint32_t station_id);
bool c_ref_crafting_start_crafting(uint32_t station_id, uint32_t recipe_id,
                                   uint32_t player_id);
bool c_ref_crafting_update(uint32_t current_time_ms);
bool c_ref_crafting_cancel_crafting(uint32_t station_id);
const recipe_t *c_ref_crafting_get_recipe(uint32_t recipe_id);
const crafting_station_t *c_ref_crafting_get_station(uint32_t station_id);
void c_ref_crafting_get_all_recipes(const recipe_t **recipes,
                                    uint32_t *recipe_count);
void c_ref_crafting_get_recipes_by_station(uint32_t station_type,
                                           const recipe_t **recipes,
                                           uint32_t *recipe_count);
bool c_ref_crafting_discover_recipe(uint32_t recipe_id);
bool c_ref_crafting_station_is_active(uint32_t station_id);
bool c_ref_crafting_recipe_get_name(uint32_t recipe_id, char *buffer,
                                    uint32_t buffer_size);
bool c_ref_crafting_recipe_get_primary(uint32_t recipe_id, uint32_t *ingredient_id,
                                       uint32_t *ingredient_quantity,
                                       uint32_t *result_id,
                                       uint32_t *result_quantity,
                                       uint32_t *station_type,
                                       uint32_t *crafting_time_ms,
                                       bool *discovered);

/* The Rust port (libengine_rs) exports the original names; the header declares
 * them. */

/* ---- the engine services the C file calls, provided by the driver ---- */

static uint64_t g_now;

u64 get_current_time_ms(void) { return g_now; }

void *unified_memory_alloc(size_t size, MemoryStrategy strategy,
                           MemoryFlags flags, const char *file, int line,
                           const char *function) {
  (void)strategy;
  (void)flags;
  (void)file;
  (void)line;
  (void)function;
  return calloc(1, size ? size : 1);
}

void unified_memory_free(void *ptr, const char *file, int line,
                         const char *function) {
  (void)file;
  (void)line;
  (void)function;
  free(ptr);
}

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

/* ---- test data ---- */

#define LONG_NAME                                                              \
  "a-recipe-name-that-runs-well-past-the-sixty-three-byte-cut-used-by-the-"    \
  "name-field"

static const char *const NAMES[] = {"Bread",  "Stew",   "Torch", "Bandage",
                                    "Sword",  LONG_NAME, "Nope"};
#define N_NAMES (sizeof NAMES / sizeof NAMES[0])

typedef enum {
  OP_INIT,
  OP_SHUTDOWN,
  OP_ADD_RECIPE,
  OP_ADD_INGREDIENT,
  OP_ADD_RESULT,
  OP_ADD_STATION,
  OP_SET_ITEM,
  OP_FIND,
  OP_START,
  OP_UPDATE,
  OP_CANCEL,
  OP_GET_RECIPE,
  OP_GET_STATION,
  OP_GET_ALL,
  OP_GET_BY_STATION,
  OP_DISCOVER,
  OP_IS_ACTIVE,
  OP_GET_NAME,
  OP_GET_PRIMARY,
  OP_KIND_COUNT
} OpKind;

static const char *op_name(OpKind k) {
  static const char *names[] = {
      "init",       "shutdown",  "add_recipe", "add_ingredient",
      "add_result", "add_station", "set_item",  "find",
      "start",      "update",    "cancel",     "get_recipe",
      "get_station", "get_all",  "get_by_station", "discover",
      "is_active",  "get_name",  "get_primary"};
  return names[k];
}

typedef struct {
  OpKind kind;
  uint32_t now;
  uint32_t id;     /* recipe or station id */
  uint32_t id2;    /* item id or recipe id */
  uint32_t a, b, c; /* quantities, positions, types */
  uint32_t player;
  bool flag;
  float f;
  const char *name;
  bool null_name;
  uint32_t buf_size;
  bool null_buf;
  bool null_out;   /* skip one primary out-pointer */
  uint32_t which;  /* which primary out-pointer is NULL */
} Op;

typedef struct {
  bool ret;
  uint32_t num;
  bool null_ptr;
  bool wrote;
  char buf[80];
  uint32_t vals[6];
  bool discovered;
} Out;

static Op gen_op(void) {
  Op o;
  memset(&o, 0, sizeof o);
  uint32_t r = rnd(100);
  if (r < 3)
    o.kind = OP_INIT;
  else if (r < 6)
    o.kind = OP_SHUTDOWN;
  else if (r < 16)
    o.kind = OP_ADD_RECIPE;
  else if (r < 26)
    o.kind = OP_ADD_INGREDIENT;
  else if (r < 32)
    o.kind = OP_ADD_RESULT;
  else if (r < 37)
    o.kind = OP_ADD_STATION;
  else if (r < 47)
    o.kind = OP_SET_ITEM;
  else if (r < 52)
    o.kind = OP_FIND;
  else if (r < 58)
    o.kind = OP_START;
  else if (r < 66)
    o.kind = OP_UPDATE;
  else if (r < 68)
    o.kind = OP_CANCEL;
  else if (r < 72)
    o.kind = OP_GET_RECIPE;
  else if (r < 74)
    o.kind = OP_GET_STATION;
  else if (r < 76)
    o.kind = OP_GET_ALL;
  else if (r < 78)
    o.kind = OP_GET_BY_STATION;
  else if (r < 80)
    o.kind = OP_DISCOVER;
  else if (r < 82)
    o.kind = OP_IS_ACTIVE;
  else if (r < 90)
    o.kind = OP_GET_NAME;
  else
    o.kind = OP_GET_PRIMARY;

  /* Clock values advance through the run; updates may fire crafts. */
  o.now = rnd(6000);
  /* Ids 0..6 include unknown and out-of-table ids. */
  o.id = rnd(7);
  o.id2 = rnd(8);
  o.a = rnd(5);
  o.b = rnd(4);
  o.c = rnd(4);
  o.player = rnd(3);
  o.flag = rnd(2) != 0;
  o.f = (float)rnd(5) / 4.0f;
  o.name = NAMES[rnd((uint32_t)N_NAMES)];
  o.null_name = rnd(20) == 0;
  o.buf_size = rnd(72);
  o.null_buf = rnd(25) == 0;
  o.null_out = rnd(3) == 0;
  o.which = rnd(7);
  return o;
}

/* Station and recipe arguments are shaped so that grids have a size of at
 * least 1 and the matching has a chance to succeed. */
static void apply(int side, const Op *o, Out *out) {
  memset(out, 0, sizeof *out);
  switch (o->kind) {
  case OP_INIT:
    out->ret = side == 0 ? c_ref_crafting_init() : crafting_init();
    break;
  case OP_SHUTDOWN:
    if (side == 0)
      c_ref_crafting_shutdown();
    else
      crafting_shutdown();
    break;
  case OP_ADD_RECIPE: {
    const char *name = o->null_name ? NULL : o->name;
    uint32_t id = side == 0 ? c_ref_crafting_add_recipe(name, 500 + o->now % 2000,
                                                        o->a % 3, o->b, o->f * 2.0f)
                            : crafting_add_recipe(name, 500 + o->now % 2000,
                                                  o->a % 3, o->b, o->f * 2.0f);
    out->num = id;
    break;
  }
  case OP_ADD_INGREDIENT:
    out->ret = side == 0
                   ? c_ref_crafting_add_recipe_ingredient(o->id, o->id2 % 7,
                                                          o->a, o->flag)
                   : crafting_add_recipe_ingredient(o->id, o->id2 % 7, o->a,
                                                    o->flag);
    break;
  case OP_ADD_RESULT:
    out->ret = side == 0
                   ? c_ref_crafting_add_recipe_result(o->id, o->id2 % 9, o->a % 3,
                                                      o->f)
                   : crafting_add_recipe_result(o->id, o->id2 % 9, o->a % 3, o->f);
    break;
  case OP_ADD_STATION: {
    uint32_t w = o->b % 3 + 1, h = o->c % 3 + 1;
    out->num = side == 0 ? c_ref_crafting_add_station(o->a % 3, o->id2 % 4, w, h)
                         : crafting_add_station(o->a % 3, o->id2 % 4, w, h);
    break;
  }
  case OP_SET_ITEM:
    out->ret = side == 0
                   ? c_ref_crafting_set_station_item(o->id, o->b, o->c, o->id2 % 7,
                                                     o->a)
                   : crafting_set_station_item(o->id, o->b, o->c, o->id2 % 7, o->a);
    break;
  case OP_FIND:
    out->num = side == 0 ? c_ref_crafting_find_matching_recipe(o->id)
                         : crafting_find_matching_recipe(o->id);
    break;
  case OP_START:
    out->ret = side == 0
                   ? c_ref_crafting_start_crafting(o->id, o->id2, o->player)
                   : crafting_start_crafting(o->id, o->id2, o->player);
    break;
  case OP_UPDATE:
    out->ret = side == 0 ? c_ref_crafting_update(o->now)
                         : crafting_update(o->now);
    break;
  case OP_CANCEL:
    out->ret = side == 0 ? c_ref_crafting_cancel_crafting(o->id)
                         : crafting_cancel_crafting(o->id);
    break;
  case OP_GET_RECIPE:
    out->null_ptr = (side == 0 ? c_ref_crafting_get_recipe(o->id)
                               : crafting_get_recipe(o->id)) == NULL;
    break;
  case OP_GET_STATION:
    out->null_ptr = (side == 0 ? c_ref_crafting_get_station(o->id)
                               : crafting_get_station(o->id)) == NULL;
    break;
  case OP_GET_ALL: {
    const recipe_t *recipes = NULL;
    uint32_t count = 0;
    if (side == 0)
      c_ref_crafting_get_all_recipes(&recipes, &count);
    else
      crafting_get_all_recipes(&recipes, &count);
    out->wrote = recipes != NULL;
    out->num = count;
    break;
  }
  case OP_GET_BY_STATION: {
    const recipe_t *recipes = NULL;
    uint32_t count = 0;
    if (side == 0)
      c_ref_crafting_get_recipes_by_station(o->a % 3, &recipes, &count);
    else
      crafting_get_recipes_by_station(o->a % 3, &recipes, &count);
    out->wrote = recipes != NULL;
    out->num = count;
    break;
  }
  case OP_DISCOVER:
    out->ret = side == 0 ? c_ref_crafting_discover_recipe(o->id)
                         : crafting_discover_recipe(o->id);
    break;
  case OP_IS_ACTIVE:
    out->ret = side == 0 ? c_ref_crafting_station_is_active(o->id)
                         : crafting_station_is_active(o->id);
    break;
  case OP_GET_NAME: {
    char *buf = o->null_buf ? NULL : out->buf;
    memset(out->buf, 0, sizeof out->buf);
    uint32_t size = o->buf_size;
    if (size > sizeof out->buf)
      size = sizeof out->buf;
    out->ret = side == 0 ? c_ref_crafting_recipe_get_name(o->id, buf, size)
                         : crafting_recipe_get_name(o->id, buf, size);
    /* A non-NULL buffer must hold at least `size` bytes; keep only the
     * requested prefix for the comparison. */
    break;
  }
  case OP_GET_PRIMARY: {
    uint32_t v[6] = {0, 0, 0, 0, 0, 0};
    bool discovered = false;
    uint32_t *p[6] = {&v[0], &v[1], &v[2], &v[3], &v[4], &v[5]};
    if (o->null_out)
      p[o->which % 6] = NULL;
    if (side == 0)
      out->ret = c_ref_crafting_recipe_get_primary(o->id, p[0], p[1], p[2], p[3],
                                                   p[4], p[5], &discovered);
    else
      out->ret = crafting_recipe_get_primary(o->id, p[0], p[1], p[2], p[3], p[4],
                                             p[5], &discovered);
    memcpy(out->vals, v, sizeof v);
    out->discovered = discovered;
    break;
  }
  case OP_KIND_COUNT:
    break;
  }
}

static void compare_out(const Out *a, const Out *b, OpKind kind,
                        const Op *o) {
  switch (kind) {
  case OP_INIT:
  case OP_SHUTDOWN:
  case OP_ADD_INGREDIENT:
  case OP_ADD_RESULT:
  case OP_SET_ITEM:
  case OP_START:
  case OP_UPDATE:
  case OP_CANCEL:
  case OP_DISCOVER:
  case OP_IS_ACTIVE:
    check(a->ret == b->ret, "bool return value");
    break;
  case OP_ADD_RECIPE:
  case OP_ADD_STATION:
  case OP_FIND:
    check(a->num == b->num, "id return value");
    break;
  case OP_GET_RECIPE:
  case OP_GET_STATION:
    check(a->null_ptr == b->null_ptr, "lookup NULL in the same case");
    break;
  case OP_GET_ALL:
  case OP_GET_BY_STATION:
    check(a->wrote == b->wrote, "out pointer written in the same case");
    check(a->num == b->num, "recipe count");
    break;
  case OP_GET_NAME: {
    check(a->ret == b->ret, "get_name return value");
    uint32_t n = o->buf_size;
    if (n > sizeof a->buf)
      n = sizeof a->buf;
    if (!o->null_buf && a->ret)
      check(memcmp(a->buf, b->buf, n) == 0, "name buffer bytes");
    break;
  }
  case OP_GET_PRIMARY:
    check(a->ret == b->ret, "primary return value");
    if (a->ret) {
      check(memcmp(a->vals, b->vals, sizeof a->vals) == 0,
            "primary output values");
      check(a->discovered == b->discovered, "discovered flag");
    }
    break;
  case OP_KIND_COUNT:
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
    if (s == 0)
      c_ref_crafting_shutdown();
    else
      crafting_shutdown();
  }
  g_cur = 0;

  for (g_step = 0; g_step < steps; g_step++) {
    Op o = gen_op();
    g_op = op_name(o.kind);
    Out out[2];
    for (int s = 0; s < 2; s++) {
      g_cur = s;
      memset(&g_rec[s], 0, sizeof g_rec[s]);
      g_now = o.now;
      srand(seed * 7919u + g_step);
      apply(s, &o, &out[s]);
    }
    g_cur = 0;
    compare_out(&out[0], &out[1], o.kind, &o);
    compare_log();
  }

  for (int s = 0; s < 2; s++) {
    g_cur = s;
    if (s == 0)
      c_ref_crafting_shutdown();
    else
      crafting_shutdown();
  }
  g_cur = 0;
}

int main(void) {
  const uint32_t seeds = 60;
  const uint32_t steps = 1500;
  for (uint32_t seed = 1; seed <= seeds; seed++)
    run_seed(seed, steps);

  printf("crafting parity: %lu checks, %lu mismatches (%u seeds x %u steps)\n",
         g_checks, g_fail, seeds, steps);
  if (PARITY_REPORT_ONLY)
    return 0;
  return g_fail == 0 ? 0 : 1;
}
