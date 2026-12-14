//! Replays `tests/golden/gameplay_crafting_golden.c` in Rust. The C driver
//! includes `src/engine/gameplay/crafting_system.c`, runs one scenario and
//! prints every observation; this module runs the same calls in the same
//! order and must print the same bytes.

use core::ffi::{CStr, c_char, c_uint};
use core::fmt::{Display, Write};
use core::ptr;
use core::sync::atomic::Ordering;

use crate::crafting::{
    crafting_add_recipe, crafting_add_recipe_ingredient, crafting_add_recipe_result,
    crafting_add_station, crafting_cancel_crafting, crafting_discover_recipe,
    crafting_find_matching_recipe, crafting_init, crafting_recipe_get_name,
    crafting_recipe_get_primary, crafting_set_station_item, crafting_shutdown,
    crafting_start_crafting, crafting_station_is_active, crafting_update,
};
use crate::test_stubs::{NOW_MS, serial};

/// The C golden: `tests/golden/gameplay_crafting.golden`, produced by running the C driver.
const GOLDEN: &str = include_str!("../../../tests/golden/gameplay_crafting.golden");

/// `STATION_TYPE_WORKBENCH` in `crafting_system.h`.
const STATION_WORKBENCH: u32 = 1;

unsafe extern "C" {
    /// The C library generator; the C driver seeds it with `srand(1)`.
    fn srand(seed: c_uint);
}

fn kv(out: &mut String, key: &str, value: impl Display) {
    writeln!(out, "{key} {value}").unwrap();
}

fn kb(out: &mut String, key: &str, value: bool) {
    kv(out, key, u8::from(value));
}

fn run_scenario() -> String {
    let mut out = String::new();
    // SAFETY: srand has no preconditions.
    unsafe { srand(1) };
    NOW_MS.store(0, Ordering::SeqCst);
    // The C transcript starts in a fresh process. The crafting tables are
    // process-wide, and a test that panics before its shutdown can leave them
    // initialised, so start from shutdown (a no-op when they are down).
    crafting_shutdown();

    kb(&mut out, "init", crafting_init());

    // SAFETY: the name is a NUL-terminated literal, alive for the call.
    let r1 = unsafe { crafting_add_recipe(c"plank".as_ptr(), 100, STATION_WORKBENCH, 0, 1.0) };
    kv(&mut out, "recipe_add", r1);
    kb(
        &mut out,
        "ingredient_add",
        crafting_add_recipe_ingredient(r1, 10, 2, true),
    );
    kb(
        &mut out,
        "ingredient_optional_add",
        crafting_add_recipe_ingredient(r1, 11, 1, false),
    );
    kb(
        &mut out,
        "result_add",
        crafting_add_recipe_result(r1, 20, 1, 1.0),
    );

    let s1 = crafting_add_station(STATION_WORKBENCH, 7, 3, 3);
    kv(&mut out, "station_add", s1);
    kb(
        &mut out,
        "set_item",
        crafting_set_station_item(s1, 0, 0, 10, 2),
    );
    kv(
        &mut out,
        "match_before_optional",
        crafting_find_matching_recipe(s1),
    );
    kb(
        &mut out,
        "set_optional",
        crafting_set_station_item(s1, 1, 0, 11, 1),
    );
    kv(&mut out, "match_full", crafting_find_matching_recipe(s1));

    NOW_MS.store(0, Ordering::SeqCst);
    kb(&mut out, "start", crafting_start_crafting(s1, r1, 5));
    kb(
        &mut out,
        "active_after_start",
        crafting_station_is_active(s1),
    );
    NOW_MS.store(50, Ordering::SeqCst);
    kb(&mut out, "update_mid", crafting_update(50));
    kb(&mut out, "active_mid", crafting_station_is_active(s1));
    NOW_MS.store(200, Ordering::SeqCst);
    kb(&mut out, "update_done", crafting_update(200));
    kb(&mut out, "active_done", crafting_station_is_active(s1));

    kb(&mut out, "cancel_idle", crafting_cancel_crafting(s1));

    let (mut ing_id, mut ing_q, mut res_id, mut res_q) = (0u32, 0u32, 0u32, 0u32);
    let (mut st, mut t, mut disc) = (0u32, 0u32, false);
    // SAFETY: every out-pointer is a live local of the matching type.
    let ok = unsafe {
        crafting_recipe_get_primary(
            r1,
            &mut ing_id,
            &mut ing_q,
            &mut res_id,
            &mut res_q,
            &mut st,
            &mut t,
            &mut disc,
        )
    };
    kb(&mut out, "primary_ok", ok);
    kv(&mut out, "primary_ingredient", ing_id);
    kv(&mut out, "primary_ingredient_qty", ing_q);
    kv(&mut out, "primary_result", res_id);
    kv(&mut out, "primary_result_qty", res_q);
    kv(&mut out, "primary_station", st);
    kv(&mut out, "primary_time_ms", t);
    kb(&mut out, "primary_discovered", disc);

    let mut name = [0 as c_char; 64];
    // SAFETY: the buffer is writable for its full length.
    let name_ok = unsafe { crafting_recipe_get_name(r1, name.as_mut_ptr(), name.len() as u32) };
    kb(&mut out, "name_ok", name_ok);
    // SAFETY: the name buffer is NUL-terminated by the getter.
    let name_text = unsafe { CStr::from_ptr(name.as_ptr()) }.to_str().unwrap();
    writeln!(out, "name {name_text}").unwrap();

    kb(&mut out, "discover", crafting_discover_recipe(r1));
    // SAFETY: only `discovered` is non-null; the others are skipped.
    let discovered_after = unsafe {
        crafting_recipe_get_primary(
            r1,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            &mut disc,
        )
    } && disc;
    kb(&mut out, "discovered_after", discovered_after);

    // SAFETY: every out-pointer is null, which the getter allows.
    let missing = unsafe {
        crafting_recipe_get_primary(
            9999,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
        )
    };
    kb(&mut out, "missing_recipe_primary", missing);
    kv(
        &mut out,
        "missing_match",
        crafting_find_matching_recipe(9999),
    );

    crafting_shutdown();
    writeln!(out, "end 0").unwrap();
    out
}

#[test]
fn golden_matches_c_driver() {
    let _guard = serial();
    let actual = run_scenario();
    if actual != GOLDEN {
        let first = actual
            .lines()
            .zip(GOLDEN.lines())
            .enumerate()
            .find(|(_, (a, g))| a != g);
        match first {
            Some((i, (a, g))) => panic!("golden line {} differs: rust `{a}` vs C `{g}`", i + 1),
            None => panic!(
                "golden length differs: rust {} lines, C {} lines",
                actual.lines().count(),
                GOLDEN.lines().count()
            ),
        }
    }
}

#[test]
fn golden_ignores_leftover_state() {
    let _guard = serial();
    crafting_init();
    // SAFETY: the name is a NUL-terminated literal, alive for the call.
    unsafe { crafting_add_recipe(c"left_over".as_ptr(), 1, STATION_WORKBENCH, 0, 1.0) };
    assert_eq!(run_scenario(), GOLDEN);
}
