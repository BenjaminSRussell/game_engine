//! The SVG particle system from
//! `src/engine/effects/svg_particles/svg_particle_system.c`, ported to Rust.
//! Every export keeps its C name and ABI (`svg_particle_system.h`). The
//! renderer (`svg_particle_renderer.c`) stays in C and reads these structs
//! directly, so they keep the C layout ([`types`]). Memory comes from the C
//! library `malloc`/`calloc`/`free` and the random spread from the C library
//! `rand`, as in C ([`c`]), so C code can free what the port allocates and a
//! seeded `srand` gives the same particles.
//!
//! Deliberate differences from the C code:
//! - `svg_particle_system_destroy` frees only the emitter array and the
//!   system. C also called `svg_particle_emitter_destroy(&system->emitters[i])`
//!   on every slot, which frees the slot's address: for slot 0 that is the
//!   array itself (freed again right after), for later slots an interior
//!   pointer. Any system with an emitter therefore corrupted the heap or
//!   aborted. The slots are copies made by `svg_particle_system_add_emitter`
//!   that share the original emitter's particle buffer, and every caller in
//!   the tree (`svg_particles_example.c`) destroys that original emitter
//!   itself, so the buffers are not freed here either.
//! - `svg_particle_system_update` converts the emission accumulator to
//!   `uint32_t` with Rust's saturating `as`. In C a negative (at or below -1),
//!   NaN or too large accumulator is undefined behaviour (x86-64 wraps,
//!   arm64 saturates); for every value C defines the results are the same.
//!
//! Every other behaviour matches C, including the quirks: a burst spreads all
//! three velocity components by the same random value; `particle_count` never
//! shrinks, so a pool is used once; the system keeps a copy of each added
//! emitter, so changes to the copy (bursts, counts) do not show in the
//! original and the reverse, while both share one particle buffer.

#![allow(
    clippy::missing_safety_doc,
    reason = "every export mirrors a C function; the C header is the contract"
)]

mod c;
#[cfg(test)]
mod tests;
mod types;

pub use types::{
    SVGElement, SVGParticle, SVGParticleEmitter, SVGParticleEmitterConfig, SVGParticleSpawnParams,
    SVGParticleSystem,
};

use core::mem::size_of;
use core::ptr;

/// `2.0f * 3.14159f`, the rotation range in `_spawn_particle`. C uses this
/// truncated pi, not `M_PI`, so the port does too.
#[allow(
    clippy::approx_constant,
    reason = "the C code's literal, kept for bit parity"
)]
const ROTATION_RANGE: f32 = 2.0 * 3.14159;

/// `_random_range`: `min + ((float)rand() / RAND_MAX) * (max - min)`.
fn random_range(min: f32, max: f32) -> f32 {
    // SAFETY: `rand` has no preconditions.
    let r = unsafe { c::rand() } as f32 / c::RAND_MAX as f32;
    min + r * (max - min)
}

/// `_spawn_particle`, with C's order of `rand` calls: spread, scale,
/// rotation, lifetime.
unsafe fn spawn_particle(
    emitter: *const SVGParticleEmitter,
    particle: *mut SVGParticle,
    spawn_params: SVGParticleSpawnParams,
) {
    // SAFETY: the caller passes a live emitter and a slot of its pool.
    unsafe {
        let p = &mut *particle;
        let config = &(*emitter).config;
        p.x = spawn_params.x;
        p.y = spawn_params.y;
        p.z = spawn_params.z;

        let spread = random_range(-1.0, 1.0);
        p.vx = spawn_params.velocity_x + spread * spawn_params.velocity_spread;
        p.vy = spawn_params.velocity_y + spread * spawn_params.velocity_spread;
        p.vz = spawn_params.velocity_z + spread * spawn_params.velocity_spread;

        p.scale = random_range(config.scale_min, config.scale_max);
        p.rotation = random_range(0.0, ROTATION_RANGE);

        p.lifetime = 0.0;
        p.max_lifetime = random_range(config.lifetime_min, config.lifetime_max);

        p.opacity = config.opacity;
        p.color[0] = 1.0;
        p.color[1] = 1.0;
        p.color[2] = 1.0;
        p.color[3] = config.opacity;

        p.active = true;
    }
}

/// `_update_particle`.
fn update_particle(p: &mut SVGParticle, delta_time: f32, gravity: f32, drag: f32) {
    if !p.active {
        return;
    }

    p.lifetime += delta_time;

    if p.lifetime >= p.max_lifetime {
        p.active = false;
        return;
    }

    p.vy -= gravity * delta_time;

    p.vx *= 1.0 - drag * delta_time;
    p.vy *= 1.0 - drag * delta_time;
    p.vz *= 1.0 - drag * delta_time;

    p.x += p.vx * delta_time;
    p.y += p.vy * delta_time;
    p.z += p.vz * delta_time;

    let life_ratio = p.lifetime / p.max_lifetime;
    p.opacity = p.color[3] * (1.0 - life_ratio * life_ratio);
}

/// Creates a system with room for `max_emitters` emitters; NULL if an
/// allocation fails.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn svg_particle_system_create(max_emitters: u32) -> *mut SVGParticleSystem {
    // SAFETY: plain C allocations; every field is written before returning.
    unsafe {
        let system = c::malloc(size_of::<SVGParticleSystem>()).cast::<SVGParticleSystem>();
        if system.is_null() {
            return ptr::null_mut();
        }

        let emitters = c::calloc(max_emitters as usize, size_of::<SVGParticleEmitter>())
            .cast::<SVGParticleEmitter>();
        if emitters.is_null() {
            c::free(system.cast());
            return ptr::null_mut();
        }

        system.write(SVGParticleSystem {
            emitters,
            emitter_count: 0,
            max_emitters,
            delta_time: 0.0,
        });
        system
    }
}

/// Frees the emitter array and the system. See the crate docs: unlike C, it
/// does not call `svg_particle_emitter_destroy` on the array slots.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn svg_particle_system_destroy(system: *mut SVGParticleSystem) {
    if system.is_null() {
        return;
    }
    // SAFETY: the caller passes a system from `svg_particle_system_create`.
    unsafe {
        c::free((*system).emitters.cast());
        c::free(system.cast());
    }
}

/// Creates an emitter with a zeroed pool of `config.max_particles`
/// particles; NULL if an allocation fails.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn svg_particle_emitter_create(
    config: SVGParticleEmitterConfig,
) -> *mut SVGParticleEmitter {
    // SAFETY: plain C allocations; every field is written before returning.
    unsafe {
        let emitter = c::malloc(size_of::<SVGParticleEmitter>()).cast::<SVGParticleEmitter>();
        if emitter.is_null() {
            return ptr::null_mut();
        }

        let particles = c::calloc(config.max_particles as usize, size_of::<SVGParticle>())
            .cast::<SVGParticle>();
        if particles.is_null() {
            c::free(emitter.cast());
            return ptr::null_mut();
        }

        emitter.write(SVGParticleEmitter {
            config,
            particles,
            particle_count: 0,
            active_count: 0,
            emission_accumulator: 0.0,
            is_emitting: false,
            position: [0.0; 3],
        });
        emitter
    }
}

/// Frees the emitter's pool and the emitter.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn svg_particle_emitter_destroy(emitter: *mut SVGParticleEmitter) {
    if emitter.is_null() {
        return;
    }
    // SAFETY: the caller passes an emitter from `svg_particle_emitter_create`.
    unsafe {
        c::free((*emitter).particles.cast());
        c::free(emitter.cast());
    }
}

/// Copies `*emitter` into the next free slot; false if either is NULL or
/// the system is full.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn svg_particle_system_add_emitter(
    system: *mut SVGParticleSystem,
    emitter: *mut SVGParticleEmitter,
) -> bool {
    if system.is_null() || emitter.is_null() {
        return false;
    }
    // SAFETY: the caller passes a live system and emitter.
    unsafe {
        let s = &mut *system;
        if s.emitter_count >= s.max_emitters {
            return false;
        }
        let slot = s.emitter_count as usize;
        s.emitter_count += 1;
        *s.emitters.add(slot) = *emitter;
    }
    true
}

/// Sets the emitter position.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn svg_particle_emitter_set_position(
    emitter: *mut SVGParticleEmitter,
    x: f32,
    y: f32,
    z: f32,
) {
    if emitter.is_null() {
        return;
    }
    // SAFETY: the caller passes a live emitter.
    unsafe { (*emitter).position = [x, y, z] };
}

/// Turns emission on.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn svg_particle_emitter_start(emitter: *mut SVGParticleEmitter) {
    if emitter.is_null() {
        return;
    }
    // SAFETY: the caller passes a live emitter.
    unsafe { (*emitter).is_emitting = true };
}

/// Turns emission off.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn svg_particle_emitter_stop(emitter: *mut SVGParticleEmitter) {
    if emitter.is_null() {
        return;
    }
    // SAFETY: the caller passes a live emitter.
    unsafe { (*emitter).is_emitting = false };
}

/// Spawns up to `count` particles at the emitter position from the unused
/// end of the pool.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn svg_particle_emitter_burst(emitter: *mut SVGParticleEmitter, count: u32) {
    if emitter.is_null() {
        return;
    }
    // SAFETY: the caller passes a live emitter whose pool holds
    // `config.max_particles` particles.
    unsafe {
        let max = (*emitter).config.max_particles;
        let count = if count > max { max } else { count };

        let position = (*emitter).position;
        let params = SVGParticleSpawnParams {
            x: position[0],
            y: position[1],
            z: position[2],
            velocity_x: 0.0,
            velocity_y: 0.0,
            velocity_z: 0.0,
            velocity_spread: 0.5,
        };

        let mut i = 0;
        while i < count && (*emitter).particle_count < (*emitter).config.max_particles {
            let slot = (*emitter).particle_count as usize;
            (*emitter).particle_count += 1;
            spawn_particle(emitter, (*emitter).particles.add(slot), params);
            (*emitter).active_count += 1;
            i += 1;
        }
    }
}

/// Emits (for emitting emitters) and advances every particle of every
/// emitter in the system by `delta_time`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn svg_particle_system_update(
    system: *mut SVGParticleSystem,
    delta_time: f32,
) {
    if system.is_null() {
        return;
    }
    // SAFETY: the caller passes a live system whose first `emitter_count`
    // slots hold emitters with live pools.
    unsafe {
        (*system).delta_time = delta_time;

        for i in 0..(*system).emitter_count as usize {
            let emitter = (*system).emitters.add(i);

            if (*emitter).is_emitting {
                (*emitter).emission_accumulator += (*emitter).config.spawn_rate as f32 * delta_time;

                let particles_to_spawn = (*emitter).emission_accumulator as u32;
                if particles_to_spawn > 0 {
                    svg_particle_emitter_burst(emitter, particles_to_spawn);
                    (*emitter).emission_accumulator -= particles_to_spawn as f32;
                }
            }

            let mut active_count = 0u32;
            for j in 0..(*emitter).particle_count as usize {
                let particle = &mut *(*emitter).particles.add(j);
                update_particle(
                    particle,
                    delta_time,
                    (*emitter).config.gravity,
                    (*emitter).config.drag,
                );
                if particle.active {
                    active_count += 1;
                }
            }
            (*emitter).active_count = active_count;
        }
    }
}

/// The active count from the last update or burst; 0 for NULL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn svg_particle_emitter_get_active_count(
    emitter: *const SVGParticleEmitter,
) -> u32 {
    if emitter.is_null() {
        return 0;
    }
    // SAFETY: the caller passes a live emitter.
    unsafe { (*emitter).active_count }
}

/// The particle pool, with the number of handed-out entries in `*out_count`;
/// NULL (and `*out_count` untouched) if either pointer is NULL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn svg_particle_emitter_get_particles(
    emitter: *const SVGParticleEmitter,
    out_count: *mut u32,
) -> *const SVGParticle {
    if emitter.is_null() || out_count.is_null() {
        return ptr::null();
    }
    // SAFETY: the caller passes a live emitter and a writable count.
    unsafe {
        *out_count = (*emitter).particle_count;
        (*emitter).particles
    }
}
