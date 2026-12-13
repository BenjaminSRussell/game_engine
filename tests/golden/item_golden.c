/*
 * Golden transcript generator for engine_gameplay_item.
 *
 * Includes the C reference (src/engine/gameplay/inventory/item_db.c) and runs a
 * fixed scenario over the item registry: registration and its limits, lookups
 * by id and name, the per-item getters, the type and rarity filters, stack
 * creation and cloning, shutdown and re-init. Floats are printed as raw
 * IEEE-754 bit patterns. item_database_load_from_json is a C placeholder and is
 * not covered. rust/engine_gameplay_item/src/golden_tests.rs replays the same calls
 * and must match tests/golden/item.golden byte for byte.
 *
 * Build (MinGW, from the repository root):
 *   gcc -std=c11 -O0 -Isrc/engine/include -Isrc/engine -Isrc \
 *       tests/golden/item_golden.c -o item_golden.exe -lm
 */
#include "../../src/engine/gameplay/inventory/item_db.c"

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
static void ps(const char *k, const char *v) { printf("%s %s\n", k, v ? v : "(null)"); }

static void dump_item(const char *k, const Item *it) {
  printf("%s\n", k);
  if (!it) { printf("  null\n"); return; }
  pu("  id", it->id);
  ps("  name", it->name);
  pu("  type", (unsigned)it->type);
  pu("  rarity", (unsigned)it->rarity);
  pu("  flags", it->flags);
  pu("  max_stack_size", it->max_stack_size);
  pf("  weight", it->weight);
  pu("  sell_value", it->sell_value);
  pu("  max_durability", it->max_durability);
  uint32_t words[3];
  memcpy(words, &it->data, sizeof words);
  printf("  data %08x %08x %08x\n", (unsigned)words[0], (unsigned)words[1], (unsigned)words[2]);
}

static void dump_stack(const char *k, const ItemStack *s) {
  printf("%s\n", k);
  pu("  item_id", s->item_id);
  pu("  quantity", s->quantity);
  pu("  max_quantity", s->max_quantity);
  pu("  durability", s->durability);
  pb("  item_ptr_null", s->item == NULL);
  pu("  instance_id", s->instance_id);
  pb("  is_equipped", s->is_equipped);
}

int main(void) {
  setvbuf(stdout, NULL, _IONBF, 0);
#ifdef _WIN32
  _setmode(_fileno(stdout), _O_BINARY); /* LF only, as the Rust side prints */
#endif
  pb("get_before_init_null", item_database_get(1) == NULL);
  pb("register_before_init", item_database_register(NULL));

  pb("init", item_database_init(4));
  pb("init_again", item_database_init(4));

  Item a = {0};
  a.id = 1; a.name = "iron_sword"; a.description = "A sword"; a.icon_path = "icons/sword.png";
  a.type = ITEM_TYPE_WEAPON; a.rarity = ITEM_RARITY_UNCOMMON; a.flags = ITEM_FLAG_STACKABLE | ITEM_FLAG_TRADEABLE;
  a.max_stack_size = 1; a.weight = 3.5f; a.sell_value = 150; a.max_durability = 200;
  a.data.weapon.damage = 12.5f; a.data.weapon.attack_speed = 1.25f; a.data.weapon.durability = 200;

  Item b = {0};
  b.id = 2; b.name = "health_potion"; b.description = "Heals"; b.icon_path = "icons/potion.png";
  b.type = ITEM_TYPE_CONSUMABLE; b.rarity = ITEM_RARITY_COMMON; b.flags = ITEM_FLAG_STACKABLE | ITEM_FLAG_CONSUMABLE;
  b.max_stack_size = 20; b.weight = 0.25f; b.sell_value = 25; b.max_durability = 0;
  b.data.consumable.healing = 50.0f; b.data.consumable.mana_restore = 0.0f; b.data.consumable.duration = 0.0f;

  Item c = {0};
  c.id = 3; c.name = "leather_armor"; c.description = "Light"; c.icon_path = "icons/armor.png";
  c.type = ITEM_TYPE_ARMOR; c.rarity = ITEM_RARITY_RARE; c.flags = ITEM_FLAG_EQUIPPABLE;
  c.max_stack_size = 1; c.weight = 8.0f; c.sell_value = 90; c.max_durability = 120;
  c.data.armor.defense = 5.5f; c.data.armor.magic_defense = 1.0f; c.data.armor.durability = 120;

  Item d = {0};
  d.id = 4; d.name = "wood_plank"; d.description = "Lumber"; d.icon_path = "icons/plank.png";
  d.type = ITEM_TYPE_MATERIAL; d.rarity = ITEM_RARITY_COMMON; d.flags = ITEM_FLAG_STACKABLE;
  d.max_stack_size = 64; d.weight = 1.0f; d.sell_value = 2; d.max_durability = 0;

  Item e = d;
  e.id = 5; e.name = "overflow";

  pb("register_a", item_database_register(&a));
  pb("register_b", item_database_register(&b));
  pb("register_c", item_database_register(&c));
  pb("register_d", item_database_register(&d));
  pb("register_duplicate_id", item_database_register(&a));
  pb("register_full", item_database_register(&e));
  pb("register_null", item_database_register(NULL));
  pu("count", item_database_get_count());

  dump_item("get_1", item_database_get(1));
  dump_item("get_3", item_database_get(3));
  dump_item("get_missing", item_database_get(99));
  pb("exists_3", item_database_exists(3));
  pb("exists_99", item_database_exists(99));

  dump_item("get_by_name_potion", item_database_get_by_name("health_potion"));
  dump_item("get_by_name_missing", item_database_get_by_name("nope"));
  dump_item("get_by_name_null", item_database_get_by_name(NULL));

  pu("max_stack_2", item_database_get_max_stack(2));
  pu("max_stack_missing", item_database_get_max_stack(99));
  pf("weight_2", item_database_get_weight(2));
  pf("weight_missing", item_database_get_weight(99));
  pu("value_1", item_database_get_value(1));
  pu("value_missing", item_database_get_value(99));

  const Item *out[8];
  unsigned n = item_database_get_items_by_type(ITEM_TYPE_WEAPON, out, 8);
  printf("by_type_weapon %u", n);
  for (unsigned i = 0; i < n; i++) printf(" %u", out[i]->id);
  printf("\n");
  n = item_database_get_items_by_type(ITEM_TYPE_ARMOR, out, 8);
  printf("by_type_armor %u", n);
  for (unsigned i = 0; i < n; i++) printf(" %u", out[i]->id);
  printf("\n");
  n = item_database_get_items_by_rarity(ITEM_RARITY_COMMON, out, 8);
  printf("by_rarity_common %u", n);
  for (unsigned i = 0; i < n; i++) printf(" %u", out[i]->id);
  printf("\n");
  n = item_database_get_items_by_rarity(ITEM_RARITY_COMMON, out, 1);
  printf("by_rarity_common_capped %u", n);
  for (unsigned i = 0; i < n; i++) printf(" %u", out[i]->id);
  printf("\n");

  ItemStack zero = {0};
  dump_stack("stack_zero", &zero);
  ItemStack s1 = item_create_stack(1, 0);
  dump_stack("create_1_zero_qty", &s1);
  ItemStack s2 = item_create_stack(2, 7);
  dump_stack("create_2_seven", &s2);
  ItemStack s3 = item_create_stack(99, 3);
  dump_stack("create_missing", &s3);
  ItemStack s4 = item_create_stack_by_name("leather_armor", 2);
  dump_stack("create_by_name_armor", &s4);
  ItemStack s5 = item_create_stack_by_name("missing", 1);
  dump_stack("create_by_name_missing", &s5);
  ItemStack cl = item_stack_clone(&s2);
  dump_stack("clone_2", &cl);
  ItemStack cn = item_stack_clone(NULL);
  dump_stack("clone_null", &cn);

  item_database_register_defaults();

  item_database_shutdown();
  pb("get_after_shutdown_null", item_database_get(1) == NULL);
  pu("count_after_shutdown", item_database_get_count());
  pb("get_by_name_after_shutdown_null", item_database_get_by_name("health_potion") == NULL);
  pb("init_after_shutdown", item_database_init(2));
  pb("register_after_reinit", item_database_register(&d));
  dump_item("get_4_after_reinit", item_database_get(4));
  pu("count_after_reinit", item_database_get_count());
  item_database_shutdown();
  pu("end", 0);
  return 0;
}
