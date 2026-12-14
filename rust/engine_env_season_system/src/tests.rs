//! Unit tests: the cases of `tests/season_system_test.c`, plus the printed
//! lines and the clamps.

use std::sync::{Mutex, MutexGuard};

use super::*;
use crate::c::test_out;

/// The clock is process-wide, so tests take turns.
static CLOCK: Mutex<()> = Mutex::new(());

fn lock() -> MutexGuard<'static, ()> {
    let guard = CLOCK.lock().unwrap_or_else(|e| e.into_inner());
    season_system_init();
    test_out::take();
    guard
}

#[test]
fn init_starts_in_spring_and_announces() {
    let _g = lock();
    season_system_update(400.0);
    season_system_init();
    assert_eq!(get_current_season(), Season::Spring);
    assert_eq!(time_in_season().to_bits(), 0.0f32.to_bits());
    assert_eq!(
        test_out::take(),
        [
            "The season has changed to Summer.",
            "Season system initialized."
        ]
    );
}

#[test]
fn ignores_non_positive_and_nan_dt() {
    let _g = lock();
    for dt in [0.0, -0.0, -5.0, f32::NAN, -f32::NAN, f32::NEG_INFINITY] {
        season_system_update(dt);
    }
    assert_eq!(get_current_season(), Season::Spring);
    assert_eq!(time_in_season().to_bits(), 0.0f32.to_bits());
    assert!(test_out::take().is_empty());
}

#[test]
fn five_minute_boundaries() {
    let _g = lock();
    season_system_update(299.0);
    assert_eq!(get_current_season(), Season::Spring);
    season_system_update(1.0);
    assert_eq!(get_current_season(), Season::Summer);

    season_system_init();
    season_system_update(301.0);
    assert_eq!(get_current_season(), Season::Summer);
    season_system_update(299.0);
    assert_eq!(get_current_season(), Season::Autumn);

    season_system_init();
    for _ in 0..3 {
        season_system_update(300.0);
    }
    assert_eq!(get_current_season(), Season::Winter);
    season_system_update(300.0);
    assert_eq!(get_current_season(), Season::Spring);
}

#[test]
fn several_seasons_in_one_tick_keep_the_remainder() {
    let _g = lock();
    season_system_update(900.0);
    assert_eq!(get_current_season(), Season::Winter);
    assert_eq!(test_out::take(), ["The season has changed to Winter."]);
    season_system_update(50.0);
    assert_eq!(get_current_season(), Season::Winter);
    season_system_update(250.0);
    assert_eq!(get_current_season(), Season::Spring);

    season_system_init();
    season_system_update(250.0);
    season_system_update(900.0);
    assert_eq!(get_current_season(), Season::Winter);
    season_system_update(50.0);
    assert_eq!(get_current_season(), Season::Spring);
}

#[test]
fn huge_dt_is_clamped_to_64_seasons() {
    let _g = lock();
    season_system_update(f32::INFINITY);
    // 64 seasons is 16 full years: back to spring, nothing left over.
    assert_eq!(get_current_season(), Season::Spring);
    assert_eq!(time_in_season().to_bits(), 0.0f32.to_bits());
    assert_eq!(test_out::take(), ["The season has changed to Spring."]);

    season_system_update(100.0);
    season_system_update(1.0e30);
    // 100 + 19200 = 19300: 64 seasons (a multiple of 4, so a clamped tick
    // always lands on the season it started in, and still announces it),
    // 100 s left.
    assert_eq!(get_current_season(), Season::Spring);
    assert_eq!(time_in_season().to_bits(), 100.0f32.to_bits());
    assert_eq!(test_out::take(), ["The season has changed to Spring."]);
}

#[test]
fn every_announcement_text() {
    let _g = lock();
    for _ in 0..4 {
        season_system_update(300.0);
    }
    assert_eq!(
        test_out::take(),
        [
            "The season has changed to Summer.",
            "The season has changed to Autumn.",
            "The season has changed to Winter.",
            "The season has changed to Spring."
        ]
    );
}

#[test]
fn season_is_c_int_sized() {
    assert_eq!(core::mem::size_of::<Season>(), 4);
}
