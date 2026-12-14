//! Behaviour tests for the mass system exports. The system is one global, so
//! every test holds `SERIAL` for its whole run.

use std::sync::Mutex;

use engine_math::ffi::CVec3;
use engine_math::{Quat, Vec3};

use super::*;

static SERIAL: Mutex<()> = Mutex::new(());

fn serial() -> std::sync::MutexGuard<'static, ()> {
    SERIAL.lock().unwrap_or_else(|p| p.into_inner())
}

fn v(x: f32, y: f32, z: f32) -> CVec3 {
    CVec3 { e: [x, y, z, 0.0] }
}

fn lanes(v: CVec3) -> [f32; 4] {
    // SAFETY: `e` overlays the whole union.
    unsafe { v.e }
}

fn transform(e: MassEntity) -> Option<MassFragmentTransform> {
    // SAFETY: the pointer is read before the next init or shutdown.
    unsafe { mass_entity_get_transform(e).as_ref().copied() }
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() <= 1e-5
}

#[test]
fn spawn_sets_defaults_and_keeps_inputs_raw() {
    let _g = serial();
    unsafe {
        mass_system_init(4);
        let pos = CVec3 {
            e: [1.0, 2.0, 3.0, 7.5],
        };
        assert_eq!(mass_entity_spawn(pos, v(0.5, 0.0, 0.0)), 0);
        assert_eq!(mass_entity_spawn(v(0.0, 0.0, 0.0), v(0.0, 0.0, 0.0)), 1);
    }
    let t = transform(0).expect("spawned");
    // The padding lane is stored as passed, as the C struct copy does.
    assert_eq!(lanes(t.position), [1.0, 2.0, 3.0, 7.5]);
    assert_eq!(lanes(t.velocity), [0.5, 0.0, 0.0, 0.0]);
    assert_eq!(t.scale, 1.0);
    assert_eq!(Quat::from(t.rotation), Quat::IDENTITY);
    assert!(transform(2).is_none());
    unsafe { mass_system_shutdown() };
}

#[test]
fn spawn_respects_capacity_and_uninitialised_state() {
    let _g = serial();
    unsafe {
        mass_system_shutdown();
        assert_eq!(
            mass_entity_spawn(v(0.0, 0.0, 0.0), v(0.0, 0.0, 0.0)),
            MASS_ENTITY_INVALID
        );
        mass_system_update(0.1);
        mass_entity_set_target(0, v(1.0, 1.0, 1.0));
        mass_system_init(2);
        assert_eq!(mass_entity_spawn(v(0.0, 0.0, 0.0), v(0.0, 0.0, 0.0)), 0);
        assert_eq!(mass_entity_spawn(v(0.0, 0.0, 0.0), v(0.0, 0.0, 0.0)), 1);
        assert_eq!(
            mass_entity_spawn(v(0.0, 0.0, 0.0), v(0.0, 0.0, 0.0)),
            MASS_ENTITY_INVALID
        );
        mass_system_init(0);
        assert_eq!(
            mass_entity_spawn(v(0.0, 0.0, 0.0), v(0.0, 0.0, 0.0)),
            MASS_ENTITY_INVALID
        );
        assert!(transform(0).is_none());
        mass_system_shutdown();
        mass_system_shutdown();
    }
}

#[test]
fn default_target_keeps_entity_still_and_zero_dt_changes_nothing() {
    let _g = serial();
    unsafe {
        mass_system_init(1);
        mass_entity_spawn(v(1.0, 2.0, 3.0), v(0.0, 0.0, 0.0));
        mass_system_update(0.1);
    }
    let t = transform(0).unwrap();
    assert_eq!(lanes(t.position), [1.0, 2.0, 3.0, 0.0]);
    assert_eq!(lanes(t.velocity), [0.0; 4]);
    unsafe {
        mass_entity_set_target(0, v(10.0, 2.0, 3.0));
        mass_entity_set_target(5, v(-10.0, 0.0, 0.0));
        mass_system_update(0.0);
    }
    let t = transform(0).unwrap();
    assert_eq!(lanes(t.position), [1.0, 2.0, 3.0, 0.0]);
    unsafe { mass_system_shutdown() };
}

#[test]
fn converges_on_target_and_faces_travel() {
    let _g = serial();
    unsafe {
        mass_system_init(1);
        mass_entity_spawn(v(0.0, 0.0, 0.0), v(0.0, 0.0, 0.0));
        mass_entity_set_target(0, v(2.0, 0.0, 0.0));
        mass_system_update(0.1);
    }
    let t = transform(0).unwrap();
    // blend 0.5: velocity half of (1, 0, 0), position + velocity * dt.
    assert_eq!(lanes(t.velocity), [0.5, 0.0, 0.0, 0.0]);
    assert!(near(lanes(t.position)[0], 0.05));
    let fwd = Quat::from(t.rotation).rotate_vec3(Vec3::new(0.0, 0.0, 1.0));
    assert!(fwd.is_equal(Vec3::new(1.0, 0.0, 0.0), 1e-4));
    for _ in 0..400 {
        unsafe { mass_system_update(0.05) };
    }
    let p = lanes(transform(0).unwrap().position);
    assert!((p[0] - 2.0).abs() < 0.2, "x = {}", p[0]);
    unsafe { mass_system_shutdown() };
}

#[test]
fn long_frames_clamp_the_blend() {
    let _g = serial();
    unsafe {
        mass_system_init(1);
        mass_entity_spawn(v(0.0, 0.0, 0.0), v(0.0, 0.0, 0.0));
        mass_entity_set_target(0, v(100.0, 0.0, 0.0));
        mass_system_update(1.0);
    }
    let t = transform(0).unwrap();
    assert_eq!(lanes(t.velocity), [1.0, 0.0, 0.0, 0.0]);
    assert_eq!(lanes(t.position), [1.0, 0.0, 0.0, 0.0]);
    unsafe {
        // A negative dt clamps the blend to 0 and integrates backwards.
        mass_system_update(-1.0);
    }
    let t = transform(0).unwrap();
    assert_eq!(lanes(t.velocity), [1.0, 0.0, 0.0, 0.0]);
    assert_eq!(lanes(t.position), [0.0, 0.0, 0.0, 0.0]);
    unsafe { mass_system_shutdown() };
}

#[test]
fn reinit_restarts_ids() {
    let _g = serial();
    unsafe {
        mass_system_init(3);
        mass_entity_spawn(v(9.0, 9.0, 9.0), v(0.0, 0.0, 0.0));
        mass_system_init(1);
        assert!(transform(0).is_none());
        assert_eq!(mass_entity_spawn(v(4.0, 5.0, 6.0), v(0.0, 0.0, 0.0)), 0);
        assert_eq!(lanes(transform(0).unwrap().position), [4.0, 5.0, 6.0, 0.0]);
        mass_system_shutdown();
    }
}
