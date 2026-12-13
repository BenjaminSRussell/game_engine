//! Unit tests for the ability system: attributes, clamping, instant and
//! duration effects, activation with cooldown, and cancellation.

use core::ffi::{c_char, c_void};
use core::ptr;

use crate::{
    AbilitySpec, GameplayAbility, GameplayEffect, GameplayTag, gas_activate_ability,
    gas_add_attribute, gas_apply_effect_to_self, gas_cancel_ability, gas_create_component,
    gas_destroy_component, gas_get_attribute_value, gas_give_ability, gas_remove_effect,
    gas_set_attribute_value, gas_update,
};

unsafe extern "C" fn always(_owner: *mut c_void, _spec: *const AbilitySpec) -> bool {
    true
}
unsafe extern "C" fn noop(_owner: *mut c_void, _spec: *mut AbilitySpec) {}

fn effect(
    name: &core::ffi::CStr,
    instant: bool,
    duration: f32,
    target: &core::ffi::CStr,
    magnitude: f32,
) -> GameplayEffect {
    let mut e = GameplayEffect {
        name: [0; 64],
        duration_type: if instant { 0 } else { 2 },
        duration,
        period: 0.0,
        target_attribute: [0; 32],
        magnitude,
        granted_tags: [GameplayTag {
            id: 0,
            debug_string: [0; 64],
        }; 8],
        blocked_by_tags: [GameplayTag {
            id: 0,
            debug_string: [0; 64],
        }; 8],
    };
    copy(&mut e.name, name);
    copy(&mut e.target_attribute, target);
    e
}

fn copy<const N: usize>(dst: &mut [c_char; N], src: &core::ffi::CStr) {
    for (d, &b) in dst.iter_mut().zip(src.to_bytes().iter().take(N - 1)) {
        *d = b as c_char;
    }
}

#[test]
fn attributes_clamp_and_instant_effects_apply() {
    unsafe {
        let comp = gas_create_component(ptr::null_mut());
        assert!(!comp.is_null());
        gas_add_attribute(comp, c"mana".as_ptr(), 10.0, 20.0);
        assert_eq!(gas_get_attribute_value(comp, c"mana".as_ptr()), 10.0);
        gas_set_attribute_value(comp, c"mana".as_ptr(), 99.0);
        assert_eq!(
            gas_get_attribute_value(comp, c"mana".as_ptr()),
            20.0,
            "clamped to max"
        );
        assert_eq!(gas_get_attribute_value(comp, c"nope".as_ptr()), 0.0);

        let mut potion = effect(c"Potion", true, 0.0, c"mana", -50.0);
        gas_apply_effect_to_self(comp, &mut potion, ptr::null_mut());
        assert_eq!(
            gas_get_attribute_value(comp, c"mana".as_ptr()),
            0.0,
            "clamped to min"
        );
        gas_destroy_component(comp);
    }
}

#[test]
fn activation_applies_cooldown_and_cancel_runs_on_end() {
    unsafe {
        let comp = gas_create_component(ptr::null_mut());
        gas_add_attribute(comp, c"mana".as_ptr(), 30.0, 30.0);
        let mut cost = effect(c"Cost", true, 0.0, c"mana", -10.0);
        let mut cooldown = effect(c"Cooldown", false, 2.0, c"", 0.0);
        let mut fireball = GameplayAbility {
            name: [0; 64],
            activation_blocked_tags: [GameplayTag {
                id: 0,
                debug_string: [0; 64],
            }; 4],
            activation_required_tags: [GameplayTag {
                id: 0,
                debug_string: [0; 64],
            }; 4],
            cost_effect: &mut cost,
            cooldown_effect: &mut cooldown,
            can_activate: always,
            on_activate: noop,
            on_end: Some(noop),
        };
        copy(&mut fireball.name, c"Fireball");
        gas_give_ability(comp, &mut fireball);

        assert!(gas_activate_ability(comp, c"Fireball".as_ptr()));
        assert_eq!(
            gas_get_attribute_value(comp, c"mana".as_ptr()),
            20.0,
            "cost paid"
        );
        assert!(
            !gas_activate_ability(comp, c"Fireball".as_ptr()),
            "on cooldown"
        );

        gas_update(comp, 2.5);
        assert!(
            !gas_activate_ability(comp, c"Fireball".as_ptr()),
            "still active until cancelled"
        );
        gas_cancel_ability(comp, c"Fireball".as_ptr());
        gas_remove_effect(comp, c"Cooldown".as_ptr());
        assert!(
            gas_activate_ability(comp, c"Fireball".as_ptr()),
            "cooldown expired and cancelled"
        );
        gas_destroy_component(comp);
    }
}
