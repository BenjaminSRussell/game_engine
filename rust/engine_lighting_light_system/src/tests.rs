//! Unit tests. The registry is process-wide static state, so every test takes
//! `LOCK` and starts from a shut-down registry.

use super::*;
use std::sync::{Mutex, MutexGuard};

static LOCK: Mutex<()> = Mutex::new(());

/// Serialises the tests and resets the registry.
fn fresh() -> MutexGuard<'static, ()> {
    let guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    // SAFETY: the lock serialises every test that touches the registry.
    unsafe { light_system_shutdown() };
    guard
}

fn bits(v: Vec3) -> [u32; 4] {
    v.lanes().map(f32::to_bits)
}

#[test]
fn uninitialised_calls_do_nothing() {
    let _g = fresh();
    unsafe {
        assert_eq!(light_system_create_light(LIGHT_TYPE_POINT), 0);
        assert!(light_system_get_light(1).is_null());
        let mut count = 7;
        assert!(light_system_get_all_lights(&mut count).is_null());
        assert_eq!(count, 0);
        assert!(light_system_get_all_lights(ptr::null_mut()).is_null());
        light_system_update(0.016);
        light_system_destroy_light(1);
        light_system_prune();
        light_system_shutdown();
    }
}

#[test]
fn create_sets_type_defaults() {
    let _g = fresh();
    unsafe {
        assert!(light_system_init());
        assert!(light_system_init());
        let d = light_system_create_light(LIGHT_TYPE_DIRECTIONAL);
        let p = light_system_create_light(LIGHT_TYPE_POINT);
        let s = light_system_create_light(LIGHT_TYPE_SPOT);
        let a = light_system_create_light(LIGHT_TYPE_AREA);
        assert_eq!((d, p, s, a), (1, 2, 3, 4));

        let l = &*light_system_get_light(d);
        assert_eq!(l.base.type_, LIGHT_TYPE_DIRECTIONAL);
        assert!(l.base.enabled && !l.base.cast_shadows);
        assert_eq!(l.base.intensity, 1.0);
        assert_eq!(bits(l.base.color), bits(Vec3::new(1.0, 1.0, 1.0)));
        assert_eq!(l.base.shadow_bias, 0.005);
        assert_eq!(l.base.shadow_normal_bias, 0.005);
        assert_eq!(l.base.shadow_map_resolution, 1024);
        assert_eq!(
            bits(l.directional.direction),
            bits(Vec3::new(0.0, -1.0, 0.0))
        );

        let l = &*light_system_get_light(p);
        assert_eq!(l.point.range, 10.0);
        assert_eq!(l.point.constant_attenuation, 1.0);
        assert_eq!(l.point.linear_attenuation, 0.09);
        assert_eq!(l.point.quadratic_attenuation, 0.032);
        assert_eq!(bits(l.point.position), [0; 4]);

        let l = &*light_system_get_light(s);
        assert_eq!(l.spot.range, 10.0);
        assert_eq!(bits(l.spot.direction), bits(Vec3::new(0.0, -1.0, 0.0)));
        assert_eq!(l.spot.inner_cone_angle, 0.5);
        assert_eq!(l.spot.outer_cone_angle, 0.7);
        assert_eq!(l.spot.quadratic_attenuation, 0.032);
        assert_eq!(l.spot.cookie_texture_id, 0);

        let l = &*light_system_get_light(a);
        assert_eq!(l.base.type_, LIGHT_TYPE_AREA);
        assert!(l.raw[48..].iter().all(|&b| b == 0));

        // An out-of-range type is stored as given, with base defaults only.
        let odd = light_system_create_light(-7);
        let l = &*light_system_get_light(odd);
        assert_eq!(l.base.type_, -7);
        assert!(l.raw[48..].iter().all(|&b| b == 0));
    }
}

#[test]
fn destroy_and_packed_list() {
    let _g = fresh();
    unsafe {
        light_system_init();
        let ids: Vec<u32> = (0..5)
            .map(|_| light_system_create_light(LIGHT_TYPE_SKY))
            .collect();
        light_system_destroy_light(ids[1]);
        light_system_destroy_light(ids[1]);
        light_system_destroy_light(0);
        assert!(light_system_get_light(ids[1]).is_null());
        assert!(light_system_get_light(0).is_null());

        let mut count = 0;
        let all = light_system_get_all_lights(&mut count);
        assert_eq!(count, 4);
        let got: Vec<u32> = (0..count as usize).map(|i| (*all.add(i)).base.id).collect();
        assert_eq!(got, [ids[0], ids[2], ids[3], ids[4]]);
        assert_eq!(state().active_count, 4);

        // The freed slot is reused first, with a fresh id.
        let again = light_system_create_light(LIGHT_TYPE_POINT);
        assert_eq!(again, 6);
        let all = light_system_get_all_lights(&mut count);
        assert_eq!(count, 5);
        assert_eq!((*all.add(1)).base.id, again);

        // Lookups use the stored id, which callers can change.
        (*light_system_get_light(ids[0])).base.id = 99;
        assert!(light_system_get_light(ids[0]).is_null());
        assert!(!light_system_get_light(99).is_null());
        light_system_destroy_light(99);
        assert!(light_system_get_light(99).is_null());
    }
}

#[test]
fn full_table_and_id_wrap() {
    let _g = fresh();
    unsafe {
        light_system_init();
        for i in 0..MAX_LIGHTS {
            assert_eq!(light_system_create_light(LIGHT_TYPE_POINT), i as u32 + 1);
        }
        assert_eq!(light_system_create_light(LIGHT_TYPE_POINT), 0);
        let mut count = 0;
        light_system_get_all_lights(&mut count);
        assert_eq!(count as usize, MAX_LIGHTS);

        light_system_destroy_light(10);
        state().next_id = u32::MAX;
        assert_eq!(light_system_create_light(LIGHT_TYPE_SPOT), u32::MAX);
        light_system_destroy_light(u32::MAX);
        // next_id wrapped to 0: the create takes the slot but returns 0.
        assert_eq!(light_system_create_light(LIGHT_TYPE_SPOT), 0);
        assert_eq!(state().active_count as usize, MAX_LIGHTS);

        light_system_shutdown();
        assert!(!state().initialized);
        assert_eq!(state().active_count, 0);
        light_system_init();
        assert_eq!(light_system_create_light(LIGHT_TYPE_POINT), 1);
    }
}
