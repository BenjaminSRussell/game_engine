//! Unit tests, mirroring `tests/unit/lighting/surface_card_test.c`. The pool
//! is process-wide static state, so every test takes `LOCK` and starts from a
//! freshly initialised pool.

use super::*;
use std::sync::{Mutex, MutexGuard};

static LOCK: Mutex<()> = Mutex::new(());

/// Serialises the tests and resets the pool to empty and initialised.
fn fresh() -> MutexGuard<'static, ()> {
    let guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    // SAFETY: the lock serialises every test that touches the pool.
    unsafe {
        lumen_surface_card_shutdown();
        assert_eq!(lumen_surface_card_init(), 0);
    }
    guard
}

fn h(id: u32) -> SurfaceCardHandle {
    SurfaceCardHandle { id }
}

fn bits(v: Vec3) -> [u32; 4] {
    v.lanes().map(f32::to_bits)
}

/// The slot behind `id`.
fn card(id: u32) -> SurfaceCard {
    // SAFETY: tests hold the lock and the pool is initialised.
    unsafe { *state().cards.add(id as usize) }
}

fn desc(mesh_id: u32) -> SurfaceCardDesc {
    SurfaceCardDesc {
        position: Vec3 {
            e: [1.0, 2.0, 3.0, 4.0],
        },
        normal: Vec3::new(0.0, 1.0, 0.0),
        extent: Vec3::new(5.0, 6.0, 7.0),
        mesh_id,
        flags: 99,
    }
}

#[test]
fn lifecycle_and_uninitialised_calls() {
    let _g = fresh();
    unsafe {
        lumen_surface_card_shutdown();
        let d = desc(0);
        let mut handle = h(77);
        assert_eq!(lumen_surface_card_create(&mut handle, &d), -1);
        assert_eq!(handle.id, 77);
        assert!(!lumen_surface_card_is_valid(h(0)));
        let mut out = [h(9); 6];
        let mut count = 3;
        assert_eq!(
            lumen_surface_card_generate_for_mesh(1, out.as_mut_ptr(), &mut count),
            -1
        );
        assert_eq!(count, 3);
        lumen_surface_card_destroy(h(0));
        assert_eq!(lumen_surface_card_update(h(0), ptr::null(), 0), 0);
        assert_eq!(lumen_surface_card_get_memory_usage(), 1024 * 96);

        assert_eq!(lumen_surface_card_init(), 0);
        assert_eq!(lumen_surface_card_get_count(), 0);
        assert_eq!(lumen_surface_card_create(&mut handle, &d), 0);
        assert_eq!(handle.id, 0);
        assert_eq!(lumen_surface_card_init(), 0, "second init is a no-op");
        assert!(lumen_surface_card_is_valid(handle));
        assert_eq!(lumen_surface_card_get_count(), 1);
        lumen_surface_card_shutdown();
        assert_eq!(lumen_surface_card_get_count(), 0);
        assert!(!lumen_surface_card_is_valid(handle));
    }
}

#[test]
fn create_copies_desc_and_get_info() {
    let _g = fresh();
    unsafe {
        let d = desc(42);
        let mut handle = h(0);
        assert_eq!(lumen_surface_card_create(&mut handle, &d), 0);
        let c = card(handle.id);
        assert_eq!(bits(c.position), bits(d.position), "all four lanes copied");
        assert_eq!(bits(c.normal), bits(d.normal));
        assert_eq!(bits(c.extent), bits(d.extent));
        assert_eq!(c.mesh_id, 42);
        assert!(c.active);

        let mut info = SurfaceCardInfo {
            id: 5,
            position: Vec3::new(9.0, 9.0, 9.0),
            active: false,
            initialized: false,
        };
        assert_eq!(lumen_surface_card_get_info(handle, &mut info), 0);
        assert_eq!(info.id, handle.id);
        assert_eq!(bits(info.position), bits(d.position));
        assert!(info.active && info.initialized);

        assert_eq!(lumen_surface_card_get_info(handle, ptr::null_mut()), -1);
        assert_eq!(lumen_surface_card_get_info(h(1), &mut info), -1);
        assert_eq!(lumen_surface_card_get_info(h(5000), &mut info), -1);
        assert_eq!(lumen_surface_card_create(ptr::null_mut(), &d), -1);
        assert_eq!(lumen_surface_card_create(&mut handle, ptr::null()), -1);
        assert_eq!(lumen_surface_card_get_count(), 1);
    }
}

#[test]
fn full_pool_and_slot_reuse() {
    let _g = fresh();
    unsafe {
        let d = desc(1);
        for i in 0..MAX_SURFACE_CARDS {
            let mut handle = h(0);
            assert_eq!(lumen_surface_card_create(&mut handle, &d), 0);
            assert_eq!(handle.id, i);
        }
        assert_eq!(lumen_surface_card_get_count(), MAX_SURFACE_CARDS);
        let mut handle = h(1234);
        assert_eq!(lumen_surface_card_create(&mut handle, &d), -2);
        assert_eq!(handle.id, 1234, "a full pool leaves the handle alone");

        lumen_surface_card_destroy(h(500));
        lumen_surface_card_destroy(h(500));
        lumen_surface_card_destroy(h(MAX_SURFACE_CARDS));
        assert_eq!(lumen_surface_card_get_count(), MAX_SURFACE_CARDS - 1);
        let d2 = desc(2);
        assert_eq!(lumen_surface_card_create(&mut handle, &d2), 0);
        assert_eq!(handle.id, 500);
        assert_eq!(card(500).mesh_id, 2);
    }
}

#[test]
fn generate_for_mesh_makes_six_faces() {
    let _g = fresh();
    unsafe {
        let mut out = [h(0); 6];
        let mut count = 0;
        assert_eq!(
            lumen_surface_card_generate_for_mesh(7, out.as_mut_ptr(), &mut count),
            0
        );
        assert_eq!(count, 6);
        for (i, handle) in out.iter().enumerate() {
            let c = card(handle.id);
            assert_eq!(handle.id, i as u32);
            assert_eq!(c.mesh_id, 7);
            assert_eq!(bits(c.position), bits(Vec3::new(0.0, 0.0, 0.0)));
            assert_eq!(bits(c.extent), bits(Vec3::new(1.0, 1.0, 1.0)));
            let n = NORMALS[i];
            assert_eq!(bits(c.normal), bits(Vec3::new(n[0], n[1], n[2])));
        }
        assert_eq!(lumen_surface_card_get_count(), 6);
    }
}

#[test]
fn generate_for_mesh_rolls_back_when_full() {
    let _g = fresh();
    unsafe {
        let d = desc(1);
        for _ in 0..MAX_SURFACE_CARDS - 3 {
            let mut handle = h(0);
            assert_eq!(lumen_surface_card_create(&mut handle, &d), 0);
        }
        let mut out = [h(4242); 6];
        let mut count = 9;
        assert_eq!(
            lumen_surface_card_generate_for_mesh(8, out.as_mut_ptr(), &mut count),
            -2
        );
        assert_eq!(count, 0);
        assert_eq!(lumen_surface_card_get_count(), MAX_SURFACE_CARDS - 3);
        assert_eq!(out.map(|x| x.id), [1021, 1022, 1023, 4242, 4242, 4242]);
        assert!(!lumen_surface_card_is_valid(h(1021)));
        // The rolled-back slots keep the data the failed call wrote.
        assert_eq!(card(1021).mesh_id, 8);
    }
}

#[test]
fn stubs_do_nothing() {
    let _g = fresh();
    unsafe {
        assert_eq!(lumen_surface_card_update(h(3), ptr::null(), 16), 0);
        lumen_surface_card_mark_dirty(h(3));
        assert_eq!(lumen_surface_card_process_pending(), 0);
        lumen_surface_card_debug_print();
        assert_eq!(lumen_surface_card_get_count(), 0);
    }
}
