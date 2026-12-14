//! The light registry from `src/engine/lighting/light_system.c`, ported to
//! Rust. Every export keeps its C name and ABI (`light_system.h`).
//!
//! The registry is a fixed table of [`MAX_LIGHTS`] slots in static storage.
//! `light_system_create_light` takes the first free slot, zeroes it, fills in
//! the per-type defaults and hands out the next id (ids start at 1 and are
//! never reused until shutdown); `light_system_get_all_lights` copies the
//! active lights, in slot order, into a second static array and returns it.
//! Status lines go to `printf`, word for word as in C.
//!
//! Behaviour matches C exactly, quirks included:
//! - `next_id` is a `uint32_t` that wraps; after 2^32 - 1 lights a create
//!   returns id 0, which callers read as failure, though the slot is taken.
//! - Lookups match on the stored `base.id`, which callers may overwrite
//!   through the pointer `light_system_get_light` returns.
//! - Destroy only clears the slot's active flag; the light's data stays.
//! - The packed array returned by `light_system_get_all_lights` is not
//!   cleared: entries past the returned count keep older copies, and shutdown
//!   leaves it as it was.
//! - `light_system_update` and `light_system_prune` do nothing.
//!
//! Like C, the registry is not thread-safe: callers must not use it from two
//! threads at once.

#![allow(
    clippy::missing_safety_doc,
    reason = "every export mirrors a C function; the C header is the contract"
)]

mod c;
#[cfg(test)]
mod tests;
mod types;

pub use types::{
    DirectionalLight, LIGHT_TYPE_AREA, LIGHT_TYPE_DIRECTIONAL, LIGHT_TYPE_POINT, LIGHT_TYPE_SKY,
    LIGHT_TYPE_SPOT, Light, LightBase, LightType, PointLight, SkyLight, SpotLight, Vec3,
};

use core::cell::UnsafeCell;
use core::ptr;

/// `MAX_LIGHTS`: the number of slots.
pub const MAX_LIGHTS: usize = 1024;

/// C `LightSystemState`.
struct State {
    lights: [Light; MAX_LIGHTS],
    active: [bool; MAX_LIGHTS],
    active_count: u32,
    next_id: u32,
    initialized: bool,
}

/// A static the C code mutates freely. Like C, nothing serialises access;
/// see the crate documentation.
struct Global<T>(UnsafeCell<T>);

// SAFETY: the C API is single-threaded by contract; this only lets the static
// exist. Every access goes through the exports, which callers must not run
// concurrently (as in C).
unsafe impl<T> Sync for Global<T> {}

/// `static LightSystemState state = {0};`
static STATE: Global<State> = Global(UnsafeCell::new(State {
    lights: [Light::ZERO; MAX_LIGHTS],
    active: [false; MAX_LIGHTS],
    active_count: 0,
    next_id: 0,
    initialized: false,
}));

/// `static Light packed_lights[MAX_LIGHTS];` inside
/// `light_system_get_all_lights`.
static PACKED: Global<[Light; MAX_LIGHTS]> = Global(UnsafeCell::new([Light::ZERO; MAX_LIGHTS]));

/// The registry state.
///
/// # Safety
/// No other reference to the state may be live; see [`Global`].
unsafe fn state() -> &'static mut State {
    // SAFETY: the caller guarantees exclusive access.
    unsafe { &mut *STATE.0.get() }
}

/// `memset(&state, 0, sizeof(LightSystemState))`.
fn zero_state(s: &mut State) {
    // SAFETY: every field of `State` is valid as all-zero bytes (bools false,
    // integers 0, lights all zero bytes).
    unsafe { ptr::write_bytes(ptr::from_mut(s), 0, 1) };
}

/// Initialises the registry; does nothing if it already is. Always returns
/// true.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn light_system_init() -> bool {
    // SAFETY: single-threaded by contract.
    let s = unsafe { state() };
    if s.initialized {
        return true;
    }

    zero_state(s);
    s.next_id = 1;
    s.initialized = true;

    // SAFETY: the format takes one int.
    unsafe {
        c::printf(
            c"[LightSystem] Initialized. Max lights: %d\n".as_ptr(),
            MAX_LIGHTS as core::ffi::c_int,
        );
    }
    true
}

/// Clears every light and marks the registry uninitialised.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn light_system_shutdown() {
    // SAFETY: single-threaded by contract.
    let s = unsafe { state() };
    if !s.initialized {
        return;
    }

    zero_state(s);
    // SAFETY: the format takes no arguments.
    unsafe { c::printf(c"[LightSystem] Shutdown.\n".as_ptr()) };
}

/// Does nothing (C: "Future: Animate lights, update shadow maps, etc.").
#[unsafe(no_mangle)]
pub unsafe extern "C" fn light_system_update(delta_time: f32) {
    // SAFETY: single-threaded by contract.
    let s = unsafe { state() };
    if !s.initialized {
        return;
    }
    let _ = delta_time;
}

/// Takes the first free slot for a light of `type_` with its defaults and
/// returns its id; 0 if the registry is not initialised or full.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn light_system_create_light(type_: LightType) -> u32 {
    // SAFETY: single-threaded by contract.
    let s = unsafe { state() };
    if !s.initialized {
        return 0;
    }

    let Some(slot) = s.active.iter().position(|&a| !a) else {
        // SAFETY: the format takes one int.
        unsafe {
            c::printf(
                c"[LightSystem] Error: Max lights reached (%d)\n".as_ptr(),
                MAX_LIGHTS as core::ffi::c_int,
            );
        }
        return 0;
    };

    let light = &mut s.lights[slot];
    *light = Light::ZERO;

    let id = s.next_id;
    s.next_id = s.next_id.wrapping_add(1);
    // SAFETY: every member of `Light` is plain data valid for any bytes; the
    // writes go through the member that C writes.
    let out = unsafe {
        light.base.id = id;
        light.base.type_ = type_;
        light.base.enabled = true;
        light.base.cast_shadows = false;
        light.base.intensity = 1.0;
        light.base.color = Vec3::new(1.0, 1.0, 1.0);
        light.base.shadow_bias = 0.005;
        light.base.shadow_normal_bias = 0.005;
        light.base.shadow_map_resolution = 1024;

        match type_ {
            LIGHT_TYPE_DIRECTIONAL => {
                light.directional.direction = Vec3::new(0.0, -1.0, 0.0);
            }
            LIGHT_TYPE_POINT => {
                light.point.range = 10.0;
                light.point.constant_attenuation = 1.0;
                light.point.linear_attenuation = 0.09;
                light.point.quadratic_attenuation = 0.032;
            }
            LIGHT_TYPE_SPOT => {
                light.spot.range = 10.0;
                light.spot.direction = Vec3::new(0.0, -1.0, 0.0);
                light.spot.inner_cone_angle = 0.5;
                light.spot.outer_cone_angle = 0.7;
                light.spot.constant_attenuation = 1.0;
                light.spot.linear_attenuation = 0.09;
                light.spot.quadratic_attenuation = 0.032;
            }
            _ => {}
        }
        light.base.id
    };

    s.active[slot] = true;
    s.active_count = s.active_count.wrapping_add(1);

    out
}

/// The slot index of the active light whose stored id is `id`.
fn find(s: &State, id: u32) -> Option<usize> {
    // SAFETY: `base` is the common prefix of every member; any bytes are a
    // valid `LightBase` (bools are only ever written as 0 or 1 here, and the
    // comparison reads only `id`).
    (0..MAX_LIGHTS).find(|&i| s.active[i] && unsafe { s.lights[i].base.id } == id)
}

/// Frees the slot of light `id`; prints a warning if there is none.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn light_system_destroy_light(id: u32) {
    // SAFETY: single-threaded by contract.
    let s = unsafe { state() };
    if !s.initialized || id == 0 {
        return;
    }

    if let Some(i) = find(s, id) {
        s.active[i] = false;
        s.active_count = s.active_count.wrapping_sub(1);
        return;
    }

    // SAFETY: the format takes one unsigned int.
    unsafe {
        c::printf(
            c"[LightSystem] Warning: distinct light %u not found.\n".as_ptr(),
            id,
        );
    }
}

/// The light with id `id`, for modification; NULL if there is none.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn light_system_get_light(id: u32) -> *mut Light {
    // SAFETY: single-threaded by contract.
    let s = unsafe { state() };
    if !s.initialized || id == 0 {
        return ptr::null_mut();
    }

    match find(s, id) {
        Some(i) => ptr::from_mut(&mut s.lights[i]),
        None => ptr::null_mut(),
    }
}

/// Copies the active lights, in slot order, into a static array and returns
/// it, with their number in `*out_count` (if not NULL). Returns NULL (count
/// 0) if the registry is not initialised.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn light_system_get_all_lights(out_count: *mut u32) -> *const Light {
    // SAFETY: single-threaded by contract.
    let s = unsafe { state() };
    if !s.initialized {
        if !out_count.is_null() {
            // SAFETY: the caller passes NULL or a writable count.
            unsafe { *out_count = 0 };
        }
        return ptr::null();
    }

    // SAFETY: single-threaded by contract; nothing else borrows `PACKED`.
    let packed = unsafe { &mut *PACKED.0.get() };
    let mut count: u32 = 0;
    for i in 0..MAX_LIGHTS {
        if s.active[i] {
            // A `Light` copy keeps every byte (`raw` covers all of it), like
            // C's struct assignment.
            packed[count as usize] = s.lights[i];
            count += 1;
        }
    }

    if !out_count.is_null() {
        // SAFETY: the caller passes NULL or a writable count.
        unsafe { *out_count = count };
    }
    packed.as_ptr()
}

/// Does nothing (C: "mostly irrelevant with the current slot system").
#[unsafe(no_mangle)]
pub unsafe extern "C" fn light_system_prune() {}
