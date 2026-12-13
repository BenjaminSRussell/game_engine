/*
 * Golden transcript generator for engine_gameplay_food.
 *
 * Includes the C reference (src/engine/gameplay/food_system.c) and runs a fixed
 * scenario over the food registry: lifecycle, items and nutrients, preparation
 * and buffs, consumption, metabolism and activity, spoilage, status and lookups.
 * Covered only as far as the food code goes on its own: the item database is
 * stubbed as uninitialised (registration refused, as in C with no database), the
 * clock is fixed at 5000 ms, and the cooking and furnace-recipe paths
 * (food_set_cooking_result, food_register_furnace_recipes,
 * food_set_cooking_recipe) call the crafting system and are not covered.
 * Floats are printed as raw IEEE-754 bit patterns.
 * rust/engine_gameplay_food/src/golden_tests.rs replays the same calls and must
 * match tests/golden/food.golden byte for byte.
 *
 * Build (MinGW, from the repository root):
 *   gcc -std=c11 -O0 -Isrc/engine/include -Isrc/engine -Isrc \
 *       tests/golden/food_golden.c -o food_golden.exe -lm
 */
#include "../../src/engine/gameplay/food_system.c"

#include <stdio.h>
#ifdef _WIN32
#include <fcntl.h>
#include <io.h>
#endif

void unified_logger_log(LogLevel level, LogCategory category, const char *file,
                        int line, const char *func, const char *fmt, ...) {
  (void)level; (void)category; (void)file; (void)line; (void)func; (void)fmt;
}

/* The item database is not initialised here, so registration is refused. */
bool item_database_register(const Item *item) { (void)item; return false; }

/* The crafting calls belong to the excluded cooking paths; they never run here. */
uint32_t crafting_add_recipe(const char *name, uint32_t crafting_time_ms,
                             uint32_t required_station_type, uint32_t skill_level_required,
                             float skill_xp_reward) {
  (void)name; (void)crafting_time_ms; (void)required_station_type;
  (void)skill_level_required; (void)skill_xp_reward;
  return 0;
}
bool crafting_add_recipe_ingredient(uint32_t recipe_id, uint32_t item_id,
                                    uint32_t quantity, bool required) {
  (void)recipe_id; (void)item_id; (void)quantity; (void)required;
  return false;
}
bool crafting_add_recipe_result(uint32_t recipe_id, uint32_t item_id,
                                uint32_t quantity, float probability) {
  (void)recipe_id; (void)item_id; (void)quantity; (void)probability;
  return false;
}
bool crafting_discover_recipe(uint32_t recipe_id) { (void)recipe_id; return false; }

/* Fixed clock, so the spoilage and time-of-meal paths are deterministic. */
uint64_t get_current_time_ms(void) { return 5000; }

static void pf(const char *k, float v) {
  uint32_t b;
  memcpy(&b, &v, sizeof b);
  printf("%s %08x\n", k, (unsigned)b);
}
static void pu(const char *k, unsigned v) { printf("%s %u\n", k, v); }
static void pb(const char *k, int v) { printf("%s %d\n", k, v ? 1 : 0); }

static void dump_food(const char *k, const food_item_t *f) {
  printf("%s\n", k);
  if (!f) { printf("  null\n"); return; }
  pu("  item_id", f->item_id);
  printf("  name %s\n", f->name);
  printf("  description %s\n", f->description);
  pu("  nutrient_count", f->nutrient_count);
  for (uint32_t i = 0; i < f->nutrient_count; i++) {
    printf("  nutrient %u %u %08x %08x\n", i, (unsigned)f->nutrients[i].type,
           (unsigned)(*(uint32_t *)&f->nutrients[i].amount),
           (unsigned)(*(uint32_t *)&f->nutrients[i].quality));
  }
  pf("  health_restore", f->health_restore);
  pf("  stamina_restore", f->stamina_restore);
  pf("  hunger_reduction", f->hunger_reduction);
  pf("  thirst_reduction", f->thirst_reduction);
  pu("  preparation_time_ms", f->preparation_time_ms);
  pb("  requires_cooking", f->requires_cooking);
  pu("  cooked_item_id", f->cooked_item_id);
  pb("  crafting_recipe_registered", f->crafting_recipe_registered);
  pb("  is_perishable", f->is_perishable);
  pu("  spoil_time_ms", f->spoil_time_ms);
  pu("  buff_id", f->buff_id);
  pf("  buff_duration", f->buff_duration);
  pf("  weight", f->weight);
  pu("  stack_size", f->stack_size);
  pb("  enabled", f->enabled);
}

static void dump_status(const char *k, uint32_t player) {
  bool hungry = false, thirsty = false, overfed = false;
  float hb = 0.0f, sb = 0.0f;
  food_get_nutrition_status(player, &hungry, &thirsty, &overfed, &hb, &sb);
  printf("%s\n", k);
  pb("  is_hungry", hungry);
  pb("  is_thirsty", thirsty);
  pb("  is_overfed", overfed);
  pf("  health_bonus", hb);
  pf("  stamina_bonus", sb);
}

int main(void) {
  setvbuf(stdout, NULL, _IONBF, 0);
#ifdef _WIN32
  _setmode(_fileno(stdout), _O_BINARY); /* LF only, as the Rust side prints */
#endif
  pu("add_before_init", food_add_item("Apple", "x", 1, 1, 1, 1));
  pb("consume_before_init", food_consume_item(1, 1, 1));

  pb("init", food_system_init());
  pb("init_again", food_system_init());

  pu("add_apple", food_add_item("Apple", "Crisp fruit", 10.0f, 2.0f, 5.0f, 0.0f));
  pu("add_bread", food_add_item("Bread", "Fresh loaf", 15.0f, 5.0f, 20.0f, 0.0f));
  pu("add_dried_meat", food_add_item("Dried Meat", "Salted and dried for travel", 25.0f, 0.0f, 30.0f, 10.0f));
  pu("add_long_name", food_add_item("A very long food name that exceeds thirty two", "desc", 1.0f, 1.0f, 1.0f, 1.0f));
  pu("add_null_name", food_add_item(NULL, "desc", 1.0f, 1.0f, 1.0f, 1.0f));

  pb("nutrient_fiber_apple", food_add_nutrient(1, NUTRIENT_FIBER, 2.0f, 0.5f));
  pb("nutrient_carbs_apple", food_add_nutrient(1, NUTRIENT_CARBS, 10.0f, 1.0f));
  pb("nutrient_carbs_bread", food_add_nutrient(2, NUTRIENT_CARBS, 30.0f, 1.0f));
  pb("nutrient_protein_bread", food_add_nutrient(2, NUTRIENT_PROTEIN, 5.0f, 0.5f));
  pb("nutrient_fat_bread", food_add_nutrient(2, NUTRIENT_FAT, 10.0f, 1.0f));
  pb("nutrient_water_bread", food_add_nutrient(2, NUTRIENT_WATER, 20.0f, 1.0f));
  for (int i = 0; i < 8; i++) {
    food_add_nutrient(3, (nutrient_type_t)(i % 8), (float)(i + 1), 1.0f);
  }
  pb("nutrient_ninth_refused", food_add_nutrient(3, NUTRIENT_FIBER, 1.0f, 1.0f));
  pb("nutrient_unknown_item", food_add_nutrient(99, NUTRIENT_FIBER, 1.0f, 1.0f));

  pb("prep_bread", food_set_preparation(2, true, 4000, true, 600000));
  pb("prep_apple_perishable", food_set_preparation(1, false, 0, true, 1000));
  pb("prep_unknown", food_set_preparation(99, false, 0, false, 0));
  pb("buff_apple", food_set_buff(1, 7, 30.0f));
  pb("buff_unknown", food_set_buff(99, 1, 1.0f));

  dump_food("get_apple", food_get_item(1));
  dump_food("get_bread", food_get_item(2));
  dump_food("get_long_name", food_get_item(4));
  dump_food("get_unknown", food_get_item(99));

  const food_item_t *all = NULL;
  uint32_t count = 0;
  food_get_all_items(&all, &count);
  printf("all_items %u", count);
  for (uint32_t i = 0; i < count; i++) printf(" %u", all[i].item_id);
  printf("\n");

  pb("consume_zero_qty", food_consume_item(10, 1, 0));
  pb("consume_unknown_item", food_consume_item(10, 99, 1));
  pb("consume_apple_twice", food_consume_item(10, 1, 2));
  dump_status("status_after_apple_x2", 10);
  pf("carbs_after_apple_x2", food_get_nutrition_level(10, NUTRIENT_CARBS));
  pf("fiber_after_apple_x2", food_get_nutrition_level(10, NUTRIENT_FIBER));
  pb("consume_bread", food_consume_item(10, 2, 1));
  dump_status("status_after_bread", 10);
  pf("carbs_after_bread", food_get_nutrition_level(10, NUTRIENT_CARBS));
  pf("protein_after_bread", food_get_nutrition_level(10, NUTRIENT_PROTEIN));
  pf("nutrient_out_of_range", food_get_nutrition_level(10, (nutrient_type_t)99));
  pf("nutrition_unknown_player", food_get_nutrition_level(77, NUTRIENT_CARBS));

  food_update_player(10, 1.0f);
  dump_status("status_after_update_1s", 10);
  pf("carbs_after_update_1s", food_get_nutrition_level(10, NUTRIENT_CARBS));
  food_set_activity_level(10, 2.0f);
  food_set_metabolism(10, 0.5f);
  food_update_player(10, 2.0f);
  dump_status("status_after_activity_metabolism", 10);
  pf("carbs_after_activity", food_get_nutrition_level(10, NUTRIENT_CARBS));
  food_update_player(20, 1.0f);
  dump_status("status_new_player_20", 20);

  pb("spoiled_apple_at_limit", food_is_spoiled(1, 4000));
  pb("spoiled_apple_one_short", food_is_spoiled(1, 4001));
  pb("spoiled_bread_fresh", food_is_spoiled(2, 4400));
  pb("spoiled_not_perishable", food_is_spoiled(3, 0));
  pb("spoiled_unknown", food_is_spoiled(99, 0));

  pb("cook_raw_bread", food_cook_item(10, 2, 1));
  pb("cook_not_raw", food_cook_item(10, 1, 2));
  pb("cook_unknown_cooked", food_cook_item(10, 2, 99));

  food_system_shutdown();
  dump_food("get_after_shutdown", food_get_item(1));
  pu("add_after_shutdown", food_add_item("Apple", "x", 1, 1, 1, 1));
  pb("init_after_shutdown", food_system_init());
  dump_food("get_apple_after_reinit", food_get_item(1));
  food_system_shutdown();
  pu("end", 0);
  return 0;
}
