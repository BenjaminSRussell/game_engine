//! Unit tests for the health functions. The logger is the stub in `lib.rs`.

use core::ptr::null_mut;

use crate::health::{
    HealthComponent, health_apply_damage, health_apply_healing, health_create_component,
    health_destroy_component, health_get_percentage, health_is_alive, health_is_at_full_health,
    health_revive, health_system_init, health_system_shutdown, health_update,
};
use crate::test_stubs::serial;

/// A living component with the given health and maximum, owned by the test.
fn make(health: f32, max: f32) -> *mut HealthComponent {
    let p = health_create_component(max);
    assert!(!p.is_null());
    // SAFETY: `p` is a live component from `health_create_component`.
    unsafe { (*p).health = health };
    p
}

#[test]
fn create_starts_full_and_alive() {
    let _g = serial();
    let p = health_create_component(50.0);
    // SAFETY: live component.
    let h = unsafe { *p };
    assert_eq!((h.health, h.max_health), (50.0, 50.0));
    assert!(h.is_alive);
    assert_eq!((h.regeneration_rate, h.last_damage_time), (0.0, 0.0));
    // SAFETY: created above, freed once.
    unsafe { health_destroy_component(p) };
}

#[test]
fn damage_reduces_health_and_kills_at_zero() {
    let _g = serial();
    let p = make(10.0, 10.0);
    // SAFETY: live component.
    unsafe {
        assert!(health_apply_damage(p, 4.0));
        assert_eq!((*p).health, 6.0);
        assert!(health_apply_damage(p, 6.0));
        assert_eq!((*p).health, 0.0);
        assert!(!(*p).is_alive, "dead at zero health");
        assert!(
            !health_apply_damage(p, 1.0),
            "a dead component takes no damage"
        );
        health_destroy_component(p);
    }
}

#[test]
fn non_positive_and_null_inputs_are_ignored() {
    let _g = serial();
    let p = make(5.0, 10.0);
    // SAFETY: live component; NULL is an explicit input of the API.
    unsafe {
        assert!(!health_apply_damage(p, 0.0));
        assert!(!health_apply_damage(p, -3.0));
        assert!(!health_apply_healing(p, 0.0));
        assert!(!health_apply_healing(p, -3.0));
        assert_eq!((*p).health, 5.0);
        assert!(!health_apply_damage(null_mut(), 1.0));
        assert!(!health_apply_healing(null_mut(), 1.0));
        health_destroy_component(p);
    }
}

#[test]
fn healing_is_capped_at_the_maximum() {
    let _g = serial();
    let p = make(8.0, 10.0);
    // SAFETY: live component.
    unsafe {
        assert!(health_apply_healing(p, 5.0));
        assert_eq!((*p).health, 10.0);
        assert!(health_is_at_full_health(p));
        health_destroy_component(p);
    }
}

#[test]
fn dead_components_cannot_be_healed_until_revived() {
    let _g = serial();
    let p = make(1.0, 10.0);
    // SAFETY: live component.
    unsafe {
        assert!(health_apply_damage(p, 5.0));
        assert!(!health_is_alive(p));
        assert!(!health_apply_healing(p, 5.0));
        health_revive(p);
        assert!(health_is_alive(p));
        assert_eq!((*p).health, 10.0);
        health_destroy_component(p);
    }
}

#[test]
fn regeneration_heals_a_living_component_over_time() {
    let _g = serial();
    let p = make(2.0, 10.0);
    // SAFETY: live component.
    unsafe {
        (*p).regeneration_rate = 2.0;
        health_update(p, 0.5);
        assert_eq!((*p).health, 3.0);
        (*p).is_alive = false;
        health_update(p, 0.5);
        assert_eq!((*p).health, 3.0, "a dead component does not regenerate");
        health_destroy_component(p);
    }
}

#[test]
fn percentage_is_zero_for_a_non_positive_maximum() {
    let _g = serial();
    let p = make(5.0, 10.0);
    let zero = make(0.0, 0.0);
    // SAFETY: live components; NULL is an explicit input of the API.
    unsafe {
        assert_eq!(health_get_percentage(p), 0.5);
        assert_eq!(health_get_percentage(zero), 0.0);
        assert_eq!(health_get_percentage(null_mut()), 0.0);
        health_destroy_component(p);
        health_destroy_component(zero);
    }
}

#[test]
fn null_queries_are_false() {
    // SAFETY: NULL is an explicit input of the API.
    unsafe {
        assert!(!health_is_alive(null_mut()));
        assert!(!health_is_at_full_health(null_mut()));
    }
}

#[test]
fn system_init_needs_a_world() {
    let _g = serial();
    // SAFETY: a NULL world is an explicit input of the API.
    assert!(!unsafe { health_system_init(null_mut()) });
    let mut world = 0u8;
    // SAFETY: the pointer is only stored, never dereferenced.
    assert!(unsafe { health_system_init((&mut world as *mut u8).cast()) });
    health_system_shutdown();
}
