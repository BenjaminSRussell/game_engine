//! Unit tests for the crafting table. They check the behaviour of
//! `src/engine/gameplay/crafting_system.c`: ids, the limits, grid matching,
//! timed completion, cancelling, and the name and primary-field getters. The
//! logger and clock are the stubs in `lib.rs`.

use core::ffi::{CStr, c_char};
use core::ptr;
use core::sync::atomic::Ordering;

use crate::crafting::{
    crafting_add_recipe, crafting_add_recipe_ingredient, crafting_add_recipe_result,
    crafting_add_station, crafting_cancel_crafting, crafting_discover_recipe,
    crafting_find_matching_recipe, crafting_get_recipe, crafting_init, crafting_recipe_get_name,
    crafting_recipe_get_primary, crafting_set_station_item, crafting_shutdown,
    crafting_start_crafting, crafting_station_is_active, crafting_update,
};
use crate::test_stubs::{NOW_MS, serial};

const STATION_WORKBENCH: u32 = 1;

/// Starts from a fresh table.
fn reset() {
    crafting_shutdown();
    assert!(crafting_init());
}

/// A recipe for `name` that needs 2 of item 5 at a workbench, taking
/// `time_ms`, with one result (item 9, certain).
fn workbench_recipe(name: &CStr, time_ms: u32) -> u32 {
    let id = unsafe { crafting_add_recipe(name.as_ptr(), time_ms, STATION_WORKBENCH, 1, 0.0) };
    assert_ne!(id, 0);
    assert!(crafting_add_recipe_ingredient(id, 5, 2, true));
    assert!(crafting_add_recipe_result(id, 9, 1, 1.0));
    id
}

#[test]
fn ids_limits_and_missing_table() {
    let _guard = serial();
    crafting_shutdown();
    assert_eq!(
        unsafe { crafting_add_recipe(c"Early".as_ptr(), 1, 0, 0, 0.0) },
        0,
        "no recipes before init"
    );
    reset();
    assert_eq!(unsafe { crafting_add_recipe(ptr::null(), 1, 0, 0, 0.0) }, 0);
    let a = unsafe { crafting_add_recipe(c"Bread".as_ptr(), 1, 0, 0, 0.0) };
    let b = unsafe { crafting_add_recipe(c"Stew".as_ptr(), 1, 0, 0, 0.0) };
    assert_eq!((a, b), (1, 2));

    for _ in 0..8 {
        assert!(crafting_add_recipe_ingredient(a, 1, 1, true));
    }
    assert!(
        !crafting_add_recipe_ingredient(a, 1, 1, true),
        "ninth ingredient"
    );
    assert!(
        !crafting_add_recipe_ingredient(77, 1, 1, true),
        "unknown recipe"
    );
    assert!(!crafting_add_recipe_result(77, 1, 1, 1.0));
    crafting_shutdown();
}

#[test]
fn names_are_cut_and_getters_read_the_primary_fields() {
    let _guard = serial();
    reset();
    let id = workbench_recipe(c"Iron sword", 1500);

    let mut buf = [0 as c_char; 8];
    assert!(unsafe { crafting_recipe_get_name(id, buf.as_mut_ptr(), buf.len() as u32) });
    assert_eq!(
        unsafe { CStr::from_ptr(buf.as_ptr()) }.to_bytes(),
        b"Iron sw"
    );
    assert!(!unsafe { crafting_recipe_get_name(id, buf.as_mut_ptr(), 0) });

    let (mut ing, mut ingq, mut res, mut resq, mut st, mut time, mut found) =
        (0u32, 0u32, 0u32, 0u32, 0u32, 0u32, true);
    assert!(unsafe {
        crafting_recipe_get_primary(
            id, &mut ing, &mut ingq, &mut res, &mut resq, &mut st, &mut time, &mut found,
        )
    });
    assert_eq!(
        (ing, ingq, res, resq, st, time, found),
        (5, 2, 9, 1, 1, 1500, false)
    );
    assert!(unsafe {
        crafting_recipe_get_primary(
            id,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
        )
    });
    assert!(crafting_discover_recipe(id));
    assert!(!crafting_get_recipe(id).is_null());
    assert!(crafting_get_recipe(99).is_null());
    crafting_shutdown();
}

#[test]
fn grid_matching_and_timed_completion() {
    let _guard = serial();
    reset();
    let recipe = workbench_recipe(c"Bandage", 1000);
    let station = crafting_add_station(STATION_WORKBENCH, 42, 2, 2);
    assert_ne!(station, 0);
    assert_eq!(crafting_find_matching_recipe(station), 0, "empty grid");

    assert!(crafting_set_station_item(station, 0, 0, 5, 1));
    assert_eq!(
        crafting_find_matching_recipe(station),
        0,
        "one is not enough"
    );
    assert!(crafting_set_station_item(station, 1, 1, 5, 1));
    assert_eq!(crafting_find_matching_recipe(station), recipe);
    assert!(
        !crafting_set_station_item(station, 2, 0, 5, 1),
        "out of the grid"
    );

    NOW_MS.store(10_000, Ordering::SeqCst);
    assert!(crafting_start_crafting(station, recipe, 3));
    assert!(crafting_station_is_active(station));
    assert!(
        !crafting_start_crafting(station, recipe, 3),
        "already crafting"
    );

    assert!(crafting_update(10_999));
    assert!(crafting_station_is_active(station), "not yet done");
    assert!(crafting_update(11_000));
    assert!(!crafting_station_is_active(station));
    assert_eq!(
        crafting_find_matching_recipe(station),
        0,
        "grid was cleared"
    );
    crafting_shutdown();
}

#[test]
fn cancel_and_unknown_station() {
    let _guard = serial();
    reset();
    let recipe = workbench_recipe(c"Torch", 500);
    let station = crafting_add_station(STATION_WORKBENCH, 1, 1, 1);
    assert!(crafting_set_station_item(station, 0, 0, 5, 2));
    assert!(!crafting_cancel_crafting(station), "not crafting");

    assert!(crafting_start_crafting(station, recipe, 1));
    assert!(crafting_cancel_crafting(station));
    assert!(!crafting_station_is_active(station));
    assert!(!crafting_start_crafting(99, recipe, 1), "unknown station");
    assert_eq!(crafting_find_matching_recipe(99), 0);
    crafting_shutdown();
}
