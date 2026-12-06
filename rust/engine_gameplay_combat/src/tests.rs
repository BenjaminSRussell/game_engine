//! Unit tests for the hitbox and projectile systems. The ECS is the real Rust
//! one; the logger and damage system are the stubs in `lib.rs`.

use core::ffi::c_void;
use core::mem::size_of;

use engine_ecs::{
    Entity, World, ecs_add_component, ecs_create_entity, ecs_get_component, ecs_is_valid,
    ecs_register_component_simple, ecs_world_create, ecs_world_destroy,
};

use crate::c::{
    DAMAGE_COMPONENT_ID, DAMAGE_TYPE_FIRE, DAMAGE_TYPE_PHYSICAL, PROJECTILE_COMPONENT_ID,
    TRANSFORM_COMPONENT_ID,
};
use crate::hitbox::{
    HitboxComponent, hitbox_create_temporary, hitbox_system_init, hitbox_system_shutdown,
    hitbox_system_update, raycast,
};
use crate::projectile::{
    ProjectileComponent, projectile_create_homing, projectile_get_active, projectile_get_position,
    projectile_set_homing, projectile_spawn, projectile_system_init, projectile_system_shutdown,
    projectile_system_update,
};
use crate::test_stubs::{reset, serial, stubs};
use crate::vec::{ZERO, v};

/// A world with the components the combat code uses. The ECS gives the core
/// names their fixed IDs (`TransformComponent` = 0, `HitboxComponent` = 10,
/// `DamageComponent` = 11, `ProjectileComponent` = 13), which the C-ID
/// constants in `c.rs` must match.
fn world() -> *mut World {
    // SAFETY: the default configuration; the world is destroyed by the test.
    unsafe {
        let w = ecs_world_create(core::ptr::null());
        assert!(!w.is_null());
        let transform = ecs_register_component_simple(w, c"TransformComponent".as_ptr(), 40);
        let hitbox = ecs_register_component_simple(
            w,
            c"HitboxComponent".as_ptr(),
            size_of::<HitboxComponent>() as u32,
        );
        let damage = ecs_register_component_simple(w, c"DamageComponent".as_ptr(), 48);
        let projectile = ecs_register_component_simple(
            w,
            c"ProjectileComponent".as_ptr(),
            size_of::<ProjectileComponent>() as u32,
        );
        assert_eq!(transform, TRANSFORM_COMPONENT_ID);
        assert_eq!(hitbox, crate::c::HITBOX_COMPONENT_ID);
        assert_eq!(damage, DAMAGE_COMPONENT_ID);
        assert_eq!(projectile, PROJECTILE_COMPONENT_ID);
        w
    }
}

/// Adds a damage component with the given base damage to `entity`.
fn add_damage(w: *mut World, entity: Entity, base: f32) {
    let mut bytes = [0u8; 48];
    bytes[0..4].copy_from_slice(&base.to_ne_bytes());
    bytes[4..8].copy_from_slice(&DAMAGE_TYPE_PHYSICAL.to_ne_bytes());
    // SAFETY: `bytes` is a 48-byte DamageComponent image.
    unsafe {
        ecs_add_component(
            w,
            entity,
            DAMAGE_COMPONENT_ID,
            bytes.as_ptr().cast::<c_void>(),
        );
    }
}

#[test]
fn temporary_hitbox_is_destroyed_when_its_timer_expires() {
    let _g = serial();
    reset();
    let w = world();
    hitbox_system_init(w);
    // SAFETY: `w` is a live world.
    unsafe {
        let e = hitbox_create_temporary(w, ZERO, v(0.0, 0.0, 1.0), 1.0, 0.5);
        assert_ne!(e.id(), 0);
        hitbox_system_update(w, 0.2);
        assert!(ecs_is_valid(w, e), "still alive before the lifetime ends");
        hitbox_system_update(w, 0.4);
        assert!(!ecs_is_valid(w, e), "destroyed once the lifetime ends");
    }
    hitbox_system_shutdown();
    // SAFETY: `w` came from ecs_world_create.
    unsafe { ecs_world_destroy(w) };
}

#[test]
fn temporary_hitbox_needs_a_world() {
    let _g = serial();
    reset();
    hitbox_system_init(core::ptr::null_mut());
    // SAFETY: a NULL world is an explicit input of the API.
    let e = unsafe { hitbox_create_temporary(core::ptr::null_mut(), ZERO, ZERO, 1.0, 1.0) };
    assert_eq!(e.id(), 0);
    hitbox_system_shutdown();
}

#[test]
fn two_trigger_hitboxes_damage_each_other_once() {
    let _g = serial();
    reset();
    let w = world();
    hitbox_system_init(w);
    // SAFETY: `w` is a live world.
    unsafe {
        let a = hitbox_create_temporary(w, ZERO, ZERO, 1.0, 10.0);
        let b = hitbox_create_temporary(w, ZERO, ZERO, 1.0, 10.0);
        add_damage(w, a, 25.0);
        hitbox_system_update(w, 0.1);
        let first = stubs().damage.clone();
        assert_eq!(first.len(), 2, "each trigger damages the other once");
        assert!(first.iter().all(|d| d.amount == 25.0 || d.amount == 10.0));
        hitbox_system_update(w, 0.1);
        assert_eq!(stubs().damage.len(), 2, "no repeat hits on the same target");
        let _ = b;
    }
    hitbox_system_shutdown();
    // SAFETY: `w` came from ecs_world_create.
    unsafe { ecs_world_destroy(w) };
}

#[test]
fn raycast_hits_the_near_side_of_a_sphere() {
    let _g = serial();
    reset();
    let w = world();
    hitbox_system_init(w);
    // SAFETY: `w` is a live world.
    unsafe {
        let _ = hitbox_create_temporary(w, ZERO, ZERO, 1.0, 10.0);
    }
    let hit = raycast(&v(-5.0, 0.0, 0.0), &v(5.0, 0.0, 0.0), Entity::new(0, 0));
    let (point, normal, _) = hit.expect("the ray crosses the sphere");
    assert_eq!(point, v(-1.0, 0.0, 0.0));
    assert_eq!(normal, v(-1.0, 0.0, 0.0));
    hitbox_system_shutdown();
    // SAFETY: `w` came from ecs_world_create.
    unsafe { ecs_world_destroy(w) };
}

#[test]
fn projectile_spawns_active_and_moves() {
    let _g = serial();
    reset();
    let w = world();
    hitbox_system_init(w);
    projectile_system_init(w);
    // SAFETY: `w` is a live world.
    unsafe {
        let e = projectile_spawn(
            w,
            v(0.0, 10.0, 0.0),
            v(1.0, 0.0, 0.0),
            5.0,
            Entity::new(0, 0),
            12.0,
        );
        assert_ne!(e.id(), 0);
        assert!(projectile_get_active(e));
        projectile_system_update(w, 0.1);
        let p = projectile_get_position(e);
        assert!(p.x > 0.0, "the projectile moved along +x");
        assert!(p.y < 10.0, "gravity pulled it down");
    }
    projectile_system_shutdown();
    hitbox_system_shutdown();
    // SAFETY: `w` came from ecs_world_create.
    unsafe { ecs_world_destroy(w) };
}

#[test]
fn homing_projectile_steers_at_the_target_transform() {
    let _g = serial();
    reset();
    let w = world();
    hitbox_system_init(w);
    projectile_system_init(w);
    // SAFETY: `w` is a live world; the component pointers come from the ECS.
    unsafe {
        // The target sits at (0, 0, 10): position first in the transform.
        let target = ecs_create_entity(w);
        let mut transform = [0u8; 40];
        transform[8..12].copy_from_slice(&10.0f32.to_ne_bytes());
        ecs_add_component(
            w,
            target,
            TRANSFORM_COMPONENT_ID,
            transform.as_ptr().cast::<c_void>(),
        );

        let e = projectile_spawn(w, ZERO, v(1.0, 0.0, 0.0), 5.0, Entity::new(0, 0), 8.0);
        let comp = ecs_get_component(w, e, PROJECTILE_COMPONENT_ID).cast::<ProjectileComponent>();
        assert!(!comp.is_null());
        projectile_set_homing(comp, target, 1.0);
        assert!(projectile_create_homing(ZERO, target, 0.0).is_homing);

        projectile_system_update(w, 0.1);
        let vel = crate::projectile::projectile_get_velocity(e);
        assert!(vel.z > 0.0, "steers towards the target at +z: {vel:?}");
        assert!(vel.x.abs() < 1e-4, "no sideways velocity left: {vel:?}");
    }
    projectile_system_shutdown();
    hitbox_system_shutdown();
    // SAFETY: `w` came from ecs_world_create.
    unsafe { ecs_world_destroy(w) };
}

#[test]
fn fire_damage_type_constant_matches_the_c_enum() {
    assert_eq!(DAMAGE_TYPE_FIRE, 3);
}
