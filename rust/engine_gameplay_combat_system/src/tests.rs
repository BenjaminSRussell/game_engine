//! Unit tests for the combat system's guards. The parity driver
//! (`tests/parity/combat_system_parity_test.c`) checks the full behaviour
//! against the C code on a real ECS world.

use core::ptr;

use engine_ecs::Entity;
use engine_gameplay_combat::vec::{Vec3, v};

use crate::combat_system::{
    combat_advance_combo, combat_create_area_effect, combat_create_melee_attack,
    combat_fire_projectile, combat_process_area_effects, combat_process_combos, combat_start_combo,
    combat_system_init, combat_system_shutdown,
};

const ZERO: Vec3 = v(0.0, 0.0, 0.0);

#[test]
fn a_null_world_is_refused_everywhere() {
    let _guard = crate::test_stubs::serial();
    let null = ptr::null_mut();
    let e = Entity::new(1, 0);
    unsafe {
        assert!(!combat_system_init(null));
        assert!(!combat_start_combo(null, e, 1));
        assert!(!combat_advance_combo(null, e, 1));
        assert_eq!(
            combat_create_melee_attack(null, e, ZERO, ZERO, 1.0, 2.0).id(),
            0
        );
        assert_eq!(
            combat_fire_projectile(null, e, ZERO, ZERO, 1.0, 1.0).id(),
            0
        );
        combat_create_area_effect(null, ZERO, 1.0, e, 1.0, 0);
        combat_process_combos(null, 0.1);
        combat_process_area_effects(null, 0.1);
    }
    unsafe { combat_system_shutdown() };
}
