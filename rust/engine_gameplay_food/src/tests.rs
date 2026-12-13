//! Unit tests for the food system. They check the behaviour of
//! `src/engine/gameplay/food_system.c` that the Rust port keeps: ids, the
//! nutrient table, consumption, spoilage and the item database sync. The
//! logger and the clock are the stubs in `lib.rs`.

use core::ptr;
use std::sync::atomic::Ordering;

use engine_gameplay_item::item::{item_database_get, item_database_init, item_database_shutdown};

use crate::food::{
    FoodItem, food_add_item, food_add_nutrient, food_consume_item, food_get_all_items,
    food_get_item, food_get_nutrition_level, food_is_spoiled, food_set_preparation,
    food_system_init, food_system_shutdown, food_update_player,
};
use crate::test_stubs::{NOW_MS, serial};

const PROTEIN: u32 = 0;

#[test]
fn ids_start_at_one_and_refuse_unknown_foods() {
    let _guard = serial();
    item_database_shutdown();
    assert!(item_database_init(0));
    assert!(food_system_init());
    assert!(food_system_init(), "a second init is a no-op");

    let apple = unsafe { food_add_item(c"Apple".as_ptr(), c"Crisp".as_ptr(), 5.0, 0.0, 10.0, 0.0) };
    let bread = unsafe { food_add_item(c"Bread".as_ptr(), c"Soft".as_ptr(), 0.0, 3.0, 20.0, 0.0) };
    assert_eq!((apple, bread), (1, 2));

    assert!(food_add_nutrient(apple, PROTEIN, 10.0, 1.0));
    assert!(!food_add_nutrient(99, PROTEIN, 10.0, 1.0), "unknown food");
    assert!(
        !food_set_preparation(99, true, 1000, false, 0),
        "unknown food"
    );

    assert!(food_get_item(99).is_null());
    assert_eq!(unsafe { (*food_get_item(apple)).item_id }, apple);

    let mut items: *const FoodItem = ptr::null();
    let mut count = 0u32;
    unsafe { food_get_all_items(&mut items, &mut count) };
    assert_eq!(count, 2);

    food_system_shutdown();
    item_database_shutdown();
}

#[test]
fn added_foods_are_in_the_item_database() {
    let _guard = serial();
    item_database_shutdown();
    assert!(item_database_init(0));
    assert!(food_system_init());

    let apple = unsafe { food_add_item(c"Apple".as_ptr(), c"Crisp".as_ptr(), 5.0, 0.0, 10.0, 0.0) };
    let item = item_database_get(apple);
    assert!(!item.is_null(), "the food is registered as an item");

    food_system_shutdown();
    item_database_shutdown();
}

#[test]
fn consuming_adds_nutrients_and_perishables_spoil() {
    let _guard = serial();
    item_database_shutdown();
    assert!(item_database_init(0));
    assert!(food_system_init());
    NOW_MS.store(10_000, Ordering::SeqCst);

    let apple = unsafe { food_add_item(c"Apple".as_ptr(), c"Crisp".as_ptr(), 5.0, 0.0, 10.0, 0.0) };
    assert!(food_add_nutrient(apple, PROTEIN, 10.0, 0.5));
    assert!(food_consume_item(7, apple, 2));
    assert_eq!(food_get_nutrition_level(7, PROTEIN), 10.0, "two bites of 5");
    assert!(
        !food_consume_item(7, apple, 0),
        "a zero quantity is refused"
    );

    food_update_player(7, 0.0);
    assert_eq!(
        food_get_nutrition_level(7, PROTEIN),
        10.0,
        "no time, no decay"
    );

    assert!(!food_is_spoiled(apple, 0), "not perishable yet");
    assert!(food_set_preparation(apple, false, 0, true, 1000));
    assert!(!food_is_spoiled(apple, 9_500), "young enough");
    assert!(food_is_spoiled(apple, 8_000), "old enough");

    food_system_shutdown();
    item_database_shutdown();
}
