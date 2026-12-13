//! Quaternions. Port of `quat_core.c`.

use crate::mat4::Mat4;
use crate::vec3::Vec3;
use crate::{EPSILON, separate_sin};
use core::f32::consts::FRAC_PI_2;

/// A rotation quaternion `w + xi + yj + zk`, in the C `Quat` field order.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Quat {
    /// Scalar part.
    pub w: f32,
    /// i component.
    pub x: f32,
    /// j component.
    pub y: f32,
    /// k component.
    pub z: f32,
}

impl Default for Quat {
    fn default() -> Self {
        Self::IDENTITY
    }
}

/// `clampf` from `quat_core.c`: a NaN input comes back unchanged.
fn clampf(v: f32, min: f32, max: f32) -> f32 {
    if v < min {
        return min;
    }
    if v > max {
        return max;
    }
    v
}

impl Quat {
    /// The identity rotation (`quat_identity`).
    pub const IDENTITY: Self = Self::new(1.0, 0.0, 0.0, 0.0);

    /// Builds a quaternion from `w, x, y, z`.
    #[must_use]
    pub const fn new(w: f32, x: f32, y: f32, z: f32) -> Self {
        Self { w, x, y, z }
    }

    /// Rotation of `angle` radians about `axis`. `axis` is used as given,
    /// not normalized (`quat_from_axis_angle`).
    #[must_use]
    pub fn from_axis_angle(axis: Vec3, angle: f32) -> Self {
        let half_angle = angle * 0.5;
        let s = separate_sin(half_angle);
        Self::new(half_angle.cos(), axis.x * s, axis.y * s, axis.z * s)
    }

    /// Rotation from Euler angles in radians (`quat_from_euler`).
    #[must_use]
    pub fn from_euler(pitch: f32, yaw: f32, roll: f32) -> Self {
        let cy = (yaw * 0.5).cos();
        let sy = separate_sin(yaw * 0.5);
        let cp = (pitch * 0.5).cos();
        let sp = separate_sin(pitch * 0.5);
        let cr = (roll * 0.5).cos();
        let sr = separate_sin(roll * 0.5);
        Self::new(
            cr * cp * cy + sr * sp * sy,
            sr * cp * cy - cr * sp * sy,
            cr * sp * cy + sr * cp * sy,
            cr * cp * sy - sr * sp * cy,
        )
    }

    /// Euler angles `(x = roll, y = pitch, z = yaw)`, the inverse of
    /// [`Quat::from_euler`] (`quat_to_euler`).
    #[must_use]
    pub fn to_euler(self) -> Vec3 {
        let q = self;
        let sinr_cosp = 2.0 * (q.w * q.x + q.y * q.z);
        let cosr_cosp = 1.0 - 2.0 * (q.x * q.x + q.y * q.y);
        let x = sinr_cosp.atan2(cosr_cosp);

        let sinp = 2.0 * (q.w * q.y - q.z * q.x);
        let y = if sinp.abs() >= 1.0 {
            FRAC_PI_2.copysign(sinp)
        } else {
            sinp.asin()
        };

        let siny_cosp = 2.0 * (q.w * q.z + q.x * q.y);
        let cosy_cosp = 1.0 - 2.0 * (q.y * q.y + q.z * q.z);
        let z = siny_cosp.atan2(cosy_cosp);
        Vec3::new(x, y, z)
    }

    /// Hamilton product `a * b` (`quat_mul`). Same as `a * b`.
    #[must_use]
    pub fn product(a: Self, b: Self) -> Self {
        Self::new(
            a.w * b.w - a.x * b.x - a.y * b.y - a.z * b.z,
            a.w * b.x + a.x * b.w + a.y * b.z - a.z * b.y,
            a.w * b.y - a.x * b.z + a.y * b.w + a.z * b.x,
            a.w * b.z + a.x * b.y - a.y * b.x + a.z * b.w,
        )
    }

    /// Rotates `v` (`quat_rotate_vec3`).
    #[must_use]
    pub fn rotate_vec3(self, v: Vec3) -> Vec3 {
        let u = Vec3::new(self.x, self.y, self.z);
        let s = self.w;

        let dot_uv = u.x * v.x + u.y * v.y + u.z * v.z;
        let term1 = Vec3::new(2.0 * dot_uv * u.x, 2.0 * dot_uv * u.y, 2.0 * dot_uv * u.z);

        let dot_uu = u.x * u.x + u.y * u.y + u.z * u.z;
        let s2_minus_dot_uu = s * s - dot_uu;
        let term2 = Vec3::new(
            s2_minus_dot_uu * v.x,
            s2_minus_dot_uu * v.y,
            s2_minus_dot_uu * v.z,
        );

        let cross_uv = Vec3::new(
            u.y * v.z - u.z * v.y,
            u.z * v.x - u.x * v.z,
            u.x * v.y - u.y * v.x,
        );
        let term3 = Vec3::new(
            2.0 * s * cross_uv.x,
            2.0 * s * cross_uv.y,
            2.0 * s * cross_uv.z,
        );

        Vec3::new(
            term1.x + term2.x + term3.x,
            term1.y + term2.y + term3.y,
            term1.z + term2.z + term3.z,
        )
    }

    /// Rotation matrix (`quat_to_mat4`).
    #[must_use]
    pub fn to_mat4(self) -> Mat4 {
        let mut m = Mat4::IDENTITY;
        let (x, y, z, w) = (self.x, self.y, self.z, self.w);
        let (x2, y2, z2) = (x + x, y + y, z + z);
        let (xx, xy, xz) = (x * x2, x * y2, x * z2);
        let (yy, yz, zz) = (y * y2, y * z2, z * z2);
        let (wx, wy, wz) = (w * x2, w * y2, w * z2);

        m.m[0][0] = 1.0 - (yy + zz);
        m.m[0][1] = xy + wz;
        m.m[0][2] = xz - wy;

        m.m[1][0] = xy - wz;
        m.m[1][1] = 1.0 - (xx + zz);
        m.m[1][2] = yz + wx;

        m.m[2][0] = xz + wy;
        m.m[2][1] = yz - wx;
        m.m[2][2] = 1.0 - (xx + yy);
        m
    }

    /// Shortest-path spherical interpolation; normalized lerp when the
    /// inputs are within `cos > 0.9995` (`quat_slerp`).
    #[must_use]
    pub fn slerp(a: Self, mut b: Self, t: f32) -> Self {
        let mut cos_theta = a.x * b.x + a.y * b.y + a.z * b.z + a.w * b.w;
        if cos_theta < 0.0 {
            b = Self::new(-b.w, -b.x, -b.y, -b.z);
            cos_theta = -cos_theta;
        }

        if cos_theta > 0.9995 {
            let r = Self::new(
                a.w + t * (b.w - a.w),
                a.x + t * (b.x - a.x),
                a.y + t * (b.y - a.y),
                a.z + t * (b.z - a.z),
            );
            let len = (r.w * r.w + r.x * r.x + r.y * r.y + r.z * r.z).sqrt();
            return Self::new(r.w / len, r.x / len, r.y / len, r.z / len);
        }

        let angle = clampf(cos_theta, -1.0, 1.0).acos();
        let sin_angle = angle.sin();
        let t1 = ((1.0 - t) * angle).sin() / sin_angle;
        let t2 = (t * angle).sin() / sin_angle;
        Self::new(
            a.w * t1 + b.w * t2,
            a.x * t1 + b.x * t2,
            a.y * t1 + b.y * t2,
            a.z * t1 + b.z * t2,
        )
    }

    /// Unit quaternion, or identity when the length is below `1e-6`
    /// (`quat_normalize`).
    #[must_use]
    pub fn normalize(self) -> Self {
        let q = self;
        let len = (q.w * q.w + q.x * q.x + q.y * q.y + q.z * q.z).sqrt();
        if len < 1e-6 {
            return Self::IDENTITY;
        }
        let inv_len = 1.0 / len;
        Self::new(q.w * inv_len, q.x * inv_len, q.y * inv_len, q.z * inv_len)
    }

    /// Conjugate (`quat_conjugate`).
    #[must_use]
    pub fn conjugate(self) -> Self {
        Self::new(self.w, -self.x, -self.y, -self.z)
    }

    /// Inverse, or identity when the squared norm is below [`EPSILON`]
    /// (`quat_inverse`).
    #[must_use]
    pub fn inverse(self) -> Self {
        let q = self;
        let norm_sq = q.w * q.w + q.x * q.x + q.y * q.y + q.z * q.z;
        if norm_sq < EPSILON {
            return Self::IDENTITY;
        }
        let inv = 1.0 / norm_sq;
        Self::new(q.w * inv, -q.x * inv, -q.y * inv, -q.z * inv)
    }

    /// Shortest-path normalized lerp (`quat_nlerp`).
    #[must_use]
    pub fn nlerp(a: Self, mut b: Self, t: f32) -> Self {
        let dot = a.w * b.w + a.x * b.x + a.y * b.y + a.z * b.z;
        if dot < 0.0 {
            b = Self::new(-b.w, -b.x, -b.y, -b.z);
        }
        Self::new(
            a.w + (b.w - a.w) * t,
            a.x + (b.x - a.x) * t,
            a.y + (b.y - a.y) * t,
            a.z + (b.z - a.z) * t,
        )
        .normalize()
    }

    /// Rotation whose forward axis (+Z) points along `direction`, with
    /// `up` fixing the roll. A `direction` parallel to `up` takes its roll
    /// from another axis; a zero `direction` gives identity
    /// (`quat_look_rotation`).
    #[must_use]
    pub fn look_rotation(direction: Vec3, up: Vec3) -> Self {
        let forward = direction.normalize();
        if forward.length_sq() < EPSILON {
            return Self::IDENTITY;
        }

        let mut right = up.cross(forward);
        if right.length_sq() < EPSILON {
            let axis = if forward.x.abs() < 0.9 {
                Vec3::RIGHT
            } else {
                Vec3::UP
            };
            right = axis.cross(forward);
        }
        let right = right.normalize();
        let new_up = forward.cross(right);

        // Rotation matrix with columns right, new_up, forward (m<row><col>).
        let (m00, m01, m02) = (right.x, new_up.x, forward.x);
        let (m10, m11, m12) = (right.y, new_up.y, forward.y);
        let (m20, m21, m22) = (right.z, new_up.z, forward.z);

        let trace = m00 + m11 + m22;
        let q = if trace > 0.0 {
            let s = 2.0 * (trace + 1.0).sqrt();
            Self::new(0.25 * s, (m21 - m12) / s, (m02 - m20) / s, (m10 - m01) / s)
        } else if m00 > m11 && m00 > m22 {
            let s = 2.0 * (1.0 + m00 - m11 - m22).sqrt();
            Self::new((m21 - m12) / s, 0.25 * s, (m01 + m10) / s, (m02 + m20) / s)
        } else if m11 > m22 {
            let s = 2.0 * (1.0 + m11 - m00 - m22).sqrt();
            Self::new((m02 - m20) / s, (m01 + m10) / s, 0.25 * s, (m12 + m21) / s)
        } else {
            let s = 2.0 * (1.0 + m22 - m00 - m11).sqrt();
            Self::new((m10 - m01) / s, (m02 + m20) / s, (m12 + m21) / s, 0.25 * s)
        };
        q.normalize()
    }
}

impl core::ops::Mul for Quat {
    type Output = Self;
    fn mul(self, b: Self) -> Self {
        Self::product(self, b)
    }
}

#[cfg(test)]
mod tests {
    //! Ports of the checks in `tests/quat_core_test.c`.
    use super::*;

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() <= 1e-4
    }

    fn near_q(a: Quat, b: Quat) -> bool {
        near(a.w, b.w) && near(a.x, b.x) && near(a.y, b.y) && near(a.z, b.z)
    }

    #[test]
    fn axis_angle_rotates_vectors() {
        let q = Quat::from_axis_angle(Vec3::new(0.0, 0.0, 1.0), FRAC_PI_2);
        let v = q.rotate_vec3(Vec3::new(1.0, 0.0, 0.0));
        assert!(v.is_equal(Vec3::new(0.0, 1.0, 0.0), 1e-4));
        // As in C, quat_to_mat4 yields the transpose of the rotation that
        // mat4_mul_vec4 applies (it treats the named field m<a><b> as row a,
        // column b). The port keeps that.
        let m = q.to_mat4();
        let mv = m.transpose().mul_vec3(Vec3::new(1.0, 0.0, 0.0), 0.0);
        assert!(mv.is_equal(v, 1e-4));
    }

    #[test]
    fn euler_round_trip() {
        let (pitch, yaw, roll) = (0.3, -0.7, 0.2);
        let e = Quat::from_euler(pitch, yaw, roll).to_euler();
        assert!(near(e.x, roll) && near(e.y, pitch) && near(e.z, yaw));
        // Gimbal lock clamps to +-pi/2.
        let gl = Quat::new(1.0, 0.0, 1.0, 0.0);
        assert_eq!(gl.to_euler().y, FRAC_PI_2);
    }

    #[test]
    fn mul_inverse_conjugate() {
        let q = Quat::from_axis_angle(Vec3::new(0.0, 1.0, 0.0), 0.8);
        assert!(near_q(Quat::product(q, q.inverse()), Quat::IDENTITY));
        assert!(near_q(q.conjugate(), q.inverse()));
        assert_eq!(Quat::new(0.0, 0.0, 0.0, 0.0).inverse(), Quat::IDENTITY);
        assert_eq!(Quat::new(0.0, 0.0, 0.0, 0.0).normalize(), Quat::IDENTITY);
        let n = Quat::new(2.0, 0.0, 0.0, 0.0).normalize();
        assert_eq!(n, Quat::IDENTITY);
    }

    #[test]
    fn interpolation() {
        let a = Quat::IDENTITY;
        let b = Quat::from_axis_angle(Vec3::new(0.0, 0.0, 1.0), FRAC_PI_2);
        let mid = Quat::from_axis_angle(Vec3::new(0.0, 0.0, 1.0), FRAC_PI_2 / 2.0);
        assert!(near_q(Quat::slerp(a, b, 0.5), mid));
        assert!(near_q(Quat::nlerp(a, b, 0.5), mid));
        assert!(near_q(Quat::slerp(a, b, 0.0), a));
        // Opposite-sign inputs take the short path.
        let neg_b = Quat::new(-b.w, -b.x, -b.y, -b.z);
        assert!(near_q(Quat::slerp(a, neg_b, 1.0), b));
        // Nearly equal inputs take the normalized-lerp branch.
        assert!(near_q(Quat::slerp(a, a, 0.5), a));
    }

    #[test]
    fn look_rotation() {
        let fwd = Quat::look_rotation(Vec3::new(0.0, 0.0, 1.0), Vec3::UP);
        assert!(near_q(fwd, Quat::IDENTITY));
        let to_x = Quat::look_rotation(Vec3::new(1.0, 0.0, 0.0), Vec3::UP);
        let z = to_x.rotate_vec3(Vec3::new(0.0, 0.0, 1.0));
        assert!(z.is_equal(Vec3::new(1.0, 0.0, 0.0), 1e-4));
        assert_eq!(Quat::look_rotation(Vec3::ZERO, Vec3::UP), Quat::IDENTITY);
        // Direction parallel to up still yields a unit quaternion.
        let up = Quat::look_rotation(Vec3::UP, Vec3::UP);
        let y = up.rotate_vec3(Vec3::new(0.0, 0.0, 1.0));
        assert!(y.is_equal(Vec3::UP, 1e-4));
    }
}
