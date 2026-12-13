//! Food items, nutrition and cooking, ported from
//! `src/engine/gameplay/food_system.c`.
//!
//! `food_item_t` is public in `gameplay/food_system.h`, and other C code reads
//! its fields, so it is `#[repr(C)]` with the C field order. The tables are
//! reserved once at `food_system_init` and never grow past their limits, so
//! the `food_item_t` pointers the getters return stay valid until
//! `food_system_shutdown`.
//!
//! Food items are also registered in the item database and recipes in the
//! crafting table, through the Rust ports of those modules.

use core::ffi::{CStr, c_char};
use core::ptr;
use std::sync::{Mutex, MutexGuard, PoisonError};

use engine_gameplay_crafting::crafting::{
    crafting_add_recipe, crafting_add_recipe_ingredient, crafting_add_recipe_result,
    crafting_discover_recipe,
};
use engine_gameplay_item::item::{ConsumableData, Item, ItemData, item_database_register};

use crate::c::{clog, clog_game, get_current_time_ms};

/// `FOOD_NAME_LENGTH`.
const FOOD_NAME_LENGTH: usize = 32;
/// `FOOD_DESCRIPTION_LENGTH`.
const FOOD_DESCRIPTION_LENGTH: usize = 128;
/// `MAX_NUTRIENTS`.
pub(crate) const MAX_NUTRIENTS: usize = 8;
/// `MAX_PLAYERS`.
const MAX_PLAYERS: usize = 1024;
/// `MAX_FOOD_ITEMS`.
const MAX_FOOD_ITEMS: usize = 512;
/// `NUTRIENT_WATER`.
const NUTRIENT_WATER: usize = 5;
/// `NUTRIENT_PROTEIN`, `NUTRIENT_CARBS`, `NUTRIENT_FAT`.
const NUTRIENT_PROTEIN: u32 = 0;
const NUTRIENT_CARBS: u32 = 1;
const NUTRIENT_FAT: u32 = 2;
/// `STATION_TYPE_FURNACE` (`gameplay/crafting_system.h`).
const STATION_TYPE_FURNACE: u32 = 2;
/// `ITEM_TYPE_CONSUMABLE`, `ITEM_FLAG_STACKABLE`, `ITEM_FLAG_CONSUMABLE`.
const ITEM_TYPE_CONSUMABLE: u32 = 2;
const ITEM_FLAG_STACKABLE: u32 = 1 << 0;
const ITEM_FLAG_CONSUMABLE: u32 = 1 << 3;

/// `nutrient_value_t`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct NutrientValue {
    /// `nutrient_type_t`.
    pub r#type: u32,
    /// Amount.
    pub amount: f32,
    /// Quality from 0.0 to 1.0.
    pub quality: f32,
}

/// `food_item_t` (`gameplay/food_system.h`).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct FoodItem {
    /// Unique id, also the item database id.
    pub item_id: u32,
    /// Name, NUL-terminated within 32 bytes.
    pub name: [c_char; FOOD_NAME_LENGTH],
    /// Description, NUL-terminated within 128 bytes.
    pub description: [c_char; FOOD_DESCRIPTION_LENGTH],
    /// Nutrients.
    pub nutrients: [NutrientValue; MAX_NUTRIENTS],
    /// Number of nutrients in use.
    pub nutrient_count: u32,
    /// Health restored.
    pub health_restore: f32,
    /// Stamina restored.
    pub stamina_restore: f32,
    /// Hunger reduction.
    pub hunger_reduction: f32,
    /// Thirst reduction.
    pub thirst_reduction: f32,
    /// Preparation time in milliseconds.
    pub preparation_time_ms: u32,
    /// Whether cooking is needed.
    pub requires_cooking: bool,
    /// The cooked version, or 0.
    pub cooked_item_id: u32,
    /// Whether a furnace recipe is registered.
    pub crafting_recipe_registered: bool,
    /// Whether the food spoils.
    pub is_perishable: bool,
    /// Spoil time in milliseconds.
    pub spoil_time_ms: u32,
    /// Buff id, or 0.
    pub buff_id: u32,
    /// Buff duration.
    pub buff_duration: f32,
    /// Weight per item.
    pub weight: f32,
    /// Stack size.
    pub stack_size: u32,
    /// Whether the food can be used.
    pub enabled: bool,
}

/// `character_nutrition_t`: per-player state, private to the C file.
#[derive(Clone, Copy)]
struct Nutrition {
    player_id: u32,
    nutrient_levels: [f32; MAX_NUTRIENTS],
    last_meal_time: f32,
    total_calories_consumed: f32,
    metabolism_rate: f32,
    activity_multiplier: f32,
    is_hungry: bool,
    is_thirsty: bool,
    is_overfed: bool,
    health_bonus: f32,
    stamina_bonus: f32,
}

impl Nutrition {
    /// A new player: zeroed, with the default rates.
    fn new(player_id: u32) -> Self {
        Self {
            player_id,
            nutrient_levels: [0.0; MAX_NUTRIENTS],
            last_meal_time: 0.0,
            total_calories_consumed: 0.0,
            metabolism_rate: 1.0,
            activity_multiplier: 1.0,
            is_hungry: false,
            is_thirsty: false,
            is_overfed: false,
            health_bonus: 0.0,
            stamina_bonus: 0.0,
        }
    }
}

/// `food_system_t`: the global tables, behind one lock.
struct State {
    initialized: bool,
    items: Vec<FoodItem>,
    nutrition: Vec<Nutrition>,
    next_food_id: u32,
}

static STATE: Mutex<State> = Mutex::new(State {
    initialized: false,
    items: Vec::new(),
    nutrition: Vec::new(),
    next_food_id: 0,
});

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `get_food_item`: the index of food `item_id`.
fn food_index(st: &State, item_id: u32) -> Option<usize> {
    st.items.iter().position(|f| f.item_id == item_id)
}

/// `get_player_nutrition`: the index of `player_id`, creating the player when
/// there is room.
fn nutrition_index(st: &mut State, player_id: u32) -> Option<usize> {
    if let Some(i) = st.nutrition.iter().position(|n| n.player_id == player_id) {
        return Some(i);
    }
    if st.nutrition.len() < MAX_PLAYERS {
        st.nutrition.push(Nutrition::new(player_id));
        return Some(st.nutrition.len() - 1);
    }
    None
}

/// `strncpy(dst, src, N - 1)` into a zeroed `N`-byte array.
///
/// # Safety
///
/// `src` must be NUL-terminated.
unsafe fn copy_name<const N: usize>(src: *const c_char) -> [c_char; N] {
    let mut out = [0 as c_char; N];
    // SAFETY: `src` is NUL-terminated, per the caller.
    let bytes = unsafe { CStr::from_ptr(src) }.to_bytes();
    for (dst, &b) in out.iter_mut().zip(bytes.iter().take(N - 1)) {
        *dst = b as c_char;
    }
    out
}

/// `snprintf(buf, 64, "Cook %s", name)`.
fn cook_recipe_name(name: &[c_char]) -> [c_char; 64] {
    let mut out = [0 as c_char; 64];
    let prefix = b"Cook ";
    for (dst, &b) in out.iter_mut().zip(prefix.iter()) {
        *dst = b as c_char;
    }
    let len = name.iter().position(|&c| c == 0).unwrap_or(name.len());
    for (k, &c) in name[..len].iter().enumerate() {
        if prefix.len() + k >= 63 {
            break;
        }
        out[prefix.len() + k] = c;
    }
    out
}

/// `apply_nutrients`.
fn apply_nutrients(st: &mut State, player_id: u32, food: usize) {
    let Some(n) = nutrition_index(st, player_id) else {
        return;
    };
    let nutrition = &mut st.nutrition[n];
    let food = &st.items[food];
    for nutrient in &food.nutrients[..food.nutrient_count as usize] {
        let t = nutrient.r#type as usize;
        if t < MAX_NUTRIENTS {
            nutrition.nutrient_levels[t] += nutrient.amount * nutrient.quality;
            if nutrition.nutrient_levels[t] > 100.0 {
                nutrition.nutrient_levels[t] = 100.0;
            }
        }
    }
}

/// `update_nutrition_status`.
fn update_nutrition_status(st: &mut State, player_id: u32, delta_time: f32) {
    let Some(n) = nutrition_index(st, player_id) else {
        return;
    };
    let nutrition = &mut st.nutrition[n];
    let metabolism_factor = nutrition.metabolism_rate * nutrition.activity_multiplier;
    for level in nutrition.nutrient_levels.iter_mut() {
        let depletion_rate = 0.1f32 * metabolism_factor * delta_time;
        *level -= depletion_rate;
        if *level < 0.0 {
            *level = 0.0;
        }
    }
    let mut total_nutrients = 0.0f32;
    for level in nutrition.nutrient_levels.iter() {
        total_nutrients += *level;
    }
    nutrition.is_hungry = total_nutrients < 30.0;
    nutrition.is_thirsty = nutrition.nutrient_levels[NUTRIENT_WATER] < 20.0;
    nutrition.is_overfed = total_nutrients > 90.0;
}

/// `calculate_nutrition_bonus`.
fn calculate_nutrition_bonus(nutrition: &Nutrition) -> f32 {
    let mut total_score = 0.0f32;
    for &level in nutrition.nutrient_levels.iter() {
        if (40.0..=60.0).contains(&level) {
            total_score += 1.0;
        } else if (20.0..40.0).contains(&level) {
            total_score += 0.5;
        } else if level > 60.0 && level <= 80.0 {
            total_score += 0.7;
        }
    }
    (total_score / MAX_NUTRIENTS as f32) * 0.25
}

/// `calculate_calories`.
fn calculate_calories(food: &FoodItem) -> f32 {
    let mut calories = 0.0f32;
    for nutrient in &food.nutrients[..food.nutrient_count as usize] {
        match nutrient.r#type {
            NUTRIENT_PROTEIN | NUTRIENT_CARBS => calories += nutrient.amount * 4.0,
            NUTRIENT_FAT => calories += nutrient.amount * 9.0,
            _ => {}
        }
    }
    calories
}

/// `register_furnace_recipe`.
fn register_furnace_recipe(food: &mut FoodItem) -> bool {
    if !food.requires_cooking || food.cooked_item_id == 0 {
        return false;
    }
    if food.crafting_recipe_registered {
        return false;
    }
    let recipe_name = cook_recipe_name(&food.name);
    let crafting_time = if food.preparation_time_ms > 0 {
        food.preparation_time_ms
    } else {
        5000
    };
    // SAFETY: `recipe_name` is NUL-terminated (its last byte is 0).
    let recipe_id = unsafe {
        crafting_add_recipe(
            recipe_name.as_ptr(),
            crafting_time,
            STATION_TYPE_FURNACE,
            0,
            10.0,
        )
    };
    if recipe_id == 0 {
        return false;
    }
    crafting_add_recipe_ingredient(recipe_id, food.item_id, 1, true);
    crafting_add_recipe_result(recipe_id, food.cooked_item_id, 1, 1.0);
    food.crafting_recipe_registered = true;
    clog!(
        DEBUG,
        c"Registered furnace recipe: %s",
        recipe_name.as_ptr()
    );
    true
}

/// `food_system_init`.
#[unsafe(no_mangle)]
pub extern "C" fn food_system_init() -> bool {
    let mut st = state();
    if st.initialized {
        return true;
    }
    st.items = Vec::with_capacity(MAX_FOOD_ITEMS);
    st.nutrition = Vec::with_capacity(MAX_PLAYERS);
    st.next_food_id = 1;
    st.initialized = true;
    clog!(INFO, c"Food system initialized");
    true
}

/// `food_system_shutdown`.
#[unsafe(no_mangle)]
pub extern "C" fn food_system_shutdown() {
    let mut st = state();
    if !st.initialized {
        return;
    }
    st.items = Vec::new();
    st.nutrition = Vec::new();
    st.next_food_id = 0;
    st.initialized = false;
    clog!(INFO, c"Food system shutdown");
}

/// `food_add_item`: returns the new food id, or 0. The food is also
/// registered in the item database when it is initialized.
///
/// # Safety
///
/// `name` and `description` must be NULL or NUL-terminated strings.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn food_add_item(
    name: *const c_char,
    description: *const c_char,
    health_restore: f32,
    stamina_restore: f32,
    hunger_reduction: f32,
    thirst_reduction: f32,
) -> u32 {
    let mut st = state();
    if !st.initialized
        || name.is_null()
        || description.is_null()
        || st.items.len() >= MAX_FOOD_ITEMS
    {
        return 0;
    }
    let item_id = st.next_food_id;
    st.next_food_id += 1;
    // SAFETY: `name` and `description` are NUL-terminated, per the caller.
    let food_name = unsafe { copy_name::<FOOD_NAME_LENGTH>(name) };
    // SAFETY: as above.
    let food_description = unsafe { copy_name::<FOOD_DESCRIPTION_LENGTH>(description) };
    st.items.push(FoodItem {
        item_id,
        name: food_name,
        description: food_description,
        nutrients: [NutrientValue {
            r#type: 0,
            amount: 0.0,
            quality: 0.0,
        }; MAX_NUTRIENTS],
        nutrient_count: 0,
        health_restore,
        stamina_restore,
        hunger_reduction,
        thirst_reduction,
        preparation_time_ms: 0,
        requires_cooking: false,
        cooked_item_id: 0,
        crafting_recipe_registered: false,
        is_perishable: false,
        spoil_time_ms: 0,
        buff_id: 0,
        buff_duration: 0.0,
        weight: 0.1,
        stack_size: 64,
        enabled: true,
    });
    clog!(DEBUG, c"Added food item: %s (ID: %u)", name, item_id);

    // Keep the item database in sync. Its name and description point at the
    // food table, which does not move while the system is initialized.
    let index = st.items.len() - 1;
    let food = &st.items[index];
    let flags = ITEM_FLAG_CONSUMABLE
        | if food.stack_size > 1 {
            ITEM_FLAG_STACKABLE
        } else {
            0
        };
    let item_def = Item {
        id: food.item_id,
        name: food.name.as_ptr(),
        description: food.description.as_ptr(),
        icon_path: ptr::null(),
        item_type: ITEM_TYPE_CONSUMABLE,
        rarity: 0,
        flags,
        max_stack_size: food.stack_size,
        weight: food.weight,
        sell_value: 10,
        max_durability: 0,
        data: ItemData {
            consumable: ConsumableData {
                healing: food.health_restore,
                mana_restore: 0.0,
                duration: 0.0,
            },
        },
    };
    // SAFETY: the name and description are NUL-terminated and outlive the
    // registration, per the comment above.
    unsafe { item_database_register(&item_def) };
    item_id
}

/// `food_add_nutrient`.
#[unsafe(no_mangle)]
pub extern "C" fn food_add_nutrient(item_id: u32, r#type: u32, amount: f32, quality: f32) -> bool {
    let mut st = state();
    if !st.initialized {
        return false;
    }
    let Some(index) = food_index(&st, item_id) else {
        return false;
    };
    let food = &mut st.items[index];
    if food.nutrient_count as usize >= MAX_NUTRIENTS {
        return false;
    }
    food.nutrients[food.nutrient_count as usize] = NutrientValue {
        r#type,
        amount,
        quality,
    };
    food.nutrient_count += 1;
    clog!(
        DEBUG,
        c"Added nutrient to food %u: type %u, amount %.2f, quality %.2f",
        item_id,
        r#type,
        amount as f64,
        quality as f64
    );
    true
}

/// `food_set_preparation`.
#[unsafe(no_mangle)]
pub extern "C" fn food_set_preparation(
    item_id: u32,
    requires_cooking: bool,
    prep_time_ms: u32,
    is_perishable: bool,
    spoil_time_ms: u32,
) -> bool {
    let mut st = state();
    if !st.initialized {
        return false;
    }
    let Some(index) = food_index(&st, item_id) else {
        return false;
    };
    let food = &mut st.items[index];
    food.requires_cooking = requires_cooking;
    food.preparation_time_ms = prep_time_ms;
    food.is_perishable = is_perishable;
    food.spoil_time_ms = spoil_time_ms;
    let yes_no = |b: bool| if b { c"yes" } else { c"no" };
    clog!(
        DEBUG,
        c"Set preparation for food %u: cooking=%s, prep_time=%u, perishable=%s, spoil_time=%u",
        item_id,
        yes_no(requires_cooking).as_ptr(),
        prep_time_ms,
        yes_no(is_perishable).as_ptr(),
        spoil_time_ms
    );
    true
}

/// `food_set_buff`.
#[unsafe(no_mangle)]
pub extern "C" fn food_set_buff(item_id: u32, buff_id: u32, duration: f32) -> bool {
    let mut st = state();
    if !st.initialized {
        return false;
    }
    let Some(index) = food_index(&st, item_id) else {
        return false;
    };
    let food = &mut st.items[index];
    food.buff_id = buff_id;
    food.buff_duration = duration;
    clog!(
        DEBUG,
        c"Set buff for food %u: buff_id=%u, duration=%.1f",
        item_id,
        buff_id,
        duration as f64
    );
    true
}

/// `food_consume_item`.
#[unsafe(no_mangle)]
pub extern "C" fn food_consume_item(player_id: u32, item_id: u32, quantity: u32) -> bool {
    let mut st = state();
    if !st.initialized || quantity == 0 {
        return false;
    }
    let Some(food_i) = food_index(&st, item_id) else {
        return false;
    };
    if !st.items[food_i].enabled {
        return false;
    }
    let Some(n) = nutrition_index(&mut st, player_id) else {
        return false;
    };
    for _ in 0..quantity {
        let (health, stamina) = {
            let food = &st.items[food_i];
            (food.health_restore, food.stamina_restore)
        };
        {
            let nutrition = &mut st.nutrition[n];
            nutrition.health_bonus += health;
            nutrition.stamina_bonus += stamina;
            nutrition.is_hungry = false;
            nutrition.is_thirsty = false;
        }
        apply_nutrients(&mut st, player_id, food_i);
        // SAFETY: a C call with no arguments; the engine provides the clock.
        let now_ms = unsafe { get_current_time_ms() };
        let calories = calculate_calories(&st.items[food_i]);
        let food = &st.items[food_i];
        let buff_id = food.buff_id;
        let buff_duration = food.buff_duration;
        let nutrition = &mut st.nutrition[n];
        nutrition.last_meal_time = (now_ms as f32) / 1000.0;
        nutrition.total_calories_consumed += calories;
        if buff_id != 0 {
            clog!(
                DEBUG,
                c"Applied buff %u to player %u for %.1f seconds",
                buff_id,
                player_id,
                buff_duration as f64
            );
        }
    }
    let name = st.items[food_i].name.as_ptr();
    clog!(
        INFO,
        c"Player %u consumed %u x %s",
        player_id,
        quantity,
        name
    );
    true
}

/// `food_cook_item`.
#[unsafe(no_mangle)]
pub extern "C" fn food_cook_item(player_id: u32, raw_item_id: u32, cooked_item_id: u32) -> bool {
    let st = state();
    if !st.initialized {
        return false;
    }
    let (Some(raw), Some(cooked)) = (
        food_index(&st, raw_item_id),
        food_index(&st, cooked_item_id),
    ) else {
        return false;
    };
    if !st.items[raw].requires_cooking {
        return false;
    }
    let raw_name = st.items[raw].name.as_ptr();
    let cooked_name = st.items[cooked].name.as_ptr();
    clog!(
        INFO,
        c"Player %u cooked %s into %s",
        player_id,
        raw_name,
        cooked_name
    );
    true
}

/// `food_set_cooking_result`.
#[unsafe(no_mangle)]
pub extern "C" fn food_set_cooking_result(raw_item_id: u32, cooked_item_id: u32) -> bool {
    let mut st = state();
    if !st.initialized {
        return false;
    }
    let Some(index) = food_index(&st, raw_item_id) else {
        return false;
    };
    let raw = &mut st.items[index];
    raw.cooked_item_id = cooked_item_id;
    clog!(
        DEBUG,
        c"Set cooking result for %s (ID: %u) to ID: %u",
        raw.name.as_ptr(),
        raw_item_id,
        cooked_item_id
    );
    if raw.requires_cooking {
        register_furnace_recipe(raw);
    }
    true
}

/// `food_register_furnace_recipes`.
#[unsafe(no_mangle)]
pub extern "C" fn food_register_furnace_recipes() {
    let mut st = state();
    if !st.initialized {
        return;
    }
    let mut count = 0u32;
    for food in st.items.iter_mut() {
        if food.requires_cooking && food.cooked_item_id != 0 && register_furnace_recipe(food) {
            count += 1;
        }
    }
    clog!(
        INFO,
        c"Registered %u furnace recipes from food system",
        count
    );
}

/// `food_set_cooking_recipe`.
#[unsafe(no_mangle)]
pub extern "C" fn food_set_cooking_recipe(
    raw_item_id: u32,
    cooked_item_id: u32,
    station_type: u32,
    cook_time_ms: u32,
) -> bool {
    let mut st = state();
    if !st.initialized {
        return false;
    }
    let (Some(raw), Some(cooked)) = (
        food_index(&st, raw_item_id),
        food_index(&st, cooked_item_id),
    ) else {
        clog_game!(ERROR, c"Cannot create cooking recipe: food items not found");
        return false;
    };
    {
        let food = &mut st.items[raw];
        food.requires_cooking = true;
        food.cooked_item_id = cooked_item_id;
        food.preparation_time_ms = cook_time_ms;
    }
    let recipe_name = cook_recipe_name(&st.items[raw].name);
    // SAFETY: `recipe_name` is NUL-terminated.
    let recipe_id =
        unsafe { crafting_add_recipe(recipe_name.as_ptr(), cook_time_ms, station_type, 1, 5.0) };
    if recipe_id == 0 {
        let raw_name = st.items[raw].name.as_ptr();
        clog_game!(ERROR, c"Failed to create cooking recipe for %s", raw_name);
        return false;
    }
    if !crafting_add_recipe_ingredient(recipe_id, raw_item_id, 1, true) {
        clog_game!(
            ERROR,
            c"Failed to add ingredient to cooking recipe %u",
            recipe_id
        );
        return false;
    }
    if !crafting_add_recipe_result(recipe_id, cooked_item_id, 1, 1.0) {
        clog_game!(
            ERROR,
            c"Failed to add result to cooking recipe %u",
            recipe_id
        );
        return false;
    }
    crafting_discover_recipe(recipe_id);
    st.items[raw].crafting_recipe_registered = true;
    let raw_name = st.items[raw].name.as_ptr();
    let cooked_name = st.items[cooked].name.as_ptr();
    clog_game!(
        DEBUG,
        c"Created cooking recipe %u: %s -> %s",
        recipe_id,
        raw_name,
        cooked_name
    );
    true
}

/// `food_update_player`.
#[unsafe(no_mangle)]
pub extern "C" fn food_update_player(player_id: u32, delta_time: f32) {
    let mut st = state();
    if !st.initialized {
        return;
    }
    let Some(n) = nutrition_index(&mut st, player_id) else {
        return;
    };
    update_nutrition_status(&mut st, player_id, delta_time);
    let nutrition = &mut st.nutrition[n];
    nutrition.health_bonus = calculate_nutrition_bonus(nutrition);
    nutrition.stamina_bonus = nutrition.health_bonus * 0.8;
}

/// `food_set_activity_level`.
#[unsafe(no_mangle)]
pub extern "C" fn food_set_activity_level(player_id: u32, activity_multiplier: f32) {
    let mut st = state();
    if !st.initialized {
        return;
    }
    let Some(n) = nutrition_index(&mut st, player_id) else {
        return;
    };
    st.nutrition[n].activity_multiplier = activity_multiplier;
    clog!(
        DEBUG,
        c"Set activity level for player %u: %.2f",
        player_id,
        activity_multiplier as f64
    );
}

/// `food_set_metabolism`.
#[unsafe(no_mangle)]
pub extern "C" fn food_set_metabolism(player_id: u32, metabolism_rate: f32) {
    let mut st = state();
    if !st.initialized {
        return;
    }
    let Some(n) = nutrition_index(&mut st, player_id) else {
        return;
    };
    st.nutrition[n].metabolism_rate = metabolism_rate;
    clog!(
        DEBUG,
        c"Set metabolism rate for player %u: %.2f",
        player_id,
        metabolism_rate as f64
    );
}

/// `food_is_spoiled`.
#[unsafe(no_mangle)]
pub extern "C" fn food_is_spoiled(item_id: u32, creation_time_ms: u32) -> bool {
    let st = state();
    if !st.initialized {
        return false;
    }
    let Some(index) = food_index(&st, item_id) else {
        return false;
    };
    let food = &st.items[index];
    if !food.is_perishable {
        return false;
    }
    // SAFETY: a C call with no arguments; the engine provides the clock.
    let current_time = unsafe { get_current_time_ms() } as u32;
    let age = current_time.wrapping_sub(creation_time_ms);
    age >= food.spoil_time_ms
}

/// `food_get_nutrition_level`.
#[unsafe(no_mangle)]
pub extern "C" fn food_get_nutrition_level(player_id: u32, nutrient_type: u32) -> f32 {
    let mut st = state();
    if !st.initialized {
        return 0.0;
    }
    let Some(n) = nutrition_index(&mut st, player_id) else {
        return 0.0;
    };
    if nutrient_type as usize >= MAX_NUTRIENTS {
        return 0.0;
    }
    st.nutrition[n].nutrient_levels[nutrient_type as usize]
}

/// `food_get_nutrition_status`. NULL out-pointers are skipped.
///
/// # Safety
///
/// Each out-pointer must be NULL or writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn food_get_nutrition_status(
    player_id: u32,
    is_hungry: *mut bool,
    is_thirsty: *mut bool,
    is_overfed: *mut bool,
    health_bonus: *mut f32,
    stamina_bonus: *mut f32,
) {
    let mut st = state();
    if !st.initialized {
        return;
    }
    let Some(n) = nutrition_index(&mut st, player_id) else {
        return;
    };
    let nutrition = st.nutrition[n];
    // SAFETY: each non-NULL out-pointer is writable, per the caller.
    unsafe {
        if let Some(p) = is_hungry.as_mut() {
            *p = nutrition.is_hungry;
        }
        if let Some(p) = is_thirsty.as_mut() {
            *p = nutrition.is_thirsty;
        }
        if let Some(p) = is_overfed.as_mut() {
            *p = nutrition.is_overfed;
        }
        if let Some(p) = health_bonus.as_mut() {
            *p = nutrition.health_bonus;
        }
        if let Some(p) = stamina_bonus.as_mut() {
            *p = nutrition.stamina_bonus;
        }
    }
}

/// `food_get_item`: the food with `item_id`, or NULL.
#[unsafe(no_mangle)]
pub extern "C" fn food_get_item(item_id: u32) -> *const FoodItem {
    let st = state();
    match food_index(&st, item_id) {
        Some(index) => &st.items[index] as *const FoodItem,
        None => ptr::null(),
    }
}

/// `food_get_all_items`.
///
/// # Safety
///
/// `items` and `item_count` must be NULL or writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn food_get_all_items(items: *mut *const FoodItem, item_count: *mut u32) {
    let st = state();
    if !st.initialized || items.is_null() || item_count.is_null() {
        return;
    }
    // SAFETY: the caller's out-pointers are writable.
    unsafe {
        *items = st.items.as_ptr();
        *item_count = st.items.len() as u32;
    }
}
