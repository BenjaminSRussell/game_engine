//! Unit tests for the damage functions that need no ECS world. The logger is
//! the stub in `lib.rs`. The world-dependent path (`damage_system_process_events`)
//! is covered by the C/Rust parity test.

use core::ffi::CStr;
use core::ptr::null_mut;

use engine_ecs::Entity;

use crate::damage::{
    DamageEvent, ResistanceComponent, Vec3, damage_calculate_final, damage_can_crit,
    damage_event_create, damage_event_emit_simple, damage_system_clear_events, damage_system_init,
    damage_system_shutdown, damage_type_to_string,
};
use crate::test_stubs::serial;

fn ent(id: u32) -> Entity {
    Entity::new(id, 1)
}

/// A physical hit of `amount` with no resistance, computed by the C-shaped API.
fn calc(event: &DamageEvent, res: Option<&ResistanceComponent>) -> (f32, f32) {
    let mut blocked = -1.0_f32;
    let r = res.map_or(null_mut(), |r| core::ptr::from_ref(r).cast_mut());
    // SAFETY: `event` and `r` are live for the call; `blocked` is a valid out.
    let f = unsafe { damage_calculate_final(event, r, &raw mut blocked) };
    (f, blocked)
}

fn event(amount: f32, damage_type: u32) -> DamageEvent {
    DamageEvent {
        source: ent(1),
        target: ent(2),
        base_amount: amount,
        final_amount: amount,
        damage_type,
        flags: 0,
        contact_point: Vec3::default(),
        direction: Vec3::default(),
        knockback_force: 0.0,
        timestamp: 0.0,
        user_data: null_mut(),
    }
}

fn resist(r: f32, armor: f32) -> ResistanceComponent {
    ResistanceComponent {
        resistances: [r; 11],
        armor,
        ..ResistanceComponent::default()
    }
}

#[test]
fn no_resistance_passes_damage_through() {
    let _g = serial();
    assert_eq!(calc(&event(12.0, 3), None), (12.0, 0.0));
}

#[test]
fn null_event_gives_zero_and_leaves_blocked_alone() {
    let _g = serial();
    let mut blocked = 7.0_f32;
    // SAFETY: a null event is the documented input for the zero result.
    let f = unsafe { damage_calculate_final(core::ptr::null(), null_mut(), &raw mut blocked) };
    assert_eq!((f, blocked), (0.0, 7.0));
}

#[test]
fn type_resistance_reduces_damage_and_counts_as_blocked() {
    let _g = serial();
    let (f, b) = calc(&event(10.0, 3), Some(&resist(0.25, 0.0)));
    assert_eq!((f, b), (7.5, 2.5));
}

#[test]
fn armor_applies_only_to_physical_and_is_capped() {
    let _g = serial();
    let r = resist(0.0, 4.0);
    assert_eq!(calc(&event(10.0, 0), Some(&r)), (6.0, 4.0));
    assert_eq!(calc(&event(10.0, 3), Some(&r)), (10.0, 0.0));
    // Armor larger than the hit is capped to the hit.
    assert_eq!(calc(&event(3.0, 0), Some(&resist(0.0, 50.0))), (0.0, 3.0));
}

#[test]
fn type_index_out_of_range_skips_type_resistance() {
    let _g = serial();
    // damage_type == DAMAGE_TYPE_COUNT (11): no type-specific reduction.
    assert_eq!(calc(&event(9.0, 11), Some(&resist(0.5, 0.0))), (9.0, 0.0));
}

#[test]
fn negative_final_damage_clamps_to_zero() {
    let _g = serial();
    assert_eq!(calc(&event(-5.0, 3), None).0, 0.0);
}

#[test]
fn type_strings_match_the_c_table() {
    let _g = serial();
    let name = |t: u32| {
        // SAFETY: the function returns a static NUL-terminated string.
        unsafe { CStr::from_ptr(damage_type_to_string(t)) }
            .to_str()
            .unwrap()
            .to_owned()
    };
    assert_eq!(name(0), "Physical");
    assert_eq!(name(10), "True");
    assert_eq!(name(2), "Unknown");
    assert_eq!(name(11), "Unknown");
}

#[test]
fn only_physical_and_magic_crit() {
    let _g = serial();
    // SAFETY: plain functions with no preconditions.
    unsafe {
        assert!(damage_can_crit(0));
        assert!(damage_can_crit(7));
        assert!(!damage_can_crit(3));
    }
}

#[test]
fn queue_refuses_events_when_not_initialised() {
    let _g = serial();
    // SAFETY: the queue is process-wide; the serial guard keeps tests apart.
    unsafe {
        damage_system_shutdown();
        assert!(damage_event_create(ent(1), ent(2), 1.0, 0).is_null());
    }
}

#[test]
fn queue_fills_to_capacity_then_refuses_until_cleared() {
    let _g = serial();
    // SAFETY: serialised access to the process-wide queue.
    unsafe {
        damage_system_init(2);
        let a = damage_event_create(ent(1), ent(2), 1.0, 0);
        let b = damage_event_create(ent(1), ent(2), 2.0, 3);
        assert!(!a.is_null() && !b.is_null());
        assert!(damage_event_create(ent(1), ent(2), 3.0, 0).is_null());

        // The first event is still valid: pushes never moved the queue.
        assert_eq!((*a).final_amount, 1.0);
        assert_eq!((*b).damage_type, 3);

        damage_system_clear_events();
        assert!(!damage_event_create(ent(1), ent(2), 4.0, 0).is_null());
        damage_system_shutdown();
    }
}

#[test]
fn zero_capacity_uses_the_default() {
    let _g = serial();
    // SAFETY: serialised access to the process-wide queue.
    unsafe {
        damage_system_init(0);
        for _ in 0..1024 {
            assert!(!damage_event_create(ent(1), ent(2), 1.0, 0).is_null());
        }
        assert!(damage_event_create(ent(1), ent(2), 1.0, 0).is_null());
        damage_system_shutdown();
    }
}

#[test]
fn emit_simple_queues_a_physical_event() {
    let _g = serial();
    // SAFETY: serialised access to the process-wide queue.
    unsafe {
        damage_system_init(4);
        damage_event_emit_simple(ent(3), ent(4), 6.5);
        let e = damage_event_create(ent(3), ent(4), 0.0, 0);
        assert!(!e.is_null());
        assert_eq!((*e).damage_type, 0);
        damage_system_shutdown();
    }
}
