/*
 * inventory_parity_test.c
 *
 * Runs the original C inventory (src/engine/gameplay/inventory_system.c, built
 * with -ffp-contract=off and its exported names renamed to c_ref_*) and the
 * Rust port (libengine_rs, rust/engine_gameplay_inventory) side by side.
 *
 * The containers hold no process-wide state. The item database they read is
 * the Rust port on both sides and is only read, so the two sides can run
 * interleaved on their own containers. The driver registers a fixed set of
 * items (stack limits and weights) and uses ids beyond that set too, which
 * read the database defaults.
 *
 * Seeded random operations cover every exported function: add, add to slot,
 * remove, remove by id, swap, transfer, split, queries, sorts, consolidation,
 * clear, container re-creation and the inventory component's gold. After every
 * operation the driver compares the return values, the out-parameters, a hash
 * of each container's observable state and the log lines.
 */

#include "include/core/logger.h"
#include "include/gameplay/inventory/inventory.h"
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
Container *c_ref_container_create(u32 capacity, f32 max_weight);
void c_ref_container_destroy(Container *container);
void c_ref_container_init(Container *container, u32 capacity, f32 max_weight);
void c_ref_container_cleanup(Container *container);
bool c_ref_container_add_item(Container *container, ItemStack item, u32 *out_slot);
bool c_ref_container_add_item_to_slot(Container *container, u32 slot, ItemStack item);
bool c_ref_container_remove_item(Container *container, u32 slot, u32 quantity,
                                 ItemStack *out_item);
bool c_ref_container_remove_item_by_id(Container *container, u32 item_id, u32 quantity);
bool c_ref_container_swap_slots(Container *container, u32 slot_a, u32 slot_b);
bool c_ref_container_transfer(Container *src, u32 src_slot, Container *dest, u32 dest_slot);
bool c_ref_container_split_stack(Container *container, u32 slot, u32 amount,
                                 u32 *out_new_slot);
bool c_ref_container_has_item(const Container *container, u32 item_id, u32 quantity);
u32 c_ref_container_count_item(const Container *container, u32 item_id);
i32 c_ref_container_find_item(const Container *container, u32 item_id);
i32 c_ref_container_find_empty_slot(const Container *container);
i32 c_ref_container_find_stackable_slot(const Container *container, u32 item_id);
bool c_ref_container_is_full(const Container *container);
bool c_ref_container_is_empty(const Container *container);
u32 c_ref_container_get_used_slots(const Container *container);
f32 c_ref_container_get_weight(const Container *container);
void c_ref_container_sort_by_type(Container *container);
void c_ref_container_sort_by_rarity(Container *container);
void c_ref_container_sort_by_value(Container *container);
void c_ref_container_consolidate_stacks(Container *container);
void c_ref_container_clear(Container *container);
InventoryComponent c_ref_inventory_component_create(u32 main_capacity, u32 quickslot_count);
void c_ref_inventory_component_destroy(InventoryComponent *inventory);
Container *c_ref_inventory_get_main(InventoryComponent *inventory);
Container *c_ref_inventory_get_quickslots(InventoryComponent *inventory);
void c_ref_inventory_add_gold(InventoryComponent *inventory, u32 amount);
bool c_ref_inventory_remove_gold(InventoryComponent *inventory, u32 amount);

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

/* ---- the content: a fixed item set, plus ids that are not in it ---- */

static void register_items(void) {
  static const struct {
    u32 id;
    u32 max_stack;
    f32 weight;
  } items[] = {
      {1, 5, 0.5f}, {2, 1, 2.0f}, {3, 20, 0.25f}, {4, 99, 0.1f}, {5, 10, 1.5f}, {6, 3, 0.0f},
  };
  for (size_t i = 0; i < sizeof items / sizeof items[0]; i++) {
    Item item;
    memset(&item, 0, sizeof item);
    item.id = items[i].id;
    item.name = "parity item";
    item.description = "";
    item.icon_path = "";
    item.max_stack_size = items[i].max_stack;
    item.weight = items[i].weight;
    item.sell_value = 1;
    item_database_register(&item);
  }
}

/* ---- per-side state ---- */

typedef struct {
  Container *a;
  Container *b;
  InventoryComponent comp;
} Side;

static Side g_side[2];

/* ---- operations ---- */

typedef enum {
  OP_RECREATE_CONTAINER,
  OP_RECREATE_COMPONENT,
  OP_ADD,
  OP_ADD_TO_SLOT,
  OP_REMOVE,
  OP_REMOVE_BY_ID,
  OP_SWAP,
  OP_TRANSFER,
  OP_SPLIT,
  OP_HAS,
  OP_COUNT,
  OP_FIND,
  OP_FIND_EMPTY,
  OP_FIND_STACKABLE,
  OP_QUERY_STATE,
  OP_WEIGHT,
  OP_SORT,
  OP_CONSOLIDATE,
  OP_CLEAR,
  OP_GOLD,
  OP_KIND_COUNT
} OpKind;

static const char *op_name(OpKind k) {
  static const char *names[] = {
      "recreate_container", "recreate_component", "add",        "add_to_slot",
      "remove",            "remove_by_id",        "swap",       "transfer",
      "split",             "has",                 "count",      "find",
      "find_empty",        "find_stackable",      "query_state", "weight",
      "sort",              "consolidate",         "clear",      "gold"};
  return names[k];
}

typedef struct {
  OpKind kind;
  uint32_t which; /* 0 = container a, 1 = container b */
  uint32_t s1, s2;
  uint32_t id, qty;
  uint32_t sort_kind;
  bool add_gold;
} Op;

static Op gen_op(void) {
  Op o;
  memset(&o, 0, sizeof o);
  uint32_t r = rnd(100);
  if (r < 3)
    o.kind = OP_RECREATE_CONTAINER;
  else if (r < 4)
    o.kind = OP_RECREATE_COMPONENT;
  else if (r < 16)
    o.kind = OP_ADD;
  else if (r < 22)
    o.kind = OP_ADD_TO_SLOT;
  else if (r < 30)
    o.kind = OP_REMOVE;
  else if (r < 36)
    o.kind = OP_REMOVE_BY_ID;
  else if (r < 40)
    o.kind = OP_SWAP;
  else if (r < 46)
    o.kind = OP_TRANSFER;
  else if (r < 52)
    o.kind = OP_SPLIT;
  else if (r < 57)
    o.kind = OP_HAS;
  else if (r < 61)
    o.kind = OP_COUNT;
  else if (r < 64)
    o.kind = OP_FIND;
  else if (r < 66)
    o.kind = OP_FIND_EMPTY;
  else if (r < 68)
    o.kind = OP_FIND_STACKABLE;
  else if (r < 72)
    o.kind = OP_QUERY_STATE;
  else if (r < 74)
    o.kind = OP_WEIGHT;
  else if (r < 78)
    o.kind = OP_SORT;
  else if (r < 82)
    o.kind = OP_CONSOLIDATE;
  else if (r < 84)
    o.kind = OP_CLEAR;
  else
    o.kind = OP_GOLD;
  o.which = rnd(2);
  o.s1 = rnd(9);
  o.s2 = rnd(9);
  o.id = rnd(8); /* 0 is invalid and 7 is outside the item set */
  o.qty = 1 + rnd(8);
  o.sort_kind = rnd(3);
  o.add_gold = rnd(2) != 0;
  return o;
}

typedef struct {
  uint64_t iret;
  float fret;
  uint32_t out_slot;
  ItemStack out_item;
} Result;

static void init_result_slot(uint32_t *slot) { *slot = 0xFFFFFFFFu; }

static Container *box_of(Side *s, uint32_t which) { return which ? s->b : s->a; }

/* Runs one operation on one side (0 is the C reference, 1 the Rust port). */
static Result apply(int side, const Op *o) {
  Result r;
  memset(&r, 0, sizeof r);
  Side *s = &g_side[side];
  bool c = side == 0;
  Container *box = box_of(s, o->which);
  Container *other = box_of(s, o->which ^ 1u);
  /* The slot arguments are drawn 0..8, which covers the capacities and one past them. */
  uint32_t cap = box ? box->capacity : 0;
  uint32_t slot1 = cap ? o->s1 % (cap + 2) : o->s1;
  uint32_t slot2 = cap ? o->s2 % (cap + 2) : o->s2;
  ItemStack item = {0};
  item.item_id = o->id;
  item.quantity = o->qty;
  init_result_slot(&r.out_slot);

  switch (o->kind) {
  case OP_RECREATE_CONTAINER: {
    uint32_t capacity = 1 + o->s1 % 6;
    f32 max_weight = (o->s2 % 2) ? 0.0f : 12.5f;
    Container **slot_ptr = o->which ? &s->b : &s->a;
    if (c) {
      c_ref_container_destroy(*slot_ptr);
      *slot_ptr = c_ref_container_create(capacity, max_weight);
    } else {
      container_destroy(*slot_ptr);
      *slot_ptr = container_create(capacity, max_weight);
    }
    break;
  }
  case OP_RECREATE_COMPONENT: {
    uint32_t main_cap = 1 + o->s1 % 5;
    uint32_t quick_cap = 1 + o->s2 % 3;
    if (c) {
      c_ref_inventory_component_destroy(&s->comp);
      s->comp = c_ref_inventory_component_create(main_cap, quick_cap);
    } else {
      inventory_component_destroy(&s->comp);
      s->comp = inventory_component_create(main_cap, quick_cap);
    }
    break;
  }
  case OP_ADD:
    r.iret = c ? c_ref_container_add_item(box, item, &r.out_slot)
               : container_add_item(box, item, &r.out_slot);
    break;
  case OP_ADD_TO_SLOT:
    r.iret = c ? c_ref_container_add_item_to_slot(box, slot1, item)
               : container_add_item_to_slot(box, slot1, item);
    break;
  case OP_REMOVE:
    r.iret = c ? c_ref_container_remove_item(box, slot1, o->qty, &r.out_item)
               : container_remove_item(box, slot1, o->qty, &r.out_item);
    break;
  case OP_REMOVE_BY_ID:
    r.iret = c ? c_ref_container_remove_item_by_id(box, o->id, o->qty)
               : container_remove_item_by_id(box, o->id, o->qty);
    break;
  case OP_SWAP:
    r.iret = c ? c_ref_container_swap_slots(box, slot1, slot2)
               : container_swap_slots(box, slot1, slot2);
    break;
  case OP_TRANSFER:
    r.iret = c ? c_ref_container_transfer(box, slot1, other, slot2)
               : container_transfer(box, slot1, other, slot2);
    break;
  case OP_SPLIT:
    r.iret = c ? c_ref_container_split_stack(box, slot1, o->qty, &r.out_slot)
               : container_split_stack(box, slot1, o->qty, &r.out_slot);
    break;
  case OP_HAS:
    r.iret = c ? c_ref_container_has_item(box, o->id, o->qty)
               : container_has_item(box, o->id, o->qty);
    break;
  case OP_COUNT:
    r.iret = c ? c_ref_container_count_item(box, o->id) : container_count_item(box, o->id);
    break;
  case OP_FIND:
    r.iret = (uint64_t)(int64_t)(c ? c_ref_container_find_item(box, o->id)
                                   : container_find_item(box, o->id));
    break;
  case OP_FIND_EMPTY: {
    i32 empty = c ? c_ref_container_find_empty_slot(box) : container_find_empty_slot(box);
    bool full = c ? c_ref_container_is_full(box) : container_is_full(box);
    r.iret = (uint64_t)(int64_t)empty ^ ((uint64_t)full << 40);
    break;
  }
  case OP_FIND_STACKABLE:
    r.iret = (uint64_t)(int64_t)(c ? c_ref_container_find_stackable_slot(box, o->id)
                                   : container_find_stackable_slot(box, o->id));
    break;
  case OP_QUERY_STATE:
    r.iret = (uint64_t)(c ? c_ref_container_is_empty(box) : container_is_empty(box)) |
             ((uint64_t)(c ? c_ref_container_get_used_slots(box)
                           : container_get_used_slots(box))
              << 8);
    break;
  case OP_WEIGHT:
    r.fret = c ? c_ref_container_get_weight(box) : container_get_weight(box);
    break;
  case OP_SORT:
    if (c) {
      if (o->sort_kind == 0)
        c_ref_container_sort_by_type(box);
      else if (o->sort_kind == 1)
        c_ref_container_sort_by_rarity(box);
      else
        c_ref_container_sort_by_value(box);
    } else {
      if (o->sort_kind == 0)
        container_sort_by_type(box);
      else if (o->sort_kind == 1)
        container_sort_by_rarity(box);
      else
        container_sort_by_value(box);
    }
    break;
  case OP_CONSOLIDATE:
    if (c)
      c_ref_container_consolidate_stacks(box);
    else
      container_consolidate_stacks(box);
    break;
  case OP_CLEAR:
    if (c)
      c_ref_container_clear(box);
    else
      container_clear(box);
    break;
  case OP_GOLD:
    if (o->add_gold) {
      if (c)
        c_ref_inventory_add_gold(&s->comp, o->qty * 7);
      else
        inventory_add_gold(&s->comp, o->qty * 7);
    } else {
      r.iret = c ? c_ref_inventory_remove_gold(&s->comp, o->qty * 5)
                 : inventory_remove_gold(&s->comp, o->qty * 5);
    }
    break;
  case OP_KIND_COUNT:
    break;
  }
  return r;
}

/* Hashes a container's observable state (not its addresses). */
static uint64_t hash_container(uint64_t h, const Container *box) {
  if (!box)
    return fnv(h, "null", 4);
  h = fnv(h, &box->capacity, sizeof box->capacity);
  h = fnv(h, &box->max_weight, sizeof box->max_weight);
  h = fnv(h, &box->current_weight, sizeof box->current_weight);
  uint32_t owner = box->owner.id; /* a bit-field: copy it out before hashing */
  h = fnv(h, &owner, sizeof owner);
  for (uint32_t i = 0; i < box->capacity; i++) {
    const ItemStack *it = &box->slots[i];
    h = fnv(h, &it->item_id, sizeof it->item_id);
    h = fnv(h, &it->quantity, sizeof it->quantity);
    h = fnv(h, &it->max_quantity, sizeof it->max_quantity);
    h = fnv(h, &it->durability, sizeof it->durability);
    h = fnv(h, &it->instance_id, sizeof it->instance_id);
    h = fnv(h, &it->is_equipped, sizeof it->is_equipped);
  }
  return h;
}

static uint64_t snapshot(const Side *s) {
  uint64_t h = 0;
  h = hash_container(h, s->a);
  h = hash_container(h, s->b);
  h = fnv(h, &s->comp.gold, sizeof s->comp.gold);
  h = hash_container(h, s->comp.main_inventory);
  h = hash_container(h, s->comp.quick_slots);
  return h;
}

static void run_seed(uint32_t seed, uint32_t steps) {
  g_seed = seed;
  g_rng = (uint64_t)seed * 2654435761u + 1;
  memset(g_rec, 0, sizeof g_rec);

  for (int side = 0; side < 2; side++) {
    if (side == 0) {
      g_side[0].a = c_ref_container_create(4, 12.5f);
      g_side[0].b = c_ref_container_create(3, 0.0f);
      g_side[0].comp = c_ref_inventory_component_create(3, 2);
    } else {
      g_side[1].a = container_create(4, 12.5f);
      g_side[1].b = container_create(3, 0.0f);
      g_side[1].comp = inventory_component_create(3, 2);
    }
  }

  for (g_step = 0; g_step < steps; g_step++) {
    Op o = gen_op();
    g_op = op_name(o.kind);
    Result out[2];
    uint64_t snap[2];
    Record rec[2];
    for (int side = 0; side < 2; side++) {
      g_cur = side;
      memset(&g_rec[side], 0, sizeof g_rec[side]);
      out[side] = apply(side, &o);
      snap[side] = snapshot(&g_side[side]);
      rec[side] = g_rec[side];
    }
    g_cur = 0;
    check(out[0].iret == out[1].iret, "return value");
    check(memcmp(&out[0].fret, &out[1].fret, sizeof(float)) == 0, "weight");
    check(out[0].out_slot == out[1].out_slot, "out slot");
    check(out[0].out_item.item_id == out[1].out_item.item_id, "out item id");
    check(out[0].out_item.quantity == out[1].out_item.quantity, "out item quantity");
    check(snap[0] == snap[1], "container state");
    check(rec[0].logs == rec[1].logs, "log line count");
    check(rec[0].log_hash == rec[1].log_hash, "log text");
  }

  c_ref_container_destroy(g_side[0].a);
  c_ref_container_destroy(g_side[0].b);
  c_ref_inventory_component_destroy(&g_side[0].comp);
  container_destroy(g_side[1].a);
  container_destroy(g_side[1].b);
  inventory_component_destroy(&g_side[1].comp);
}

int main(void) {
  const uint32_t seeds = 40;
  const uint32_t steps = 800;
  item_database_init(0);
  register_items();
  for (uint32_t seed = 1; seed <= seeds; seed++)
    run_seed(seed, steps);
  item_database_shutdown();

  printf("inventory parity: %lu checks, %lu mismatches (%u seeds x %u steps)\n", g_checks,
         g_fail, seeds, steps);
  if (PARITY_REPORT_ONLY)
    return 0;
  return g_fail == 0 ? 0 : 1;
}
