/*
 * Golden transcript generator for engine_gameplay_inventory.
 *
 * Includes the C reference (src/engine/gameplay/inventory_system.c) and runs a
 * fixed scenario of valid calls, printing every observable result. Floats are
 * printed as raw IEEE-754 bit patterns. rust/engine_gameplay_inventory/src/
 * golden_tests.rs replays the same calls and must match tests/golden/
 * inventory.golden byte for byte.
 *
 * The item database is empty in both sides: unknown item ids read a stack limit
 * of 1, a weight of 0 and no value, which is what the Rust crate's database does
 * when nothing is registered.
 *
 * Build (MinGW, from the repository root):
 *   gcc -std=c11 -O0 -Isrc/engine/include -Isrc/engine -Isrc \
 *       tests/golden/inventory_golden.c -o inventory_golden.exe -lm
 */
#include "../../src/engine/gameplay/inventory_system.c"

#include <stdio.h>
#ifdef _WIN32
#include <fcntl.h>
#include <io.h>
#endif

void unified_logger_log(LogLevel level, LogCategory category, const char *file,
                        int line, const char *func, const char *fmt, ...) {
  (void)level; (void)category; (void)file; (void)line; (void)func; (void)fmt;
}

/* Empty item database: see the header comment. */
u32 item_database_get_max_stack(u32 item_id) { (void)item_id; return 1; }
f32 item_database_get_weight(u32 item_id) { (void)item_id; return 0.0f; }
u32 item_database_get_value(u32 item_id) { (void)item_id; return 0; }
const Item *item_database_get(u32 item_id) { (void)item_id; return NULL; }

static void pf(const char *k, float v) {
  uint32_t b;
  memcpy(&b, &v, sizeof b);
  printf("%s %08x\n", k, (unsigned)b);
}
static void pu(const char *k, unsigned v) { printf("%s %u\n", k, v); }
static void pb(const char *k, int v) { printf("%s %d\n", k, v ? 1 : 0); }
static void pi(const char *k, int v) { printf("%s %d\n", k, v); }

static void dump_stack(const char *k, const ItemStack *s) {
  printf("%s\n", k);
  pu("  item_id", s->item_id);
  pu("  quantity", s->quantity);
  pu("  max_quantity", s->max_quantity);
  pu("  durability", s->durability);
  pu("  instance_id", s->instance_id);
  pb("  is_equipped", s->is_equipped);
}

static void dump_container(const char *k, const Container *c) {
  printf("%s\n", k);
  pu("  capacity", c->capacity);
  pf("  max_weight", c->max_weight);
  pf("  current_weight", c->current_weight);
  pu("  used_slots", container_get_used_slots(c));
  pf("  weight", container_get_weight(c));
  pb("  is_full", container_is_full(c));
  pb("  is_empty", container_is_empty(c));
  for (u32 i = 0; i < c->capacity; i++) {
    char key[32];
    snprintf(key, sizeof key, "  slot_%u", i);
    dump_stack(key, &c->slots[i]);
  }
}

static ItemStack stack(u32 item_id, u32 quantity) {
  ItemStack s;
  memset(&s, 0, sizeof s);
  s.item_id = item_id;
  s.quantity = quantity;
  return s;
}

int main(void) {
  setvbuf(stdout, NULL, _IONBF, 0);
#ifdef _WIN32
  _setmode(_fileno(stdout), _O_BINARY); /* LF only, as the Rust side prints */
#endif
  u32 slot = 99;
  Container *c = container_create(4, 0.0f);
  dump_container("created", c);

  pb("add_7x3", container_add_item(c, stack(7, 3), &slot));
  pu("add_7x3_slot", slot);
  pb("add_7x1", container_add_item(c, stack(7, 1), &slot));
  pu("add_7x1_slot", slot);
  pb("add_9x2", container_add_item(c, stack(9, 2), &slot));
  pu("add_9x2_slot", slot);
  dump_container("after_adds", c);

  pb("has_7x4", container_has_item(c, 7, 4));
  pb("has_7x5", container_has_item(c, 7, 5));
  pu("count_7", container_count_item(c, 7));
  pi("find_9", container_find_item(c, 9));
  pi("find_missing", container_find_item(c, 42));
  pi("find_empty", container_find_empty_slot(c));
  pi("find_stackable_7", container_find_stackable_slot(c, 7));

  pb("add_to_slot_3", container_add_item_to_slot(c, 3, stack(11, 1)));
  pb("is_full", container_is_full(c));
  pb("add_when_full", container_add_item(c, stack(12, 1), &slot));
  dump_container("after_fill", c);

  ItemStack out = stack(0, 0);
  pb("remove_slot2_q1", container_remove_item(c, 2, 1, &out));
  dump_stack("removed_item", &out);
  pb("remove_by_id_7x2", container_remove_item_by_id(c, 7, 2));
  pb("swap_0_3", container_swap_slots(c, 0, 3));
  dump_container("after_remove_swap", c);

  Container *d = container_create(3, 0.0f);
  pb("transfer_0_to_d0", container_transfer(c, 0, d, 0));
  dump_container("after_transfer_src", c);
  dump_container("after_transfer_dst", d);

  u32 new_slot = 99;
  pb("split_1_by1", container_split_stack(c, 1, 1, &new_slot));
  pu("split_new_slot", new_slot);
  dump_container("after_split", c);

  container_sort_by_type(c);
  dump_container("after_sort_type", c);
  container_sort_by_rarity(c);
  dump_container("after_sort_rarity", c);
  container_sort_by_value(c);
  container_consolidate_stacks(c);
  dump_container("after_consolidate", c);

  container_clear(d);
  dump_container("d_after_clear", d);
  container_destroy(d);
  container_destroy(c);

  InventoryComponent inv = inventory_component_create(3, 2);
  dump_container("inv_main", inv.main_inventory);
  dump_container("inv_quick", inv.quick_slots);
  pu("inv_gold0", inv.gold);
  inventory_add_gold(&inv, 25);
  pu("inv_gold_after_add", inv.gold);
  pb("remove_gold_40", inventory_remove_gold(&inv, 40));
  pb("remove_gold_10", inventory_remove_gold(&inv, 10));
  pu("inv_gold_final", inv.gold);
  inventory_component_destroy(&inv);

  pu("end", 0);
  return 0;
}
