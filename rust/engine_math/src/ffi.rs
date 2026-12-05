//! C ABI for the math functions, under the names the C headers declare
//! (`src/engine/include/math/mat4.h`, `vec3.h`, `quat.h`).
//!
//! The C value types are unions (`src/engine/include/core/math/types.h`):
//! `vec3`, `vec4` and `mat4` carry a `__m128` / `float32x4_t` member on
//! x86-64 and AArch64. That member changes how the type is passed by value:
//! on AArch64 it stops `vec3` from being a homogeneous float aggregate, so
//! it travels in general-purpose registers rather than in `v0`-`v3`. The
//! `C*` types here copy the C definitions, SIMD member included, so the
//! calling convention matches by construction. The layout checks at the
//! bottom of this file and the `_Static_assert`s in
//! `tests/parity/math_parity_test.c` pin size and alignment on both sides.

#![allow(
    clippy::missing_safety_doc,
    reason = "every function takes and returns plain values; none is unsafe to call"
)]

use crate::{Mat4, Quat, Vec3, Vec4};

#[cfg(target_arch = "aarch64")]
use core::arch::aarch64::float32x4_t as SimdVec;
#[cfg(target_arch = "x86")]
use core::arch::x86::__m128 as SimdVec;
#[cfg(target_arch = "x86_64")]
use core::arch::x86_64::__m128 as SimdVec;

/// C `vec3` / `vec4`: `union ALIGN(16) { struct { f32 x, y, z, w; }; f32 e[4]; simd_vec_t simd; }`.
/// For `vec3` the fourth lane is padding (`_w`) and is never read.
#[repr(C, align(16))]
#[derive(Clone, Copy)]
pub union CVec4 {
    /// `e[4]`.
    pub e: [f32; 4],
    #[cfg(any(target_arch = "x86_64", target_arch = "x86", target_arch = "aarch64"))]
    #[allow(
        dead_code,
        reason = "present only so the C calling convention matches; never read"
    )]
    simd: SimdVec,
}

/// C `Vec3` (`vec3`): same layout as [`CVec4`].
pub type CVec3 = CVec4;

/// C `mat4`: `union ALIGN(16) { struct { f32 m00, m10, ...; }; f32 m[4][4]; f32 e[16]; simd_vec_t rows[4]; }`.
#[repr(C, align(16))]
#[derive(Clone, Copy)]
pub union CMat4 {
    /// `m[4][4]`, `m[column][row]`.
    pub m: [[f32; 4]; 4],
    #[cfg(any(target_arch = "x86_64", target_arch = "x86", target_arch = "aarch64"))]
    #[allow(
        dead_code,
        reason = "present only so the C calling convention matches; never read"
    )]
    rows: [SimdVec; 4],
}

/// C `Quat` from `quat_types.h`: `union { struct { f32 w, x, y, z; }; f32 data[4]; } K_ALIGN(16)`.
/// It has no SIMD member.
#[repr(C, align(16))]
#[derive(Clone, Copy)]
pub struct CQuat {
    /// `w`.
    pub w: f32,
    /// `x`.
    pub x: f32,
    /// `y`.
    pub y: f32,
    /// `z`.
    pub z: f32,
}

impl From<CVec4> for Vec3 {
    fn from(v: CVec4) -> Self {
        // SAFETY: every bit pattern is a valid [f32; 4]; `e` overlays the
        // whole union.
        let e = unsafe { v.e };
        Self::new(e[0], e[1], e[2])
    }
}

impl From<Vec3> for CVec4 {
    fn from(v: Vec3) -> Self {
        Self {
            e: [v.x, v.y, v.z, 0.0],
        }
    }
}

impl From<CVec4> for Vec4 {
    fn from(v: CVec4) -> Self {
        // SAFETY: as above.
        let e = unsafe { v.e };
        Self::new(e[0], e[1], e[2], e[3])
    }
}

impl From<Vec4> for CVec4 {
    fn from(v: Vec4) -> Self {
        Self {
            e: [v.x, v.y, v.z, v.w],
        }
    }
}

impl From<CMat4> for Mat4 {
    fn from(m: CMat4) -> Self {
        // SAFETY: every bit pattern is a valid [[f32; 4]; 4]; `m` overlays
        // the whole union.
        Self { m: unsafe { m.m } }
    }
}

impl From<Mat4> for CMat4 {
    fn from(m: Mat4) -> Self {
        Self { m: m.m }
    }
}

impl From<CQuat> for Quat {
    fn from(q: CQuat) -> Self {
        Self::new(q.w, q.x, q.y, q.z)
    }
}

impl From<Quat> for CQuat {
    fn from(q: Quat) -> Self {
        Self {
            w: q.w,
            x: q.x,
            y: q.y,
            z: q.z,
        }
    }
}

// The SIMD member makes these unions "improper" C types in rustc's eyes,
// but they mirror the C definitions exactly; that is the point.
#[allow(improper_ctypes_definitions)]
mod exports {
    use super::{CMat4, CQuat, CVec3, CVec4};
    use crate::{Mat4, Quat, Vec3};

    // ---- mat4_core.c ----

    /// `Mat4 mat4_mul(Mat4 a, Mat4 b)`.
    #[unsafe(no_mangle)]
    pub extern "C" fn mat4_mul(a: CMat4, b: CMat4) -> CMat4 {
        Mat4::product(a.into(), b.into()).into()
    }

    /// `Mat4 mat4_transpose(Mat4 m)`.
    #[unsafe(no_mangle)]
    pub extern "C" fn mat4_transpose(m: CMat4) -> CMat4 {
        Mat4::from(m).transpose().into()
    }

    /// `Mat4 mat4_inverse(Mat4 m)`: identity for singular input, otherwise
    /// zero, as the unfinished C version returns.
    #[unsafe(no_mangle)]
    pub extern "C" fn mat4_inverse(m: CMat4) -> CMat4 {
        Mat4::from(m).inverse_c_compat().into()
    }

    /// `Vec4 mat4_mul_vec4(Mat4 m, Vec4 v)`.
    #[unsafe(no_mangle)]
    pub extern "C" fn mat4_mul_vec4(m: CMat4, v: CVec4) -> CVec4 {
        Mat4::from(m).mul_vec4(v.into()).into()
    }

    /// `Vec3 mat4_mul_vec3(Mat4 m, Vec3 v, float w)`.
    #[unsafe(no_mangle)]
    pub extern "C" fn mat4_mul_vec3(m: CMat4, v: CVec3, w: f32) -> CVec3 {
        Mat4::from(m).mul_vec3(v.into(), w).into()
    }

    /// `f32 mat4_determinant(Mat4 m)`.
    #[unsafe(no_mangle)]
    pub extern "C" fn mat4_determinant(m: CMat4) -> f32 {
        Mat4::from(m).determinant()
    }

    /// `bool mat4_is_equal(Mat4 a, Mat4 b, f32 tolerance)`.
    #[unsafe(no_mangle)]
    pub extern "C" fn mat4_is_equal(a: CMat4, b: CMat4, tolerance: f32) -> bool {
        Mat4::from(a).is_equal(b.into(), tolerance)
    }

    /// `Mat4 mat4_lerp(Mat4 a, Mat4 b, f32 t)`.
    #[unsafe(no_mangle)]
    pub extern "C" fn mat4_lerp(a: CMat4, b: CMat4, t: f32) -> CMat4 {
        Mat4::lerp(a.into(), b.into(), t).into()
    }

    /// `bool mat4_has_nan(Mat4 m)`.
    #[unsafe(no_mangle)]
    pub extern "C" fn mat4_has_nan(m: CMat4) -> bool {
        Mat4::from(m).has_nan()
    }

    /// `bool mat4_has_inf(Mat4 m)`.
    #[unsafe(no_mangle)]
    pub extern "C" fn mat4_has_inf(m: CMat4) -> bool {
        Mat4::from(m).has_inf()
    }

    // ---- mat4_transform.c ----

    /// `Mat4 mat4_translate(Vec3 v)`.
    #[unsafe(no_mangle)]
    pub extern "C" fn mat4_translate(v: CVec3) -> CMat4 {
        Mat4::translate(v.into()).into()
    }

    /// `Mat4 mat4_scale(Vec3 v)`.
    #[unsafe(no_mangle)]
    pub extern "C" fn mat4_scale(v: CVec3) -> CMat4 {
        Mat4::scale(v.into()).into()
    }

    /// `Mat4 mat4_rotate(Vec3 axis, f32 angle)`.
    #[unsafe(no_mangle)]
    pub extern "C" fn mat4_rotate(axis: CVec3, angle: f32) -> CMat4 {
        Mat4::rotate(axis.into(), angle).into()
    }

    /// `Mat4 mat4_rotate_x(f32 angle)`.
    #[unsafe(no_mangle)]
    pub extern "C" fn mat4_rotate_x(angle: f32) -> CMat4 {
        Mat4::rotate_x(angle).into()
    }

    /// `Mat4 mat4_rotate_y(f32 angle)`.
    #[unsafe(no_mangle)]
    pub extern "C" fn mat4_rotate_y(angle: f32) -> CMat4 {
        Mat4::rotate_y(angle).into()
    }

    /// `Mat4 mat4_rotate_z(f32 angle)`.
    #[unsafe(no_mangle)]
    pub extern "C" fn mat4_rotate_z(angle: f32) -> CMat4 {
        Mat4::rotate_z(angle).into()
    }

    // ---- mat4_projection.c ----

    /// `Mat4 mat4_ortho(f32 left, f32 right, f32 bottom, f32 top, f32 near, f32 far)`.
    #[unsafe(no_mangle)]
    pub extern "C" fn mat4_ortho(
        left: f32,
        right: f32,
        bottom: f32,
        top: f32,
        near_z: f32,
        far_z: f32,
    ) -> CMat4 {
        Mat4::ortho(left, right, bottom, top, near_z, far_z).into()
    }

    /// `Mat4 mat4_look_at(Vec3 eye, Vec3 target, Vec3 up)`.
    #[unsafe(no_mangle)]
    pub extern "C" fn mat4_look_at(eye: CVec3, target: CVec3, up: CVec3) -> CMat4 {
        Mat4::look_at(eye.into(), target.into(), up.into()).into()
    }

    /// `Mat4 mat4_perspective(f32 fov, f32 aspect, f32 near, f32 far)`.
    #[unsafe(no_mangle)]
    pub extern "C" fn mat4_perspective(fov: f32, aspect: f32, near: f32, far: f32) -> CMat4 {
        Mat4::perspective(fov, aspect, near, far).into()
    }

    // ---- vec3_geometry.c ----

    /// `f32 vec3_angle_between(Vec3 a, Vec3 b)`.
    #[unsafe(no_mangle)]
    pub extern "C" fn vec3_angle_between(a: CVec3, b: CVec3) -> f32 {
        Vec3::from(a).angle_between(b.into())
    }

    /// `Vec3 vec3_slerp(Vec3 a, Vec3 b, f32 t)`.
    #[unsafe(no_mangle)]
    pub extern "C" fn vec3_slerp(a: CVec3, b: CVec3, t: f32) -> CVec3 {
        Vec3::from(a).slerp(b.into(), t).into()
    }

    /// `Vec3 vec3_reflect(Vec3 v, Vec3 normal)`.
    #[unsafe(no_mangle)]
    pub extern "C" fn vec3_reflect(v: CVec3, normal: CVec3) -> CVec3 {
        Vec3::from(v).reflect(normal.into()).into()
    }

    /// `Vec3 vec3_project(Vec3 v, Vec3 onto)`.
    #[unsafe(no_mangle)]
    pub extern "C" fn vec3_project(v: CVec3, onto: CVec3) -> CVec3 {
        Vec3::from(v).project(onto.into()).into()
    }

    /// `Vec3 vec3_project_plane(Vec3 v, Vec3 normal)`.
    #[unsafe(no_mangle)]
    pub extern "C" fn vec3_project_plane(v: CVec3, normal: CVec3) -> CVec3 {
        Vec3::from(v).project_plane(normal.into()).into()
    }

    /// `bool vec3_is_equal(Vec3 a, Vec3 b, f32 tolerance)`.
    #[unsafe(no_mangle)]
    pub extern "C" fn vec3_is_equal(a: CVec3, b: CVec3, tolerance: f32) -> bool {
        Vec3::from(a).is_equal(b.into(), tolerance)
    }

    /// `Vec3 vec3_face_forward(Vec3 n, Vec3 i, Vec3 n_ref)`.
    #[unsafe(no_mangle)]
    pub extern "C" fn vec3_face_forward(n: CVec3, i: CVec3, n_ref: CVec3) -> CVec3 {
        Vec3::face_forward(n.into(), i.into(), n_ref.into()).into()
    }

    /// `Vec3 vec3_orthogonal(Vec3 v, Vec3 reference)`.
    #[unsafe(no_mangle)]
    pub extern "C" fn vec3_orthogonal(v: CVec3, reference: CVec3) -> CVec3 {
        Vec3::from(v).orthogonal(reference.into()).into()
    }

    // ---- quat_core.c ----

    /// `Quat quat_from_axis_angle(Vec3 axis, f32 angle)`.
    #[unsafe(no_mangle)]
    pub extern "C" fn quat_from_axis_angle(axis: CVec3, angle: f32) -> CQuat {
        Quat::from_axis_angle(axis.into(), angle).into()
    }

    /// `Quat quat_from_euler(f32 pitch, f32 yaw, f32 roll)`.
    #[unsafe(no_mangle)]
    pub extern "C" fn quat_from_euler(pitch: f32, yaw: f32, roll: f32) -> CQuat {
        Quat::from_euler(pitch, yaw, roll).into()
    }

    /// `Vec3 quat_to_euler(Quat q)`.
    #[unsafe(no_mangle)]
    pub extern "C" fn quat_to_euler(q: CQuat) -> CVec3 {
        Quat::from(q).to_euler().into()
    }

    /// `Quat quat_mul(Quat a, Quat b)`.
    #[unsafe(no_mangle)]
    pub extern "C" fn quat_mul(a: CQuat, b: CQuat) -> CQuat {
        Quat::product(a.into(), b.into()).into()
    }

    /// `Vec3 quat_rotate_vec3(Quat q, Vec3 v)`.
    #[unsafe(no_mangle)]
    pub extern "C" fn quat_rotate_vec3(q: CQuat, v: CVec3) -> CVec3 {
        Quat::from(q).rotate_vec3(v.into()).into()
    }

    /// `Mat4 quat_to_mat4(Quat q)`.
    #[unsafe(no_mangle)]
    pub extern "C" fn quat_to_mat4(q: CQuat) -> CMat4 {
        Quat::from(q).to_mat4().into()
    }

    /// `Quat quat_slerp(Quat a, Quat b, f32 t)`.
    #[unsafe(no_mangle)]
    pub extern "C" fn quat_slerp(a: CQuat, b: CQuat, t: f32) -> CQuat {
        Quat::slerp(a.into(), b.into(), t).into()
    }

    /// `Quat quat_normalize(Quat q)`.
    #[unsafe(no_mangle)]
    pub extern "C" fn quat_normalize(q: CQuat) -> CQuat {
        Quat::from(q).normalize().into()
    }

    /// `Quat quat_conjugate(Quat q)`.
    #[unsafe(no_mangle)]
    pub extern "C" fn quat_conjugate(q: CQuat) -> CQuat {
        Quat::from(q).conjugate().into()
    }

    /// `Quat quat_inverse(Quat q)`.
    #[unsafe(no_mangle)]
    pub extern "C" fn quat_inverse(q: CQuat) -> CQuat {
        Quat::from(q).inverse().into()
    }

    /// `Quat quat_nlerp(Quat a, Quat b, f32 t)`.
    #[unsafe(no_mangle)]
    pub extern "C" fn quat_nlerp(a: CQuat, b: CQuat, t: f32) -> CQuat {
        Quat::nlerp(a.into(), b.into(), t).into()
    }

    /// `Quat quat_look_rotation(Vec3 direction, Vec3 up)`.
    #[unsafe(no_mangle)]
    pub extern "C" fn quat_look_rotation(direction: CVec3, up: CVec3) -> CQuat {
        Quat::look_rotation(direction.into(), up.into()).into()
    }
}

pub use exports::*;

// Layout must match src/engine/include/core/math/types.h and quat_types.h.
const _: () = {
    assert!(size_of::<CVec4>() == 16 && align_of::<CVec4>() == 16);
    assert!(size_of::<CMat4>() == 64 && align_of::<CMat4>() == 16);
    assert!(size_of::<CQuat>() == 16 && align_of::<CQuat>() == 16);
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_through_c_types() {
        let m = Mat4::rotate_y(0.25);
        assert_eq!(Mat4::from(CMat4::from(m)), m);
        let v = Vec3::new(1.0, -2.0, 3.5);
        assert_eq!(Vec3::from(CVec3::from(v)), v);
        let q = Quat::new(0.5, 0.5, -0.5, 0.5);
        assert_eq!(Quat::from(CQuat::from(q)), q);
    }

    #[test]
    fn exports_call_through() {
        let t = mat4_translate(Vec3::new(1.0, 2.0, 3.0).into());
        let p = Vec4::from(mat4_mul_vec4(t, Vec4::new(0.0, 0.0, 0.0, 1.0).into()));
        assert_eq!(p, Vec4::new(1.0, 2.0, 3.0, 1.0));
        let q = Quat::from(quat_normalize(Quat::new(2.0, 0.0, 0.0, 0.0).into()));
        assert_eq!(q, Quat::IDENTITY);
    }
}
