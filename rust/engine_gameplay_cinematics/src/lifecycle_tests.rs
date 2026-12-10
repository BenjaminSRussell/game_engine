//! Lifecycle tests for the cinematic table: create, find, shots, play, update, skip and stop. The table is one global
//! (as in the C file), so these tests take a shared lock and run one at a time.

use super::*;
use std::ffi::CString;
use std::sync::Mutex as TestMutex;

static SERIAL: TestMutex<()> = TestMutex::new(());

fn fresh() -> std::sync::MutexGuard<'static, ()> {
    let guard = SERIAL.lock().unwrap_or_else(|p| p.into_inner());
    cinematic_init();
    guard
}

fn shot(duration: f32) -> CinematicShot {
    // SAFETY: CinematicShot is plain data; all-zero is a valid value.
    let mut s: CinematicShot = unsafe { std::mem::zeroed() };
    s.duration = duration;
    s
}

fn create(name: &str) -> u32 {
    let c = CString::new(name).unwrap();
    // SAFETY: the string is NUL-terminated.
    unsafe { cinematic_create_sequence(c.as_ptr()) }
}

#[test]
fn create_returns_one_based_ids_and_find_matches_by_name() {
    let _g = fresh();
    assert_eq!(create("intro"), 1);
    assert_eq!(create("ending"), 2);
    let intro = CString::new("intro").unwrap();
    let missing = CString::new("nope").unwrap();
    // SAFETY: strings are NUL-terminated.
    unsafe {
        assert_eq!(cinematic_find_sequence(intro.as_ptr()), 1);
        assert_eq!(cinematic_find_sequence(missing.as_ptr()), 0);
        assert_eq!(
            cinematic_create_sequence(std::ptr::null()),
            0,
            "NULL name is refused"
        );
    }
}

#[test]
fn shots_add_their_duration_and_add_shot_rejects_bad_ids() {
    let _g = fresh();
    let id = create("shots");
    let s = shot(2.5);
    // SAFETY: the shot is a valid pointer for the call.
    unsafe {
        assert!(cinematic_add_shot(id, &s));
        assert!(cinematic_add_shot(id, &s));
        assert!(!cinematic_add_shot(0, &s), "id 0 is never valid");
        assert!(
            !cinematic_add_shot(id + 1, &s),
            "an id past the table is refused"
        );
        assert!(
            !cinematic_add_shot(id, std::ptr::null()),
            "a NULL shot is refused"
        );
    }
    let st = lock();
    assert_eq!(st.sequences[0].shot_count, 2);
    assert!((st.sequences[0].total_duration - 5.0).abs() < 1e-6);
}

#[test]
fn play_then_update_walks_shots_and_stops_at_the_end() {
    let _g = fresh();
    let id = create("walk");
    let s = shot(1.0);
    // SAFETY: valid pointer.
    unsafe {
        cinematic_add_shot(id, &s);
        cinematic_add_shot(id, &s);
    }
    assert!(cinematic_play_sequence(id));
    assert!(cinematic_is_playing());
    cinematic_update(1.5);
    {
        let st = lock();
        assert_eq!(
            st.sequences[0].current_shot, 1,
            "1.5 s is inside the second 1 s shot"
        );
    }
    cinematic_update(1.0);
    assert!(
        !cinematic_is_playing(),
        "past the total duration the sequence stops"
    );
}

#[test]
fn skip_respects_the_skippable_flag() {
    let _g = fresh();
    let id = create("skip");
    let s = shot(10.0);
    // SAFETY: valid pointer.
    unsafe { cinematic_add_shot(id, &s) };
    assert!(cinematic_play_sequence(id));
    cinematic_set_skippable(id, false);
    assert!(
        !cinematic_skip_sequence(),
        "a non-skippable sequence cannot be skipped"
    );
    assert!(cinematic_is_playing());
    cinematic_set_skippable(id, true);
    assert!(cinematic_skip_sequence());
    assert!(!cinematic_is_playing());
}

#[test]
fn playing_a_second_sequence_stops_the_first() {
    let _g = fresh();
    let a = create("first");
    let b = create("second");
    let s = shot(5.0);
    // SAFETY: valid pointer.
    unsafe {
        cinematic_add_shot(a, &s);
        cinematic_add_shot(b, &s);
    }
    assert!(cinematic_play_sequence(a));
    assert!(cinematic_play_sequence(b));
    let st = lock();
    assert!(!st.sequences[0].is_playing, "the first sequence is stopped");
    assert!(st.sequences[1].is_playing);
}

#[test]
fn play_rejects_an_unknown_id() {
    let _g = fresh();
    assert!(!cinematic_play_sequence(0));
    assert!(!cinematic_play_sequence(99));
    assert!(!cinematic_is_playing());
}
