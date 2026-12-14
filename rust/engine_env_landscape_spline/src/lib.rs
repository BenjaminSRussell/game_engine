//! The landscape spline from `src/engine/environment/landscape_spline.c`
//! (byte-identical copy: `src/engine/environment/landscape/landscape_spline.c`),
//! ported to Rust. Every export keeps its C name and ABI
//! (`src/engine/include/environment/landscape_spline.h`).
//!
//! The C module is mostly a stub and the port keeps it that way:
//! - `landscape_spline_add_point` stores the position (all four lanes, as the
//!   C struct copy does) and the width; it never touches the tangents or the
//!   roll. The C code also reads the previous three positions into unused
//!   locals when there are three or more points; that has no effect and is
//!   not reproduced.
//! - `landscape_spline_eval_position` interpolates linearly between control
//!   points (the static `hermite_eval` in C is never called and is not
//!   ported).
//! - `landscape_spline_eval_tangent` returns `(0, 1, 0)` for a NULL or short
//!   spline and `(1, 0, 0)` otherwise.
//! - `landscape_spline_generate_mesh` does nothing and never calls the
//!   callback.
//!
//! Deliberate differences from the C code (all in undefined behaviour or in
//! values C leaves uninitialised):
//! - `(u32)segment_t` for a `segment_t` outside the `u32` range (`<= -1`,
//!   `>= 2^32`, infinities) uses Rust's saturating `as u32`. C's conversion is
//!   undefined there (the parity test does not draw such `t`); AArch64's
//!   `fcvtzu` saturates the same way. x86-64 GCC keeps the low 32 bits of a
//!   64-bit truncation, so for such `t` C on x86-64 may pick another segment
//!   (for example `t * (n - 1) = -1.5` returns the last point in C on x86-64
//!   and extrapolates from the first segment here). NaN gives index 0 on all
//!   three.
//! - The fourth lane of the interpolated position is left uninitialised in C;
//!   the port sets it to 0.

#![allow(
    clippy::missing_safety_doc,
    reason = "every export mirrors a C function; the C header is the contract"
)]
#![allow(
    improper_ctypes,
    improper_ctypes_definitions,
    reason = "Vec3 carries a float32x4_t / __m128 member, which rustc calls FFI-unsafe, \
              but it mirrors the C union exactly; that is what fixes the calling convention"
)]

mod c;
#[cfg(test)]
mod tests;

use core::ffi::c_char;
use core::mem::{offset_of, size_of};
use core::ptr;

pub use engine_math::ffi::CVec3 as Vec3;

/// `SPLINE_MAX_POINTS`.
pub const SPLINE_MAX_POINTS: usize = 128;

/// C `SplineControlPoint`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct SplineControlPoint {
    /// Control point position.
    pub position: Vec3,
    /// Incoming tangent (never written).
    pub tangent_in: Vec3,
    /// Outgoing tangent (never written).
    pub tangent_out: Vec3,
    /// Road width at this point.
    pub width: f32,
    /// Roll (never written).
    pub roll: f32,
}

/// C `LandscapeSpline`.
#[repr(C)]
pub struct LandscapeSpline {
    /// Control points; the first `point_count` are in use.
    pub points: [SplineControlPoint; SPLINE_MAX_POINTS],
    /// Number of control points in use.
    pub point_count: u32,
    /// Closed loop flag (never read).
    pub closed_loop: bool,
    /// Tessellation detail; 1.0 after create.
    pub segment_length: f32,
    /// Profile mesh path (never read).
    pub mesh_profile_path: [c_char; 128],
}

const _: () = {
    assert!(size_of::<Vec3>() == 16);
    assert!(size_of::<SplineControlPoint>() == 64);
    assert!(offset_of!(SplineControlPoint, tangent_in) == 16);
    assert!(offset_of!(SplineControlPoint, tangent_out) == 32);
    assert!(offset_of!(SplineControlPoint, width) == 48);
    assert!(offset_of!(SplineControlPoint, roll) == 52);
    assert!(offset_of!(LandscapeSpline, point_count) == 8192);
    assert!(offset_of!(LandscapeSpline, closed_loop) == 8196);
    assert!(offset_of!(LandscapeSpline, segment_length) == 8200);
    assert!(offset_of!(LandscapeSpline, mesh_profile_path) == 8204);
    assert!(size_of::<LandscapeSpline>() == 8336);
};

/// `void (*callback)(Vec3 p1, Vec3 p2, Vec3 p3, Vec3 normal)`.
pub type MeshFn = Option<unsafe extern "C" fn(Vec3, Vec3, Vec3, Vec3)>;

const fn vec3(x: f32, y: f32, z: f32) -> Vec3 {
    Vec3 { e: [x, y, z, 0.0] }
}

/// Pointer to `spline->points[i]`, unchecked like the C array access.
///
/// # Safety
/// `spline` must be live and `i` inside the allocation, as C requires.
unsafe fn point(spline: *mut LandscapeSpline, i: u32) -> *mut SplineControlPoint {
    // SAFETY: guaranteed by the caller.
    unsafe {
        ptr::addr_of_mut!((*spline).points)
            .cast::<SplineControlPoint>()
            .add(i as usize)
    }
}

/// `LandscapeSpline *landscape_spline_create(void)`. The spline is `calloc`ed
/// (callers may release it with `free` or [`landscape_spline_destroy`]).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn landscape_spline_create() -> *mut LandscapeSpline {
    // SAFETY: plain allocation; an all-zero spline is valid.
    let spline = unsafe { c::calloc(1, size_of::<LandscapeSpline>()) }.cast::<LandscapeSpline>();
    if !spline.is_null() {
        // SAFETY: `spline` is a fresh, zeroed allocation of the right size.
        unsafe { (*spline).segment_length = 1.0 };
    }
    spline
}

/// `void landscape_spline_destroy(LandscapeSpline *spline)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn landscape_spline_destroy(spline: *mut LandscapeSpline) {
    if !spline.is_null() {
        // SAFETY: the caller passes a spline from `landscape_spline_create`
        // (C `calloc`) or NULL.
        unsafe { c::free(spline.cast()) };
    }
}

/// `void landscape_spline_add_point(LandscapeSpline *spline, Vec3 pos, f32 width)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn landscape_spline_add_point(
    spline: *mut LandscapeSpline,
    pos: Vec3,
    width: f32,
) {
    if spline.is_null() {
        return;
    }
    // SAFETY: the caller passes a live spline; the index is below
    // SPLINE_MAX_POINTS.
    unsafe {
        let count = (*spline).point_count;
        if count as usize >= SPLINE_MAX_POINTS {
            return;
        }
        (*spline).point_count = count + 1;
        let pt = point(spline, count);
        (*pt).position = pos;
        (*pt).width = width;
    }
}

/// `Vec3 landscape_spline_eval_position(LandscapeSpline *spline, f32 t)`:
/// linear interpolation between control points, `t` in `[0, 1]` across the
/// whole spline.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn landscape_spline_eval_position(
    spline: *mut LandscapeSpline,
    t: f32,
) -> Vec3 {
    // SAFETY: the caller passes a live spline (or NULL) whose point_count
    // does not exceed SPLINE_MAX_POINTS, as C requires.
    unsafe {
        if spline.is_null() || (*spline).point_count < 2 {
            return vec3(0.0, 0.0, 0.0);
        }

        let total_segments = ((*spline).point_count - 1) as f32;
        let segment_t = t * total_segments;
        // C `(u32)segment_t`; see the crate docs for out-of-range values.
        let index = segment_t as u32;
        let local_t = segment_t - index as f32;

        if index >= (*spline).point_count - 1 {
            return (*point(spline, (*spline).point_count - 1)).position;
        }

        let p0 = (*point(spline, index)).position.e;
        let p1 = (*point(spline, index + 1)).position.e;

        vec3(
            p0[0] + local_t * (p1[0] - p0[0]),
            p0[1] + local_t * (p1[1] - p0[1]),
            p0[2] + local_t * (p1[2] - p0[2]),
        )
    }
}

/// `Vec3 landscape_spline_eval_tangent(LandscapeSpline *spline, f32 t)`:
/// `(0, 1, 0)` for a NULL or short spline, otherwise the stub `(1, 0, 0)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn landscape_spline_eval_tangent(
    spline: *mut LandscapeSpline,
    _t: f32,
) -> Vec3 {
    // SAFETY: the caller passes a live spline or NULL.
    if spline.is_null() || unsafe { (*spline).point_count } < 2 {
        return vec3(0.0, 1.0, 0.0);
    }
    vec3(1.0, 0.0, 0.0)
}

/// `void landscape_spline_generate_mesh(LandscapeSpline *spline,
/// void (*callback)(Vec3 p1, Vec3 p2, Vec3 p3, Vec3 normal))`. A stub, as in
/// C: it never calls the callback.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn landscape_spline_generate_mesh(
    _spline: *mut LandscapeSpline,
    _callback: MeshFn,
) {
}
