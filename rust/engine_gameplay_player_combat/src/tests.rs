//! Unit tests for `player_attack_entity`, against the fake world in `lib.rs`.
//! The parity driver (`tests/parity/player_combat_parity_test.c`) checks the
//! same function against the C code on the real ECS.

use core::ptr;

use crate::player_combat::{Entity, TransformComponent, Vec3, player_attack_entity};
use crate::test_stubs::{FAKE, serial};

/// Sets up entities 1 (player) and 2 (target) with the given positions.
fn setup(player_pos: Vec3, target_pos: Vec3) {
    let mut f = FAKE.lock().unwrap_or_else(|e| e.into_inner());
    *f = crate::test_stubs::Fake {
        player: [false, true, false, false],
        health: [crate::player_combat::HealthComponent::ZERO; 4],
        transform: [TransformComponent::ZERO; 4],
        attack_ok: true,
        attacks: 0,
    };
    for h in f.health.iter_mut() {
        h.is_alive = true;
    }
    f.transform[1].position = player_pos;
    f.transform[2].position = target_pos;
}

fn attacks() -> u32 {
    FAKE.lock().unwrap_or_else(|e| e.into_inner()).attacks
}

fn attack(player: u32, target: u32) -> bool {
    unsafe {
        player_attack_entity(
            ptr::NonNull::<crate::player_combat::World>::dangling().as_ptr(),
            Entity::new(player, 0),
            Entity::new(target, 0),
        )
    }
}

#[test]
fn null_world_and_invalid_entities_are_refused() {
    let _guard = serial();
    setup(Vec3::ZERO, Vec3::ZERO);
    assert!(!unsafe {
        player_attack_entity(ptr::null_mut(), Entity::new(1, 0), Entity::new(2, 0))
    });
    assert!(!attack(0, 2));
    assert!(!attack(1, 0));
    assert_eq!(attacks(), 0);
}

#[test]
fn a_non_player_cannot_attack() {
    let _guard = serial();
    setup(Vec3::ZERO, Vec3::ZERO);
    assert!(!attack(2, 1));
    assert_eq!(attacks(), 0);
}

#[test]
fn dead_players_and_targets_are_refused() {
    let _guard = serial();
    setup(
        Vec3::ZERO,
        Vec3 {
            x: 1.0,
            y: 0.0,
            z: 0.0,
        },
    );
    FAKE.lock().unwrap_or_else(|e| e.into_inner()).health[1].is_alive = false;
    assert!(!attack(1, 2));

    FAKE.lock().unwrap_or_else(|e| e.into_inner()).health[1].is_alive = true;
    FAKE.lock().unwrap_or_else(|e| e.into_inner()).health[2].is_alive = false;
    assert!(!attack(1, 2));
    assert_eq!(attacks(), 0);
}

#[test]
fn targets_out_of_range_are_refused_and_in_range_ones_attack() {
    let _guard = serial();
    setup(
        Vec3::ZERO,
        Vec3 {
            x: 3.0,
            y: 0.0,
            z: 0.0,
        },
    );
    assert!(!attack(1, 2), "3.0 is past the 2.5 range");
    assert_eq!(attacks(), 0);

    FAKE.lock().unwrap_or_else(|e| e.into_inner()).transform[2].position = Vec3 {
        x: 2.5,
        y: 0.0,
        z: 0.0,
    };
    assert!(attack(1, 2), "exactly the range is in range");
    assert_eq!(attacks(), 1);
}

#[test]
fn a_failed_melee_attack_reports_false() {
    let _guard = serial();
    setup(
        Vec3::ZERO,
        Vec3 {
            x: 1.0,
            y: 0.0,
            z: 0.0,
        },
    );
    FAKE.lock().unwrap_or_else(|e| e.into_inner()).attack_ok = false;
    assert!(!attack(1, 2));
    assert_eq!(attacks(), 1);
}
