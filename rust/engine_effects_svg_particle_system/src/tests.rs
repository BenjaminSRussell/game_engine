use super::*;
use core::ffi::{c_int, c_uint};
use core::mem::{align_of, offset_of};

unsafe extern "C" {
    fn srand(seed: c_uint);
    fn rand() -> c_int;
}

/// glibc keeps one `rand` state for the process; the tests that draw from
/// it run one at a time.
static RAND_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn config(max_particles: u32, spawn_rate: u32) -> SVGParticleEmitterConfig {
    SVGParticleEmitterConfig {
        max_particles,
        spawn_rate,
        lifetime_min: 1.0,
        lifetime_max: 2.0,
        scale_min: 0.5,
        scale_max: 1.5,
        opacity: 0.8,
        gravity: 9.81,
        drag: 0.1,
        svg_shape: ptr::null_mut(),
        svg_element_count: 1,
    }
}

/// The C `_random_range`, written out from `rand` for the expectations.
fn expected_range(r: c_int, min: f32, max: f32) -> f32 {
    min + (r as f32 / c::RAND_MAX as f32) * (max - min)
}

#[test]
fn layouts_match_c() {
    assert_eq!(size_of::<SVGParticleSpawnParams>(), 28);
    assert_eq!(size_of::<SVGParticle>(), 64);
    assert_eq!(offset_of!(SVGParticle, color), 44);
    assert_eq!(offset_of!(SVGParticle, active), 60);
    assert_eq!(size_of::<SVGParticleEmitterConfig>(), 56);
    assert_eq!(offset_of!(SVGParticleEmitterConfig, svg_shape), 40);
    assert_eq!(offset_of!(SVGParticleEmitterConfig, svg_element_count), 48);
    assert_eq!(size_of::<SVGParticleEmitter>(), 96);
    assert_eq!(offset_of!(SVGParticleEmitter, particles), 56);
    assert_eq!(offset_of!(SVGParticleEmitter, emission_accumulator), 72);
    assert_eq!(offset_of!(SVGParticleEmitter, is_emitting), 76);
    assert_eq!(offset_of!(SVGParticleEmitter, position), 80);
    assert_eq!(align_of::<SVGParticleEmitter>(), 8);
    assert_eq!(size_of::<SVGParticleSystem>(), 24);
    assert_eq!(offset_of!(SVGParticleSystem, delta_time), 16);
}

#[test]
fn null_arguments_are_ignored() {
    unsafe {
        svg_particle_system_destroy(ptr::null_mut());
        svg_particle_emitter_destroy(ptr::null_mut());
        svg_particle_emitter_start(ptr::null_mut());
        svg_particle_emitter_stop(ptr::null_mut());
        svg_particle_emitter_burst(ptr::null_mut(), 5);
        svg_particle_emitter_set_position(ptr::null_mut(), 1.0, 2.0, 3.0);
        svg_particle_system_update(ptr::null_mut(), 0.1);
        assert_eq!(svg_particle_emitter_get_active_count(ptr::null()), 0);
        let mut n = 7u32;
        assert!(svg_particle_emitter_get_particles(ptr::null(), &mut n).is_null());
        assert_eq!(n, 7);
        let e = svg_particle_emitter_create(config(4, 0));
        assert!(svg_particle_emitter_get_particles(e, ptr::null_mut()).is_null());
        assert!(!svg_particle_system_add_emitter(ptr::null_mut(), e));
        let s = svg_particle_system_create(1);
        assert!(!svg_particle_system_add_emitter(s, ptr::null_mut()));
        svg_particle_system_destroy(s);
        svg_particle_emitter_destroy(e);
    }
}

#[test]
fn create_initialises_every_field() {
    unsafe {
        let s = svg_particle_system_create(3);
        assert!(!s.is_null());
        assert_eq!((*s).emitter_count, 0);
        assert_eq!((*s).max_emitters, 3);
        assert_eq!((*s).delta_time.to_bits(), 0);

        let e = svg_particle_emitter_create(config(5, 10));
        assert!(!e.is_null());
        assert_eq!((*e).particle_count, 0);
        assert_eq!((*e).active_count, 0);
        assert!(!(*e).is_emitting);
        assert_eq!((*e).position, [0.0; 3]);
        assert_eq!((*e).config.max_particles, 5);
        for i in 0..5 {
            assert!(!(*(*e).particles.add(i)).active);
            assert_eq!((*(*e).particles.add(i)).x.to_bits(), 0);
        }
        svg_particle_emitter_destroy(e);
        svg_particle_system_destroy(s);
    }
}

#[test]
fn burst_draws_rand_in_c_order_and_clamps() {
    let _guard = RAND_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    unsafe {
        let e = svg_particle_emitter_create(config(3, 0));
        svg_particle_emitter_set_position(e, 1.0, 2.0, 3.0);

        srand(42);
        let draws: Vec<c_int> = (0..12).map(|_| rand()).collect();
        let after = rand();
        srand(42);
        svg_particle_emitter_burst(e, 10);
        assert_eq!(rand(), after, "three particles draw exactly twelve numbers");

        assert_eq!((*e).particle_count, 3);
        assert_eq!((*e).active_count, 3);
        for (i, d) in draws.chunks(4).enumerate() {
            let p = &*(*e).particles.add(i);
            let spread = expected_range(d[0], -1.0, 1.0);
            assert_eq!(p.x, 1.0);
            assert_eq!(p.y, 2.0);
            assert_eq!(p.z, 3.0);
            assert_eq!(p.vx.to_bits(), (0.0 + spread * 0.5f32).to_bits());
            assert_eq!(p.vy.to_bits(), p.vx.to_bits());
            assert_eq!(p.vz.to_bits(), p.vx.to_bits());
            assert_eq!(p.scale.to_bits(), expected_range(d[1], 0.5, 1.5).to_bits());
            assert_eq!(
                p.rotation.to_bits(),
                expected_range(d[2], 0.0, ROTATION_RANGE).to_bits()
            );
            assert_eq!(
                p.max_lifetime.to_bits(),
                expected_range(d[3], 1.0, 2.0).to_bits()
            );
            assert_eq!(p.lifetime, 0.0);
            assert_eq!(p.opacity, 0.8);
            assert_eq!(p.color, [1.0, 1.0, 1.0, 0.8]);
            assert!(p.active);
        }

        // The pool is used once: a full emitter spawns nothing more.
        svg_particle_emitter_burst(e, 1);
        assert_eq!((*e).particle_count, 3);
        svg_particle_emitter_destroy(e);
    }
}

#[test]
fn update_moves_fades_and_expires() {
    let _guard = RAND_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    unsafe {
        let s = svg_particle_system_create(1);
        let e = svg_particle_emitter_create(config(2, 0));
        srand(7);
        svg_particle_emitter_burst(e, 2);
        assert!(svg_particle_system_add_emitter(s, e));
        assert!(!svg_particle_system_add_emitter(s, e), "the system is full");

        let slot = (*s).emitters;
        let p0 = *(*slot).particles;
        (*(*slot).particles.add(1)).max_lifetime = 0.05;

        svg_particle_system_update(s, 0.1);
        assert_eq!((*s).delta_time, 0.1);

        let p = &*(*slot).particles;
        let dt = 0.1f32;
        let mut vy = p0.vy - 9.81 * dt;
        let vx = p0.vx * (1.0 - 0.1 * dt);
        vy *= 1.0 - 0.1 * dt;
        assert_eq!(p.vx.to_bits(), vx.to_bits());
        assert_eq!(p.vy.to_bits(), vy.to_bits());
        assert_eq!(p.x.to_bits(), (p0.x + vx * dt).to_bits());
        assert_eq!(p.y.to_bits(), (p0.y + vy * dt).to_bits());
        let ratio = dt / p0.max_lifetime;
        assert_eq!(p.opacity.to_bits(), (0.8 * (1.0 - ratio * ratio)).to_bits());
        assert!(p.active);
        assert!(!(*(*slot).particles.add(1)).active, "lifetime passed max");
        assert_eq!((*slot).active_count, 1);
        // The system holds a copy: the original emitter's count is stale.
        assert_eq!((*e).active_count, 2);

        // Destroying a system that holds emitters is safe and leaves the
        // original emitter (and its shared pool) to its owner.
        svg_particle_system_destroy(s);
        assert!((*(*e).particles).active);
        svg_particle_emitter_destroy(e);
    }
}

#[test]
fn emission_accumulates_fractions() {
    let _guard = RAND_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    unsafe {
        let s = svg_particle_system_create(1);
        let e = svg_particle_emitter_create(config(100, 25));
        svg_particle_emitter_start(e);
        assert!(svg_particle_system_add_emitter(s, e));
        let slot = (*s).emitters;

        srand(1);
        svg_particle_system_update(s, 0.1); // 2.5 -> 2 spawned, 0.5 left
        assert_eq!((*slot).particle_count, 2);
        assert_eq!((*slot).emission_accumulator, 0.5);
        svg_particle_system_update(s, 0.02); // 0.5 + 0.5 -> 1 spawned
        assert_eq!((*slot).particle_count, 3);
        assert_eq!((*slot).emission_accumulator, 0.0);

        svg_particle_emitter_stop(slot);
        svg_particle_system_update(s, 1.0);
        assert_eq!((*slot).particle_count, 3);
        assert_eq!((*slot).emission_accumulator, 0.0);

        let mut n = 0;
        let parts = svg_particle_emitter_get_particles(slot, &mut n);
        assert_eq!(n, 3);
        assert_eq!(parts, (*e).particles.cast_const());
        svg_particle_system_destroy(s);
        svg_particle_emitter_destroy(e);
    }
}

#[test]
fn zero_capacity_creates_succeed() {
    unsafe {
        let s = svg_particle_system_create(0);
        // calloc(0, n) may return NULL; then create returns NULL too, as in C.
        if !s.is_null() {
            let e = svg_particle_emitter_create(config(0, 0));
            if !e.is_null() {
                assert!(!svg_particle_system_add_emitter(s, e));
                svg_particle_emitter_burst(e, 3);
                assert_eq!((*e).particle_count, 0);
                svg_particle_emitter_destroy(e);
            }
            svg_particle_system_destroy(s);
        }
    }
}
