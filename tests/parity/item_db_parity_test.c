/*
 * item_db_parity_test.c
 *
 * Runs the original C item registry (src/engine/gameplay/inventory/item_db.c,
 * built with -ffp-contract=off and its exported names renamed to c_ref_*) and
 * the Rust port (libengine_rs, rust/engine_gameplay_item) side by side. Seeded
 * random operation sequences run on both sides with identical arguments:
 * init and shutdown (including a full table and a double init), registration
 * (duplicate ids, full tables, long names), lookups by id and name, stack and
 * value queries, the items-by-type and items-by-rarity scans, stack creation,
 * stack cloning, and the load and defaults stubs.
 *
 * After every op the driver compares every return value, the template bytes
 * returned by lookups, the stack fields, and the log lines (level, category
 * and text).
 */

#include "include/core/logger.h"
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
bool c_ref_item_database_init(u32 max_items);
void c_ref_item_database_shutdown(void);
bool c_ref_item_database_register(const Item *item);
bool c_ref_item_database_load_from_json(const char *filepath);
const Item *c_ref_item_database_get(u32 item_id);
const Item *c_ref_item_database_get_by_name(const char *name);
u32 c_ref_item_database_get_max_stack(u32 item_id);
f32 c_ref_item_database_get_weight(u32 item_id);
u32 c_ref_item_database_get_value(u32 item_id);
u32 c_ref_item_database_get_items_by_type(ItemType type,
                                          const Item **out_items,
                                          u32 max_items);
u32 c_ref_item_database_get_items_by_rarity(ItemRarity rarity,
                                            const Item **out_items,
                                            u32 max_items);
u32 c_ref_item_database_get_count(void);
bool c_ref_item_database_exists(u32 item_id);
ItemStack c_ref_item_create_stack(u32 item_id, u32 quantity);
ItemStack c_ref_item_create_stack_by_name(const char *name, u32 quantity);
ItemStack c_ref_item_stack_clone(const ItemStack *stack);
void c_ref_item_database_register_defaults(void);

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

/* ---- test data ---- */

#define LONG_A                                                                 \
  "a-template-name-that-runs-well-past-the-sixty-three-byte-cut-used-by-the-"  \
  "name-index-alpha"
#define LONG_B                                                                 \
  "a-template-name-that-runs-well-past-the-sixty-three-byte-cut-used-by-the-"  \
  "name-index-beta"

static const char *const NAMES[] = {"Sword", "Potion", "Axe",   "Shield",
                                    "Elixir", "Rune",   "Gem",   LONG_A,
                                    LONG_B,   "Nope"};
#define N_NAMES (sizeof NAMES / sizeof NAMES[0])

static const char *const DESCRIPTIONS[] = {"sharp", "heals", NULL};

typedef enum {
  OP_INIT,
  OP_SHUTDOWN,
  OP_REGISTER,
  OP_LOAD_JSON,
  OP_GET,
  OP_GET_BY_NAME,
  OP_MAX_STACK,
  OP_WEIGHT,
  OP_VALUE,
  OP_BY_TYPE,
  OP_BY_RARITY,
  OP_COUNT,
  OP_EXISTS,
  OP_CREATE,
  OP_CREATE_BY_NAME,
  OP_CLONE,
  OP_REGISTER_DEFAULTS,
  OP_KIND_COUNT
} OpKind;

static const char *op_name(OpKind k) {
  static const char *names[] = {
      "init",     "shutdown", "register", "load_json", "get",
      "get_by_name", "max_stack", "weight", "value",   "by_type",
      "by_rarity", "count",   "exists",   "create",    "create_by_name",
      "clone",    "register_defaults"};
  return names[k];
}

typedef struct {
  OpKind kind;
  u32 max_items;
  Item item;
  u32 id;
  const char *name;
  const char *path;
  u32 item_type;
  u32 rarity;
  u32 quantity;
  bool out_null;
  u32 out_max;
  ItemStack stack;
} Op;

typedef struct {
  bool ret;
  u32 num;
  f32 flt;
  bool null_ptr;
  Item item;
  u32 n_items;
  Item items[4];
  ItemStack stack;
  bool stack_item_null;
} Out;

static Op gen_op(void) {
  Op o;
  memset(&o, 0, sizeof o);
  uint32_t r = rnd(100);
  if (r < 3)
    o.kind = OP_INIT;
  else if (r < 6)
    o.kind = OP_SHUTDOWN;
  else if (r < 26)
    o.kind = OP_REGISTER;
  else if (r < 28)
    o.kind = OP_LOAD_JSON;
  else if (r < 36)
    o.kind = OP_GET;
  else if (r < 44)
    o.kind = OP_GET_BY_NAME;
  else if (r < 50)
    o.kind = OP_MAX_STACK;
  else if (r < 54)
    o.kind = OP_WEIGHT;
  else if (r < 58)
    o.kind = OP_VALUE;
  else if (r < 64)
    o.kind = OP_BY_TYPE;
  else if (r < 68)
    o.kind = OP_BY_RARITY;
  else if (r < 71)
    o.kind = OP_COUNT;
  else if (r < 75)
    o.kind = OP_EXISTS;
  else if (r < 82)
    o.kind = OP_CREATE;
  else if (r < 88)
    o.kind = OP_CREATE_BY_NAME;
  else if (r < 93)
    o.kind = OP_CLONE;
  else
    o.kind = OP_REGISTER_DEFAULTS;

  /* Capacity 0 means the default; small values reach the full table. */
  o.max_items = rnd(6);

  /* Ids 0..8 include 0, unknown ids and duplicates. */
  o.id = rnd(9);

  /* Registered names never NULL: the C name index would crash on NULL. */
  o.name = NAMES[rnd((uint32_t)N_NAMES)];
  o.path = rnd(4) == 0 ? NULL : "items.json";

  memset(&o.item, 0, sizeof o.item);
  o.item.id = rnd(9);
  o.item.name = NAMES[rnd((uint32_t)N_NAMES)];
  o.item.description = DESCRIPTIONS[rnd(3)];
  o.item.icon_path = rnd(2) ? NULL : "icon.png";
  o.item.item_type = rnd(8);
  o.item.rarity = rnd(6);
  o.item.flags = rnd(256);
  o.item.max_stack_size = rnd(6);
  o.item.weight = (f32)rnd(40) / 4.0f;
  o.item.sell_value = rnd(500);
  o.item.max_durability = rnd(100);
  o.item.data.weapon.damage = (f32)rnd(50) / 2.0f;
  o.item.data.weapon.attack_speed = (f32)rnd(8) / 2.0f;
  o.item.data.weapon.durability = rnd(100);

  o.item_type = rnd(8);
  o.rarity = rnd(6);
  o.quantity = rnd(4);
  o.out_null = rnd(4) == 0;
  o.out_max = rnd(5);

  memset(&o.stack, 0, sizeof o.stack);
  o.stack.item_id = rnd(9);
  o.stack.quantity = rnd(5);
  o.stack.max_quantity = rnd(20);
  o.stack.durability = rnd(40);
  o.stack.instance_id = rnd(9);
  o.stack.is_equipped = rnd(2) != 0;
  return o;
}

/* ---- running an op on one side ---- */

static void snap(Out *out, const Item *p) {
  out->null_ptr = p == NULL;
  if (p)
    out->item = *p;
}

static void apply(int side, const Op *o, Out *out) {
  memset(out, 0, sizeof *out);
  switch (o->kind) {
  case OP_INIT:
    out->ret = side == 0 ? c_ref_item_database_init(o->max_items)
                         : item_database_init(o->max_items);
    break;
  case OP_SHUTDOWN:
    if (side == 0)
      c_ref_item_database_shutdown();
    else
      item_database_shutdown();
    break;
  case OP_REGISTER:
    out->ret = side == 0 ? c_ref_item_database_register(&o->item)
                         : item_database_register(&o->item);
    break;
  case OP_LOAD_JSON:
    out->ret = side == 0 ? c_ref_item_database_load_from_json(o->path)
                         : item_database_load_from_json(o->path);
    break;
  case OP_GET:
    snap(out, side == 0 ? c_ref_item_database_get(o->id)
                        : item_database_get(o->id));
    break;
  case OP_GET_BY_NAME:
    snap(out, side == 0 ? c_ref_item_database_get_by_name(o->name)
                        : item_database_get_by_name(o->name));
    break;
  case OP_MAX_STACK:
    out->num = side == 0 ? c_ref_item_database_get_max_stack(o->id)
                         : item_database_get_max_stack(o->id);
    break;
  case OP_WEIGHT:
    out->flt = side == 0 ? c_ref_item_database_get_weight(o->id)
                         : item_database_get_weight(o->id);
    break;
  case OP_VALUE:
    out->num = side == 0 ? c_ref_item_database_get_value(o->id)
                         : item_database_get_value(o->id);
    break;
  case OP_BY_TYPE:
  case OP_BY_RARITY: {
    const Item *ptrs[4] = {NULL, NULL, NULL, NULL};
    const Item **arr = o->out_null ? NULL : ptrs;
    if (o->kind == OP_BY_TYPE) {
      out->n_items = side == 0 ? c_ref_item_database_get_items_by_type(
                                     (ItemType)o->item_type, arr, o->out_max)
                               : item_database_get_items_by_type(
                                     (ItemType)o->item_type, arr, o->out_max);
    } else {
      out->n_items = side == 0 ? c_ref_item_database_get_items_by_rarity(
                                     (ItemRarity)o->rarity, arr, o->out_max)
                               : item_database_get_items_by_rarity(
                                     (ItemRarity)o->rarity, arr, o->out_max);
    }
    if (arr) {
      for (u32 i = 0; i < o->out_max && i < 4 && i < out->n_items; i++) {
        if (ptrs[i])
          out->items[i] = *ptrs[i];
      }
    }
    break;
  }
  case OP_COUNT:
    out->num = side == 0 ? c_ref_item_database_get_count()
                         : item_database_get_count();
    break;
  case OP_EXISTS:
    out->ret = side == 0 ? c_ref_item_database_exists(o->id)
                         : item_database_exists(o->id);
    break;
  case OP_CREATE:
    out->stack = side == 0 ? c_ref_item_create_stack(o->id, o->quantity)
                           : item_create_stack(o->id, o->quantity);
    out->stack_item_null = out->stack.item == NULL;
    break;
  case OP_CREATE_BY_NAME:
    out->stack = side == 0
                     ? c_ref_item_create_stack_by_name(o->name, o->quantity)
                     : item_create_stack_by_name(o->name, o->quantity);
    out->stack_item_null = out->stack.item == NULL;
    break;
  case OP_CLONE:
    out->stack = side == 0 ? c_ref_item_stack_clone(&o->stack)
                           : item_stack_clone(&o->stack);
    out->stack_item_null = out->stack.item == NULL;
    break;
  case OP_REGISTER_DEFAULTS:
    if (side == 0)
      c_ref_item_database_register_defaults();
    else
      item_database_register_defaults();
    break;
  case OP_KIND_COUNT:
    break;
  }
}

/* ---- comparing the two sides ---- */

static bool str_eq(const char *a, const char *b) {
  if (!a || !b)
    return a == b;
  return strcmp(a, b) == 0;
}

static bool item_same(const Item *a, const Item *b) {
  return a->id == b->id && str_eq(a->name, b->name) &&
         str_eq(a->description, b->description) &&
         str_eq(a->icon_path, b->icon_path) && a->item_type == b->item_type &&
         a->rarity == b->rarity && a->flags == b->flags &&
         a->max_stack_size == b->max_stack_size &&
         memcmp(&a->weight, &b->weight, sizeof a->weight) == 0 &&
         a->sell_value == b->sell_value &&
         a->max_durability == b->max_durability &&
         memcmp(&a->data, &b->data, sizeof a->data) == 0;
}

static bool stack_same(const ItemStack *a, const ItemStack *b) {
  return a->item_id == b->item_id && a->quantity == b->quantity &&
         a->max_quantity == b->max_quantity && a->durability == b->durability &&
         a->instance_id == b->instance_id && a->is_equipped == b->is_equipped;
}

static void compare_out(const Out *a, const Out *b, OpKind kind) {
  switch (kind) {
  case OP_INIT:
  case OP_REGISTER:
  case OP_LOAD_JSON:
  case OP_EXISTS:
    check(a->ret == b->ret, "bool return value");
    break;
  case OP_SHUTDOWN:
  case OP_REGISTER_DEFAULTS:
    break;
  case OP_GET:
  case OP_GET_BY_NAME:
    check(a->null_ptr == b->null_ptr, "lookup NULL in the same case");
    if (!a->null_ptr && !b->null_ptr)
      check(item_same(&a->item, &b->item), "lookup template fields");
    break;
  case OP_MAX_STACK:
  case OP_VALUE:
  case OP_COUNT:
    check(a->num == b->num, "numeric return value");
    break;
  case OP_WEIGHT:
    check(memcmp(&a->flt, &b->flt, sizeof a->flt) == 0, "weight bits");
    break;
  case OP_BY_TYPE:
  case OP_BY_RARITY:
    check(a->n_items == b->n_items, "scan count");
    for (u32 i = 0; i < a->n_items && i < 4; i++)
      check(item_same(&a->items[i], &b->items[i]), "scan result template");
    break;
  case OP_CREATE:
  case OP_CREATE_BY_NAME:
  case OP_CLONE:
    check(stack_same(&a->stack, &b->stack), "stack fields");
    check(a->stack_item_null == b->stack_item_null, "stack item pointer NULL");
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
      c_ref_item_database_shutdown();
    else
      item_database_shutdown();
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
    if (s == 0)
      c_ref_item_database_shutdown();
    else
      item_database_shutdown();
  }
  g_cur = 0;
}

int main(void) {
  const uint32_t seeds = 60;
  const uint32_t steps = 1500;
  for (uint32_t seed = 1; seed <= seeds; seed++)
    run_seed(seed, steps);

  printf("item db parity: %lu checks, %lu mismatches (%u seeds x %u steps)\n",
         g_checks, g_fail, seeds, steps);
  if (PARITY_REPORT_ONLY)
    return 0;
  return g_fail == 0 ? 0 : 1;
}
