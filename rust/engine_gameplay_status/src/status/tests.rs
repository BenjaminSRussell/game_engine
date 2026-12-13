//! Ported from `tests/unit/gameplay/status_effects_test.c`, plus stacking,
//! removal, query side effects and the C quirks the port keeps.

use super::*;
use crate::test_stubs::{serial, stubs};

const TARGET_ID: u64 = 42;

fn reset() {
    status_sys_shutdown();
    status_sys_init();
    let mut s = stubs();
    s.damage.clear();
    s.events.clear();
    s.logs = [0; 6];
}

fn active(entity_id: u64) -> Vec<ActiveEffectInfo> {
    let mut out = [ActiveEffectInfo::default(); 16];
    // SAFETY: room for 16 entries.
    let n = unsafe { status_sys_get_active_effects(entity_id, out.as_mut_ptr(), 16) };
    out[..n as usize].to_vec()
}

fn find_active(effect_type: StatusEffectType) -> Option<ActiveEffectInfo> {
    active(TARGET_ID)
        .into_iter()
        .find(|e| e.effect_type == effect_type)
}

fn stats() -> (u32, u32, u32) {
    let (mut a, mut b, mut c) = (0, 0, 0);
    // SAFETY: valid pointers.
    unsafe { status_sys_get_statistics(&mut a, &mut b, &mut c) };
    (a, b, c)
}

#[test]
fn apply_then_expire() {
    let _g = serial();
    reset();
    status_sys_apply_effect(TARGET_ID, EFFECT_SHIELD, 1.0, 5.0);
    let info = find_active(EFFECT_SHIELD).unwrap();
    assert_eq!((info.duration_remaining, info.magnitude), (1.0, 5.0));
    for _ in 0..3 {
        status_sys_update(0.25);
    }
    assert_eq!(find_active(EFFECT_SHIELD).unwrap().duration_remaining, 0.25);
    status_sys_update(0.25);
    assert!(find_active(EFFECT_SHIELD).is_none());
}

#[test]
fn burning_and_poison_queue_damage_until_they_expire() {
    let _g = serial();
    reset();
    status_sys_apply_effect_with_source(TARGET_ID, EFFECT_BURNING, 1.0, 1.0, 0x0100_0007);
    for _ in 0..4 {
        status_sys_update(0.25);
    }
    {
        let s = stubs();
        // Three ticks; the fourth frame expires the effect instead.
        assert_eq!(s.damage.len(), 3);
        let d = s.damage[0];
        assert_eq!(
            (d.source, d.target, d.amount, d.damage_type),
            (7, 42, 1.0, DAMAGE_TYPE_FIRE)
        );
    }
    assert!(find_active(EFFECT_BURNING).is_none());

    reset();
    status_sys_apply_effect(TARGET_ID, EFFECT_POISON, 0.0, 0.5);
    status_sys_update(0.05);
    assert!(
        stubs().damage.is_empty(),
        "the tick timer has not reached 0.1 s"
    );
    status_sys_update(0.05);
    status_sys_update(10.0);
    let s = stubs();
    assert_eq!(s.damage.len(), 2, "a permanent effect never expires");
    assert_eq!(s.damage[1].damage_type, DAMAGE_TYPE_POISON);
}

#[test]
fn nan_time_step_never_ticks_damage() {
    // C ticks only when the tick timer is >= the interval, so a NaN timer
    // (from a NaN delta time) must not queue damage.
    let _g = serial();
    reset();
    status_sys_apply_effect_with_source(TARGET_ID, EFFECT_BURNING, 1.0, 1.0, 0x0100_0007);
    status_sys_update(f32::NAN);
    assert!(
        stubs().damage.is_empty(),
        "a NaN time step must not tick the effect"
    );
}

#[test]
fn healing_queues_heal_events() {
    let _g = serial();
    reset();
    status_sys_apply_effect(TARGET_ID, EFFECT_HEALING, 1.0, 4.0);
    status_sys_update(0.25);
    let s = stubs();
    assert_eq!(s.damage.len(), 1);
    assert_eq!(s.damage[0].damage_type, DAMAGE_TYPE_TRUE);
    assert_eq!(s.events[0].flags, DAMAGE_FLAG_HEAL);
}

#[test]
fn mutually_exclusive_effects_are_rejected() {
    let _g = serial();
    reset();
    status_sys_apply_effect(TARGET_ID, EFFECT_BURNING, 5.0, 1.0);
    status_sys_apply_effect(TARGET_ID, EFFECT_FREEZING, 5.0, 0.5);
    assert!(find_active(EFFECT_BURNING).is_some());
    assert!(find_active(EFFECT_FREEZING).is_none());
    assert_eq!(stubs().logs[3], 1, "one warning for the rejected effect");
    status_sys_apply_effect(TARGET_ID, EFFECT_SHIELD, 5.0, 2.0);
    assert!(find_active(EFFECT_SHIELD).is_some());

    status_sys_apply_effect(TARGET_ID, EFFECT_HEALING, 5.0, 1.0);
    status_sys_apply_effect(TARGET_ID, EFFECT_POISON, 5.0, 1.0);
    assert!(status_sys_has_effect(TARGET_ID, EFFECT_HEALING));
    assert!(!status_sys_has_effect(TARGET_ID, EFFECT_POISON));
}

#[test]
fn stacking_adds_magnitude_up_to_ten_and_keeps_the_longer_duration() {
    let _g = serial();
    reset();
    status_sys_apply_effect(TARGET_ID, EFFECT_SPEED, 2.0, 1.5);
    status_sys_apply_effect(TARGET_ID, EFFECT_SPEED, 5.0, 0.5);
    assert_eq!(
        status_sys_get_effect_stack_count(TARGET_ID, EFFECT_SPEED),
        2
    );
    assert_eq!(
        status_sys_get_effect_magnitude(TARGET_ID, EFFECT_SPEED),
        2.0
    );
    assert_eq!(
        status_sys_get_effect_remaining_time(TARGET_ID, EFFECT_SPEED),
        5.0
    );
    status_sys_apply_effect(TARGET_ID, EFFECT_SPEED, 1.0, 0.5);
    assert_eq!(
        status_sys_get_effect_remaining_time(TARGET_ID, EFFECT_SPEED),
        5.0
    );
    for _ in 0..20 {
        status_sys_apply_effect(TARGET_ID, EFFECT_SPEED, 1.0, 1.0);
    }
    assert_eq!(
        status_sys_get_effect_stack_count(TARGET_ID, EFFECT_SPEED),
        10
    );
    assert_eq!(
        status_sys_get_effect_magnitude(TARGET_ID, EFFECT_SPEED),
        9.5
    );
    assert_eq!(active(TARGET_ID).len(), 1);
}

#[test]
fn remove_trims_slots_and_unknown_types_have_no_tick() {
    let _g = serial();
    reset();
    status_sys_apply_effect(TARGET_ID, EFFECT_SHIELD, 5.0, 1.0);
    status_sys_apply_effect(TARGET_ID, 77, 5.0, 1.0);
    status_sys_apply_effect(TARGET_ID, EFFECT_SPEED, 5.0, 1.0);
    assert_eq!(stats(), (1, 3, 3));
    status_sys_remove_effect(TARGET_ID, EFFECT_SPEED);
    assert_eq!(stats(), (1, 2, 2), "the trailing slot is trimmed");
    status_sys_remove_effect(TARGET_ID, EFFECT_SHIELD);
    assert_eq!(stats(), (1, 2, 1), "a middle slot stays in use");
    status_sys_update(1.0);
    assert!(stubs().damage.is_empty());
    // The freed first slot is reused.
    status_sys_apply_effect(TARGET_ID, EFFECT_BURNING, 5.0, 1.0);
    assert_eq!(active(TARGET_ID)[0].effect_type, EFFECT_BURNING);
}

#[test]
fn queries_create_entries_and_clear_all_keeps_active_effects() {
    let _g = serial();
    reset();
    assert!(!status_sys_has_effect(7, EFFECT_SHIELD));
    assert_eq!(status_sys_get_effect_magnitude(8, EFFECT_SHIELD), 0.0);
    assert_eq!(stats().0, 2, "C's queries create empty entries");
    status_sys_update(0.1);
    assert_eq!(
        stats().0,
        0,
        "the update drops entities without active effects"
    );

    status_sys_apply_effect(TARGET_ID, EFFECT_SHIELD, 5.0, 1.0);
    status_sys_clear_all_effects(TARGET_ID);
    assert!(
        status_sys_has_effect(TARGET_ID, EFFECT_SHIELD),
        "C quirk: clear keeps active effects"
    );
    status_sys_remove_effect(TARGET_ID, EFFECT_SHIELD);
    status_sys_clear_all_effects(TARGET_ID);
    assert_eq!(stats().0, 0);
}

#[test]
fn uninitialised_system_ignores_calls_except_the_source_lookup() {
    let _g = serial();
    status_sys_shutdown();
    assert!(!status_sys_is_initialized());
    status_sys_apply_effect(TARGET_ID, EFFECT_SHIELD, 5.0, 1.0);
    assert_eq!(stats(), (0, 0, 0));
    assert!(!status_sys_has_effect(TARGET_ID, EFFECT_SHIELD));
    status_sys_apply_effect_with_source(TARGET_ID, EFFECT_SHIELD, 5.0, 1.0, 9);
    assert_eq!(
        stats(),
        (1, 0, 0),
        "C creates the entry while looking for the source"
    );
    status_sys_init();
    assert_eq!(stats(), (0, 0, 0));
    status_sys_init();
    assert!(status_sys_is_initialized());
    let mut out = [ActiveEffectInfo::default(); 1];
    // SAFETY: NULL output is rejected; room for one entry.
    unsafe {
        assert_eq!(status_sys_get_active_effects(TARGET_ID, ptr_null(), 4), 0);
        status_sys_apply_effect(TARGET_ID, EFFECT_SHIELD, 5.0, 1.0);
        status_sys_apply_effect(TARGET_ID, EFFECT_SPEED, 5.0, 1.0);
        assert_eq!(
            status_sys_get_active_effects(TARGET_ID, out.as_mut_ptr(), 1),
            1
        );
    }
}

fn ptr_null() -> *mut ActiveEffectInfo {
    core::ptr::null_mut()
}

#[test]
fn entity_limits() {
    let _g = serial();
    reset();
    for id in 0..1024 {
        status_sys_apply_effect(id, EFFECT_SHIELD, 5.0, 1.0);
    }
    let warns = stubs().logs[3];
    status_sys_apply_effect(5000, EFFECT_SHIELD, 5.0, 1.0);
    assert_eq!(stubs().logs[3], warns + 1, "system full");
    assert_eq!(stats(), (1024, 1024, 1024));

    reset();
    for t in 0..16 {
        status_sys_apply_effect(TARGET_ID, 100 + t, 5.0, 1.0);
    }
    let warns = stubs().logs[3];
    status_sys_apply_effect(TARGET_ID, 200, 5.0, 1.0);
    assert_eq!(stubs().logs[3], warns + 1, "entity full");
    status_sys_debug_print_all();
    status_sys_debug_print_entity(TARGET_ID);
}
