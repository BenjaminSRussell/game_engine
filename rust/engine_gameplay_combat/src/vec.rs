//! `Vec3` and the `vec3_ops.h` inline helpers the combat code uses. Each
//! helper keeps the C operation order, so results match the C code bit for
//! bit. Note: `vec3_scale` in C multiplies component by component, so it is
//! `cmul` here; `vec3_mul` is the scalar multiply, `mul`.

#[cfg(target_arch = "aarch64")]
use core::arch::aarch64::float32x4_t as SimdVec;
#[cfg(target_arch = "x86")]
use core::arch::x86::__m128 as SimdVec;
#[cfg(target_arch = "x86_64")]
use core::arch::x86_64::__m128 as SimdVec;
use core::fmt;
use core::mem::{align_of, offset_of, size_of};
use core::ops::Deref;

/// `Vec3`: the C `vec3` (`core/math/types.h`), which is
/// `union ALIGN(16) { struct { f32 x, y, z, _w; }; f32 e[4]; simd_vec_t simd; }`.
/// It is 16 bytes and 16-aligned, and every struct that embeds one (such as
/// `ProjectileComponent` and `HitboxComponent`) takes that layout from it. The
/// fourth lane is padding and is always zero here.
///
/// It is a union with the SIMD member, as in C, because that member decides
/// how a `vec3` is passed by value. On AArch64 it stops the type from being a
/// homogeneous float aggregate, so C passes it in general-purpose registers;
/// a plain struct of four `f32` would go in `s0`-`s3` instead and every
/// argument after it would be shifted. On x86-64 both shapes travel in two
/// SSE registers, so the member changes nothing there. The fields are read
/// through [`Deref`] to [`Vec3Lanes`], so `v.x` works as on a struct.
#[repr(C, align(16))]
#[derive(Clone, Copy)]
pub union Vec3 {
    /// `struct { f32 x, y, z, _w; }`.
    lanes: Vec3Lanes,
    #[cfg(any(target_arch = "x86_64", target_arch = "x86", target_arch = "aarch64"))]
    #[allow(
        dead_code,
        reason = "present only so the C calling convention matches; never read"
    )]
    simd: SimdVec,
}

/// The named lanes of a [`Vec3`].
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec3Lanes {
    /// X.
    pub x: f32,
    /// Y.
    pub y: f32,
    /// Z.
    pub z: f32,
    /// Padding lane (`_w` in C). Never read.
    #[allow(dead_code, reason = "padding so the layout matches the C vec3")]
    _w: f32,
}

impl Deref for Vec3 {
    type Target = Vec3Lanes;

    fn deref(&self) -> &Vec3Lanes {
        // SAFETY: every member is plain float lanes covering all 16 bytes,
        // so any bit pattern is a valid `Vec3Lanes`.
        unsafe { &self.lanes }
    }
}

impl Default for Vec3 {
    fn default() -> Self {
        ZERO
    }
}

impl PartialEq for Vec3 {
    fn eq(&self, other: &Self) -> bool {
        **self == **other
    }
}

impl fmt::Debug for Vec3 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Vec3")
            .field("x", &self.x)
            .field("y", &self.y)
            .field("z", &self.z)
            .finish()
    }
}

// The C layout: 16 bytes, 16-aligned, x/y/z at 0/4/8.
const _: () = {
    assert!(size_of::<Vec3>() == 16);
    assert!(align_of::<Vec3>() == 16);
    assert!(size_of::<Vec3Lanes>() == 16);
    assert!(offset_of!(Vec3Lanes, x) == 0);
    assert!(offset_of!(Vec3Lanes, y) == 4);
    assert!(offset_of!(Vec3Lanes, z) == 8);
};

/// `vec3_zero()`.
pub const ZERO: Vec3 = v(0.0, 0.0, 0.0);

/// `vec3(x, y, z)`.
#[must_use]
pub const fn v(x: f32, y: f32, z: f32) -> Vec3 {
    Vec3 {
        lanes: Vec3Lanes { x, y, z, _w: 0.0 },
    }
}

/// `vec3_add`.
#[must_use]
pub fn add(a: Vec3, b: Vec3) -> Vec3 {
    v(a.x + b.x, a.y + b.y, a.z + b.z)
}

/// `vec3_sub`.
#[must_use]
pub fn sub(a: Vec3, b: Vec3) -> Vec3 {
    v(a.x - b.x, a.y - b.y, a.z - b.z)
}

/// `vec3_dot`.
#[must_use]
pub fn dot(a: Vec3, b: Vec3) -> f32 {
    a.x * b.x + a.y * b.y + a.z * b.z
}

/// `vec3_mul(v, s)`: scalar multiply.
#[must_use]
pub fn mul(a: Vec3, s: f32) -> Vec3 {
    v(a.x * s, a.y * s, a.z * s)
}

/// `vec3_scale(a, b)`: component-wise multiply.
#[must_use]
pub fn cmul(a: Vec3, b: Vec3) -> Vec3 {
    v(a.x * b.x, a.y * b.y, a.z * b.z)
}

/// `vec3_div(v, s)`: multiplies by `1 / s`, as C does.
#[must_use]
pub fn div(a: Vec3, s: f32) -> Vec3 {
    let inv = 1.0 / s;
    v(a.x * inv, a.y * inv, a.z * inv)
}

/// `vec3_length_sq`.
#[must_use]
pub fn length_sq(a: Vec3) -> f32 {
    dot(a, a)
}

/// `vec3_length`.
#[must_use]
pub fn length(a: Vec3) -> f32 {
    length_sq(a).sqrt()
}

/// `vec3_distance`.
#[must_use]
pub fn distance(a: Vec3, b: Vec3) -> f32 {
    length(sub(a, b))
}

/// `vec3_distance_sq`.
#[must_use]
pub fn distance_sq(a: Vec3, b: Vec3) -> f32 {
    length_sq(sub(a, b))
}

/// `vec3_normalize`: the zero vector when the length is below `EPSILON`.
#[must_use]
pub fn normalize(a: Vec3) -> Vec3 {
    let len = length(a);
    if len < 1e-6 {
        return ZERO;
    }
    div(a, len)
}

/// `vec3_lerp`.
#[must_use]
pub fn lerp(a: Vec3, b: Vec3, t: f32) -> Vec3 {
    add(a, mul(sub(b, a), t))
}

/// `vec3_reflect` (`vec3_geometry.c`).
#[must_use]
pub fn reflect(v: Vec3, normal: Vec3) -> Vec3 {
    let d = dot(v, normal);
    sub(v, mul(normal, 2.0 * d))
}
