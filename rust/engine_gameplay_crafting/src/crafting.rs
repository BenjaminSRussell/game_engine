//! Crafting recipes, stations and the crafting grid, ported from
//! `src/engine/gameplay/crafting_system.c`.
//!
//! The C file keeps one global table: up to 1024 recipes and 64 stations. The
//! `recipe_t` and `crafting_station_t` types are opaque in the header, so the
//! Rust structs need no C layout. The tables are reserved once at
//! `crafting_init` and never grow past their limits, so the pointers the
//! getters return stay valid until `crafting_shutdown`.

use core::ffi::{CStr, c_char};
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::c::{RAND_MAX, clog, get_current_time_ms, rand};

/// `MAX_RECIPES`.
const MAX_RECIPES: usize = 1024;
/// `MAX_INGREDIENTS_PER_RECIPE`.
const MAX_INGREDIENTS_PER_RECIPE: usize = 8;
/// `MAX_RESULTS_PER_RECIPE`.
const MAX_RESULTS_PER_RECIPE: usize = 4;
/// `MAX_CRAFTING_STATIONS`.
const MAX_CRAFTING_STATIONS: usize = 64;
/// `RECIPE_NAME_LENGTH`: names are cut to 63 bytes plus the NUL.
const RECIPE_NAME_LENGTH: usize = 64;

/// `ingredient_t`.
#[derive(Clone, Copy)]
#[allow(
    missing_docs,
    reason = "fields mirror the C struct and are documented there"
)]
pub struct Ingredient {
    pub item_id: u32,
    pub quantity: u32,
    /// False for an optional ingredient.
    pub required: bool,
}

/// `crafting_result_t`.
#[derive(Clone, Copy)]
#[allow(
    missing_docs,
    reason = "fields mirror the C struct and are documented there"
)]
pub struct CraftResult {
    pub item_id: u32,
    pub quantity: u32,
    /// Chance from 0.0 to 1.0.
    pub probability: f32,
}

/// `recipe_t`.
#[allow(
    missing_docs,
    reason = "fields mirror the C struct and are documented there"
)]
pub struct Recipe {
    pub recipe_id: u32,
    pub name: [c_char; RECIPE_NAME_LENGTH],
    pub ingredients: [Ingredient; MAX_INGREDIENTS_PER_RECIPE],
    pub ingredient_count: u32,
    pub results: [CraftResult; MAX_RESULTS_PER_RECIPE],
    pub result_count: u32,
    pub crafting_time_ms: u32,
    pub required_station_type: u32,
    pub skill_level_required: u32,
    pub skill_xp_reward: f32,
    pub enabled: bool,
    pub discovered: bool,
}

/// `crafting_station_t`.
#[allow(
    missing_docs,
    reason = "fields mirror the C struct and are documented there"
)]
pub struct Station {
    pub station_id: u32,
    pub station_type: u32,
    pub entity_id: u32,
    pub grid_width: u32,
    pub grid_height: u32,
    /// Item id per grid slot.
    pub grid_items: Vec<u32>,
    /// Quantity per grid slot.
    pub grid_quantities: Vec<u32>,
    pub is_active: bool,
    pub current_recipe_id: u32,
    pub crafting_progress: u32,
    pub crafting_start_time: u32,
}

/// `crafting_system_t`: the global table, behind one lock.
struct State {
    initialized: bool,
    recipes: Vec<Recipe>,
    stations: Vec<Station>,
    next_recipe_id: u32,
    next_station_id: u32,
}

static STATE: Mutex<State> = Mutex::new(State {
    initialized: false,
    recipes: Vec::new(),
    stations: Vec::new(),
    next_recipe_id: 0,
    next_station_id: 0,
});

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The position of recipe `recipe_id` in the table.
fn recipe_index(st: &State, recipe_id: u32) -> Option<usize> {
    st.recipes.iter().position(|r| r.recipe_id == recipe_id)
}

/// The position of station `station_id` in the table.
fn station_index(st: &State, station_id: u32) -> Option<usize> {
    st.stations.iter().position(|s| s.station_id == station_id)
}

/// `recipe_can_be_crafted`: always true, as in C (no inventory yet).
fn recipe_can_be_crafted(recipe: &Recipe, player_id: u32) -> bool {
    clog!(
        DEBUG,
        c"Checking if recipe %u can be crafted by player %u",
        recipe.recipe_id,
        player_id
    );
    true
}

/// `check_grid_recipe`: whether the grid holds every required ingredient.
fn check_grid_recipe(station: &Station, recipe: &Recipe) -> bool {
    let grid_size = (station.grid_width * station.grid_height) as usize;
    let mut temp: Vec<u32> = station.grid_quantities[..grid_size].to_vec();
    for ingredient in &recipe.ingredients[..recipe.ingredient_count as usize] {
        if !ingredient.required {
            continue;
        }
        let mut remaining = ingredient.quantity;
        for j in 0..grid_size {
            if remaining == 0 {
                break;
            }
            if station.grid_items[j] == ingredient.item_id && temp[j] > 0 {
                let use_quantity = remaining.min(temp[j]);
                temp[j] -= use_quantity;
                remaining -= use_quantity;
            }
        }
        if remaining > 0 {
            return false;
        }
    }
    true
}

/// `crafting_init`.
#[unsafe(no_mangle)]
pub extern "C" fn crafting_init() -> bool {
    let mut st = state();
    if st.initialized {
        return true;
    }
    st.recipes = Vec::with_capacity(MAX_RECIPES);
    st.stations = Vec::with_capacity(MAX_CRAFTING_STATIONS);
    st.next_recipe_id = 1;
    st.next_station_id = 1;
    st.initialized = true;
    clog!(INFO, c"Crafting system initialized");
    true
}

/// `crafting_shutdown`.
#[unsafe(no_mangle)]
pub extern "C" fn crafting_shutdown() {
    let mut st = state();
    if !st.initialized {
        return;
    }
    st.recipes = Vec::new();
    st.stations = Vec::new();
    st.next_recipe_id = 0;
    st.next_station_id = 0;
    st.initialized = false;
    clog!(INFO, c"Crafting system shutdown");
}

/// `crafting_add_recipe`: returns the new recipe id, or 0.
///
/// # Safety
///
/// `name` must be NULL or a NUL-terminated string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn crafting_add_recipe(
    name: *const c_char,
    crafting_time_ms: u32,
    required_station_type: u32,
    skill_level_required: u32,
    skill_xp_reward: f32,
) -> u32 {
    let mut st = state();
    if !st.initialized || name.is_null() || st.recipes.len() >= MAX_RECIPES {
        return 0;
    }
    let recipe_id = st.next_recipe_id;
    st.next_recipe_id += 1;
    let mut buf = [0 as c_char; RECIPE_NAME_LENGTH];
    // SAFETY: `name` is NUL-terminated, per the caller.
    let bytes = unsafe { CStr::from_ptr(name) }.to_bytes();
    for (dst, &b) in buf
        .iter_mut()
        .zip(bytes.iter().take(RECIPE_NAME_LENGTH - 1))
    {
        *dst = b as c_char;
    }
    st.recipes.push(Recipe {
        recipe_id,
        name: buf,
        ingredients: [Ingredient {
            item_id: 0,
            quantity: 0,
            required: false,
        }; MAX_INGREDIENTS_PER_RECIPE],
        ingredient_count: 0,
        results: [CraftResult {
            item_id: 0,
            quantity: 0,
            probability: 0.0,
        }; MAX_RESULTS_PER_RECIPE],
        result_count: 0,
        crafting_time_ms,
        required_station_type,
        skill_level_required,
        skill_xp_reward,
        enabled: true,
        discovered: false,
    });
    clog!(DEBUG, c"Added recipe: %s (ID: %u)", name, recipe_id);
    recipe_id
}

/// `crafting_add_recipe_ingredient`.
#[unsafe(no_mangle)]
pub extern "C" fn crafting_add_recipe_ingredient(
    recipe_id: u32,
    item_id: u32,
    quantity: u32,
    required: bool,
) -> bool {
    let mut st = state();
    if !st.initialized {
        return false;
    }
    let Some(index) = recipe_index(&st, recipe_id) else {
        clog!(ERROR, c"Recipe %u not found", recipe_id);
        return false;
    };
    let recipe = &mut st.recipes[index];
    if recipe.ingredient_count as usize >= MAX_INGREDIENTS_PER_RECIPE {
        clog!(
            ERROR,
            c"Recipe %u already has maximum ingredients",
            recipe_id
        );
        return false;
    }
    recipe.ingredients[recipe.ingredient_count as usize] = Ingredient {
        item_id,
        quantity,
        required,
    };
    recipe.ingredient_count += 1;
    clog!(
        DEBUG,
        c"Added ingredient to recipe %u: item %u x%u",
        recipe_id,
        item_id,
        quantity
    );
    true
}

/// `crafting_add_recipe_result`.
#[unsafe(no_mangle)]
pub extern "C" fn crafting_add_recipe_result(
    recipe_id: u32,
    item_id: u32,
    quantity: u32,
    probability: f32,
) -> bool {
    let mut st = state();
    if !st.initialized {
        return false;
    }
    let Some(index) = recipe_index(&st, recipe_id) else {
        clog!(ERROR, c"Recipe %u not found", recipe_id);
        return false;
    };
    let recipe = &mut st.recipes[index];
    if recipe.result_count as usize >= MAX_RESULTS_PER_RECIPE {
        clog!(ERROR, c"Recipe %u already has maximum results", recipe_id);
        return false;
    }
    recipe.results[recipe.result_count as usize] = CraftResult {
        item_id,
        quantity,
        probability,
    };
    recipe.result_count += 1;
    clog!(
        DEBUG,
        c"Added result to recipe %u: item %u x%u (%.1f%% chance)",
        recipe_id,
        item_id,
        quantity,
        (probability * 100.0f32) as f64
    );
    true
}

/// `crafting_add_station`: returns the new station id, or 0.
#[unsafe(no_mangle)]
pub extern "C" fn crafting_add_station(
    station_type: u32,
    entity_id: u32,
    grid_width: u32,
    grid_height: u32,
) -> u32 {
    let mut st = state();
    if !st.initialized || st.stations.len() >= MAX_CRAFTING_STATIONS {
        return 0;
    }
    let station_id = st.next_station_id;
    st.next_station_id += 1;
    let grid_size = grid_width.wrapping_mul(grid_height) as usize;
    st.stations.push(Station {
        station_id,
        station_type,
        entity_id,
        grid_width,
        grid_height,
        grid_items: vec![0; grid_size],
        grid_quantities: vec![0; grid_size],
        is_active: false,
        current_recipe_id: 0,
        crafting_progress: 0,
        crafting_start_time: 0,
    });
    clog!(
        DEBUG,
        c"Added crafting station %u (type %u) for entity %u",
        station_id,
        station_type,
        entity_id
    );
    station_id
}

/// `crafting_set_station_item`.
#[unsafe(no_mangle)]
pub extern "C" fn crafting_set_station_item(
    station_id: u32,
    grid_x: u32,
    grid_y: u32,
    item_id: u32,
    quantity: u32,
) -> bool {
    let mut st = state();
    if !st.initialized {
        return false;
    }
    let Some(index) = station_index(&st, station_id) else {
        clog!(ERROR, c"Station %u not found", station_id);
        return false;
    };
    let station = &mut st.stations[index];
    if grid_x >= station.grid_width || grid_y >= station.grid_height {
        clog!(
            ERROR,
            c"Grid position (%u,%u) out of bounds for station %u",
            grid_x,
            grid_y,
            station_id
        );
        return false;
    }
    let slot = (grid_y * station.grid_width + grid_x) as usize;
    station.grid_items[slot] = item_id;
    station.grid_quantities[slot] = quantity;
    clog!(
        DEBUG,
        c"Set item %u x%u at station %u grid (%u,%u)",
        item_id,
        quantity,
        station_id,
        grid_x,
        grid_y
    );
    true
}

/// `crafting_find_matching_recipe`: the first enabled recipe for the
/// station's type whose required ingredients are on the grid, or 0.
#[unsafe(no_mangle)]
pub extern "C" fn crafting_find_matching_recipe(station_id: u32) -> u32 {
    let st = state();
    if !st.initialized {
        return 0;
    }
    let Some(s_index) = station_index(&st, station_id) else {
        clog!(ERROR, c"Station %u not found", station_id);
        return 0;
    };
    let station = &st.stations[s_index];
    for recipe in &st.recipes {
        if !recipe.enabled || recipe.required_station_type != station.station_type {
            continue;
        }
        if check_grid_recipe(station, recipe) {
            clog!(
                DEBUG,
                c"Found matching recipe %u for station %u",
                recipe.recipe_id,
                station_id
            );
            return recipe.recipe_id;
        }
    }
    0
}

/// `crafting_start_crafting`.
#[unsafe(no_mangle)]
pub extern "C" fn crafting_start_crafting(station_id: u32, recipe_id: u32, player_id: u32) -> bool {
    let mut st = state();
    if !st.initialized {
        return false;
    }
    let s_index = station_index(&st, station_id);
    let r_index = recipe_index(&st, recipe_id);
    let (Some(s_index), Some(r_index)) = (s_index, r_index) else {
        clog!(
            ERROR,
            c"Station %u or recipe %u not found",
            station_id,
            recipe_id
        );
        return false;
    };
    if st.stations[s_index].is_active {
        clog!(ERROR, c"Station %u is already crafting", station_id);
        return false;
    }
    if !recipe_can_be_crafted(&st.recipes[r_index], player_id) {
        clog!(
            ERROR,
            c"Player %u cannot craft recipe %u",
            player_id,
            recipe_id
        );
        return false;
    }
    // SAFETY: a C call with no arguments; the engine provides the clock.
    let now = unsafe { get_current_time_ms() } as u32;
    let station = &mut st.stations[s_index];
    station.is_active = true;
    station.current_recipe_id = recipe_id;
    station.crafting_progress = 0;
    station.crafting_start_time = now;
    clog!(
        DEBUG,
        c"Started crafting recipe %u at station %u for player %u",
        recipe_id,
        station_id,
        player_id
    );
    true
}

/// `give_results`: rolls each result and awards the XP. Player 0 is the
/// placeholder player of `crafting_update`, as in C.
fn give_results(recipe: &Recipe, player_id: u32) {
    for result in &recipe.results[..recipe.result_count as usize] {
        // SAFETY: `rand` has no preconditions.
        let roll = unsafe { rand() } as f32 / RAND_MAX;
        if roll < result.probability {
            clog!(
                DEBUG,
                c"Giving item %u x%u to player %u from recipe %u (probability: %.1f%%)",
                result.item_id,
                result.quantity,
                player_id,
                recipe.recipe_id,
                (result.probability * 100.0f32) as f64
            );
        } else {
            clog!(
                DEBUG,
                c"Item %u skipped for player %u (failed probability check: %.1f%%)",
                result.item_id,
                player_id,
                (result.probability * 100.0f32) as f64
            );
        }
    }
    if recipe.skill_xp_reward > 0.0 {
        clog!(
            DEBUG,
            c"Awarding %.1f crafting XP to player %u from recipe %u",
            recipe.skill_xp_reward as f64,
            player_id,
            recipe.recipe_id
        );
    }
}

/// `consume_ingredients`: logs each ingredient (inventory is not wired yet).
fn consume_ingredients(recipe: &Recipe, player_id: u32) {
    for ingredient in &recipe.ingredients[..recipe.ingredient_count as usize] {
        clog!(
            DEBUG,
            c"Consuming item %u x%u from player %u inventory",
            ingredient.item_id,
            ingredient.quantity,
            player_id
        );
    }
}

/// `crafting_update`: advances every active station to `current_time_ms`.
#[unsafe(no_mangle)]
pub extern "C" fn crafting_update(current_time_ms: u32) -> bool {
    let mut st = state();
    if !st.initialized {
        return false;
    }
    let State {
        recipes, stations, ..
    } = &mut *st;
    for station in stations.iter_mut() {
        if !station.is_active {
            continue;
        }
        let Some(recipe) = recipes
            .iter()
            .find(|r| r.recipe_id == station.current_recipe_id)
        else {
            clog!(
                ERROR,
                c"Recipe %u not found for active station %u",
                station.current_recipe_id,
                station.station_id
            );
            station.is_active = false;
            continue;
        };
        let elapsed = current_time_ms.wrapping_sub(station.crafting_start_time);
        station.crafting_progress = elapsed;
        if elapsed >= recipe.crafting_time_ms {
            let player_id = 0;
            consume_ingredients(recipe, player_id);
            give_results(recipe, player_id);
            let grid_size = (station.grid_width * station.grid_height) as usize;
            station.grid_items[..grid_size].fill(0);
            station.grid_quantities[..grid_size].fill(0);
            station.is_active = false;
            station.current_recipe_id = 0;
            station.crafting_progress = 0;
            clog!(
                DEBUG,
                c"Completed crafting recipe %u at station %u",
                recipe.recipe_id,
                station.station_id
            );
        }
    }
    true
}

/// `crafting_cancel_crafting`.
#[unsafe(no_mangle)]
pub extern "C" fn crafting_cancel_crafting(station_id: u32) -> bool {
    let mut st = state();
    if !st.initialized {
        return false;
    }
    let Some(index) = st
        .stations
        .iter()
        .position(|s| s.station_id == station_id && s.is_active)
    else {
        return false;
    };
    let station = &mut st.stations[index];
    station.is_active = false;
    station.current_recipe_id = 0;
    station.crafting_progress = 0;
    clog!(DEBUG, c"Cancelled crafting at station %u", station_id);
    true
}

/// `crafting_get_recipe`: the recipe with `recipe_id`, or NULL.
#[unsafe(no_mangle)]
pub extern "C" fn crafting_get_recipe(recipe_id: u32) -> *const Recipe {
    let st = state();
    if !st.initialized {
        return core::ptr::null();
    }
    match recipe_index(&st, recipe_id) {
        Some(index) => &st.recipes[index] as *const Recipe,
        None => core::ptr::null(),
    }
}

/// `crafting_get_station`: the station with `station_id`, or NULL.
#[unsafe(no_mangle)]
pub extern "C" fn crafting_get_station(station_id: u32) -> *const Station {
    let st = state();
    if !st.initialized {
        return core::ptr::null();
    }
    match station_index(&st, station_id) {
        Some(index) => &st.stations[index] as *const Station,
        None => core::ptr::null(),
    }
}

/// `crafting_get_all_recipes`.
///
/// # Safety
///
/// `recipes` and `recipe_count` must be NULL or writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn crafting_get_all_recipes(
    recipes: *mut *const Recipe,
    recipe_count: *mut u32,
) {
    let st = state();
    if !st.initialized || recipes.is_null() || recipe_count.is_null() {
        return;
    }
    // SAFETY: the caller's out-pointers are writable.
    unsafe {
        *recipes = st.recipes.as_ptr();
        *recipe_count = st.recipes.len() as u32;
    }
}

/// `crafting_get_recipes_by_station`: the table, and how many enabled
/// recipes match `station_type`.
///
/// # Safety
///
/// `recipes` and `recipe_count` must be NULL or writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn crafting_get_recipes_by_station(
    station_type: u32,
    recipes: *mut *const Recipe,
    recipe_count: *mut u32,
) {
    let st = state();
    if !st.initialized || recipes.is_null() || recipe_count.is_null() {
        return;
    }
    let count = st
        .recipes
        .iter()
        .filter(|r| r.required_station_type == station_type && r.enabled)
        .count();
    // SAFETY: the caller's out-pointers are writable.
    unsafe {
        *recipes = st.recipes.as_ptr();
        *recipe_count = count as u32;
    }
}

/// `crafting_discover_recipe`.
#[unsafe(no_mangle)]
pub extern "C" fn crafting_discover_recipe(recipe_id: u32) -> bool {
    let mut st = state();
    if !st.initialized {
        return false;
    }
    match recipe_index(&st, recipe_id) {
        Some(index) => {
            st.recipes[index].discovered = true;
            clog!(DEBUG, c"Discovered recipe %u", recipe_id);
            true
        }
        None => false,
    }
}

/// `crafting_station_is_active`.
#[unsafe(no_mangle)]
pub extern "C" fn crafting_station_is_active(station_id: u32) -> bool {
    let st = state();
    if !st.initialized {
        return false;
    }
    station_index(&st, station_id).is_some_and(|i| st.stations[i].is_active)
}

/// `crafting_recipe_get_name`: copies the name into `buffer` cut to
/// `buffer_size - 1` bytes, as `strncpy` does, and NUL-terminates it.
///
/// # Safety
///
/// `buffer` must be NULL or writable for `buffer_size` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn crafting_recipe_get_name(
    recipe_id: u32,
    buffer: *mut c_char,
    buffer_size: u32,
) -> bool {
    let st = state();
    if !st.initialized || buffer.is_null() || buffer_size == 0 {
        return false;
    }
    let Some(index) = recipe_index(&st, recipe_id) else {
        return false;
    };
    let name = st.recipes[index].name;
    let n = (buffer_size - 1) as usize;
    // SAFETY: the caller guarantees `buffer_size` writable bytes.
    let out = unsafe { core::slice::from_raw_parts_mut(buffer, buffer_size as usize) };
    for (i, slot) in out.iter_mut().take(n).enumerate() {
        *slot = if i < RECIPE_NAME_LENGTH { name[i] } else { 0 };
    }
    out[n] = 0;
    true
}

/// `crafting_recipe_get_primary`: the first ingredient and result, the
/// station type, the time and the discovered flag. NULL out-pointers are
/// skipped.
///
/// # Safety
///
/// Each out-pointer must be NULL or writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn crafting_recipe_get_primary(
    recipe_id: u32,
    ingredient_id: *mut u32,
    ingredient_quantity: *mut u32,
    result_id: *mut u32,
    result_quantity: *mut u32,
    station_type: *mut u32,
    crafting_time_ms: *mut u32,
    discovered: *mut bool,
) -> bool {
    let st = state();
    if !st.initialized {
        return false;
    }
    let Some(index) = recipe_index(&st, recipe_id) else {
        return false;
    };
    let r = &st.recipes[index];
    let first_ing = (r.ingredient_count > 0).then(|| r.ingredients[0]);
    let first_res = (r.result_count > 0).then(|| r.results[0]);
    // SAFETY: each non-NULL out-pointer is writable, per the caller.
    unsafe {
        if let Some(p) = ingredient_id.as_mut() {
            *p = first_ing.map_or(0, |i| i.item_id);
        }
        if let Some(p) = ingredient_quantity.as_mut() {
            *p = first_ing.map_or(0, |i| i.quantity);
        }
        if let Some(p) = result_id.as_mut() {
            *p = first_res.map_or(0, |x| x.item_id);
        }
        if let Some(p) = result_quantity.as_mut() {
            *p = first_res.map_or(0, |x| x.quantity);
        }
        if let Some(p) = station_type.as_mut() {
            *p = r.required_station_type;
        }
        if let Some(p) = crafting_time_ms.as_mut() {
            *p = r.crafting_time_ms;
        }
        if let Some(p) = discovered.as_mut() {
            *p = r.discovered;
        }
    }
    true
}
