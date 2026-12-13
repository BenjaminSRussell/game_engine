//! 4x4 matrices. Port of `mat4_core.c`, `mat4_transform.c` and
//! `mat4_projection.c`.

use crate::separate_sin;
use crate::vec3::{Vec3, Vec4};

/// A 4x4 matrix, stored column-major like the C `Mat4`.
///
/// `m` overlays the C `f32 m[4][4]`. The C named fields come first in the
/// union, in the order `m00, m10, m20, m30, m01, ...`, so the C field
/// `m<a><b>` is `m[b][a]`: the x translation `m30` is `m[0][3]`. A vector
/// transforms as `x' = m[0][0]*x + m[0][1]*y + m[0][2]*z + m[0][3]*w`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Mat4 {
    /// Elements, `m[column][row]`.
    pub m: [[f32; 4]; 4],
}

impl Mat4 {
    /// All zeros (`mat4_zero`).
    pub const ZERO: Self = Self { m: [[0.0; 4]; 4] };

    /// The identity matrix (`mat4_identity`).
    pub const IDENTITY: Self = Self {
        m: [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ],
    };

    /// Matrix product `a * b` (`mat4_mul`). Same as `a * b`.
    #[must_use]
    pub fn product(a: Self, b: Self) -> Self {
        let mut result = Self::ZERO;
        for col in 0..4 {
            for row in 0..4 {
                // Starts from +0.0 like the C loop, so a -0.0 first product
                // still sums to +0.0.
                let mut sum = 0.0f32;
                for k in 0..4 {
                    sum += a.m[k][row] * b.m[col][k];
                }
                result.m[col][row] = sum;
            }
        }
        result
    }

    /// Transpose (`mat4_transpose`).
    #[must_use]
    pub fn transpose(self) -> Self {
        let mut result = Self::ZERO;
        for col in 0..4 {
            for row in 0..4 {
                result.m[col][row] = self.m[row][col];
            }
        }
        result
    }

    /// `mat4_inverse`, kept as the C code has it: identity when
    /// `|det| < 1e-4`, otherwise the zero matrix. The C version was left
    /// unfinished; this port keeps its results so the engine behaves the
    /// same, and the fix is tracked separately.
    #[must_use]
    pub fn inverse_c_compat(self) -> Self {
        let det = self.determinant();
        if det.abs() < 0.0001 {
            return Self::IDENTITY;
        }
        Self::ZERO
    }

    /// Matrix times column vector (`mat4_mul_vec4`).
    #[must_use]
    pub fn mul_vec4(self, v: Vec4) -> Vec4 {
        let m = &self.m;
        Vec4::new(
            m[0][0] * v.x + m[0][1] * v.y + m[0][2] * v.z + m[0][3] * v.w,
            m[1][0] * v.x + m[1][1] * v.y + m[1][2] * v.z + m[1][3] * v.w,
            m[2][0] * v.x + m[2][1] * v.y + m[2][2] * v.z + m[2][3] * v.w,
            m[3][0] * v.x + m[3][1] * v.y + m[3][2] * v.z + m[3][3] * v.w,
        )
    }

    /// Transforms `(v, w)` and divides by the resulting w when
    /// `|w'| > 1e-4` (`mat4_mul_vec3`).
    #[must_use]
    pub fn mul_vec3(self, v: Vec3, w: f32) -> Vec3 {
        let r = self.mul_vec4(Vec4::new(v.x, v.y, v.z, w));
        if r.w.abs() > 0.0001 {
            return Vec3::new(r.x / r.w, r.y / r.w, r.z / r.w);
        }
        Vec3::new(r.x, r.y, r.z)
    }

    /// Determinant by cofactor expansion along `m[0]` (`mat4_determinant`).
    #[must_use]
    pub fn determinant(self) -> f32 {
        let m = &self.m;
        m[0][0]
            * (m[1][1] * (m[2][2] * m[3][3] - m[2][3] * m[3][2])
                - m[1][2] * (m[2][1] * m[3][3] - m[2][3] * m[3][1])
                + m[1][3] * (m[2][1] * m[3][2] - m[2][2] * m[3][1]))
            - m[0][1]
                * (m[1][0] * (m[2][2] * m[3][3] - m[2][3] * m[3][2])
                    - m[1][2] * (m[2][0] * m[3][3] - m[2][3] * m[3][0])
                    + m[1][3] * (m[2][0] * m[3][2] - m[2][2] * m[3][0]))
            + m[0][2]
                * (m[1][0] * (m[2][1] * m[3][3] - m[2][3] * m[3][1])
                    - m[1][1] * (m[2][0] * m[3][3] - m[2][3] * m[3][0])
                    + m[1][3] * (m[2][0] * m[3][1] - m[2][1] * m[3][0]))
            - m[0][3]
                * (m[1][0] * (m[2][1] * m[3][2] - m[2][2] * m[3][1])
                    - m[1][1] * (m[2][0] * m[3][2] - m[2][2] * m[3][0])
                    + m[1][2] * (m[2][0] * m[3][1] - m[2][1] * m[3][0]))
    }

    /// False if any element differs by more than `tolerance`
    /// (`mat4_is_equal`). Like the C code, a NaN difference does not count
    /// as a difference.
    #[must_use]
    pub fn is_equal(self, b: Self, tolerance: f32) -> bool {
        for i in 0..4 {
            for j in 0..4 {
                if (self.m[i][j] - b.m[i][j]).abs() > tolerance {
                    return false;
                }
            }
        }
        true
    }

    /// Element-wise `a + (b - a) * t` (`mat4_lerp`).
    #[must_use]
    pub fn lerp(a: Self, b: Self, t: f32) -> Self {
        let mut result = Self::ZERO;
        for i in 0..4 {
            for j in 0..4 {
                result.m[i][j] = a.m[i][j] + (b.m[i][j] - a.m[i][j]) * t;
            }
        }
        result
    }

    /// True if any element is NaN (`mat4_has_nan`).
    #[must_use]
    pub fn has_nan(self) -> bool {
        self.m.iter().flatten().any(|v| v.is_nan())
    }

    /// True if any element is infinite (`mat4_has_inf`).
    #[must_use]
    pub fn has_inf(self) -> bool {
        self.m.iter().flatten().any(|v| v.is_infinite())
    }

    /// Translation matrix (`mat4_translate`).
    #[must_use]
    pub fn translate(v: Vec3) -> Self {
        let mut m = Self::IDENTITY;
        m.m[0][3] = v.x;
        m.m[1][3] = v.y;
        m.m[2][3] = v.z;
        m
    }

    /// Scale matrix (`mat4_scale`).
    #[must_use]
    pub fn scale(v: Vec3) -> Self {
        let mut m = Self::IDENTITY;
        m.m[0][0] = v.x;
        m.m[1][1] = v.y;
        m.m[2][2] = v.z;
        m
    }

    /// Rotation of `angle` radians about `axis`; identity when `axis` is
    /// shorter than `1e-4` (`mat4_rotate`).
    #[must_use]
    pub fn rotate(axis: Vec3, angle: f32) -> Self {
        let mut m = Self::IDENTITY;
        let c = angle.cos();
        let s = separate_sin(angle);
        let omc = 1.0 - c;

        let len = (axis.x * axis.x + axis.y * axis.y + axis.z * axis.z).sqrt();
        if len < 0.0001 {
            return m;
        }
        let x = axis.x / len;
        let y = axis.y / len;
        let z = axis.z / len;

        m.m[0][0] = x * x * omc + c;
        m.m[1][0] = y * x * omc + z * s;
        m.m[2][0] = z * x * omc - y * s;

        m.m[0][1] = x * y * omc - z * s;
        m.m[1][1] = y * y * omc + c;
        m.m[2][1] = z * y * omc + x * s;

        m.m[0][2] = x * z * omc + y * s;
        m.m[1][2] = y * z * omc - x * s;
        m.m[2][2] = z * z * omc + c;
        m
    }

    /// Rotation about X (`mat4_rotate_x`). Sets `m12 = -sin`, `m21 = sin`,
    /// as the C code does.
    #[must_use]
    pub fn rotate_x(angle: f32) -> Self {
        let (c, s) = (angle.cos(), separate_sin(angle));
        let mut r = Self::IDENTITY;
        r.m[1][1] = c;
        r.m[2][1] = -s;
        r.m[1][2] = s;
        r.m[2][2] = c;
        r
    }

    /// Rotation about Y (`mat4_rotate_y`).
    #[must_use]
    pub fn rotate_y(angle: f32) -> Self {
        let (c, s) = (angle.cos(), separate_sin(angle));
        let mut r = Self::IDENTITY;
        r.m[0][0] = c;
        r.m[2][0] = s;
        r.m[0][2] = -s;
        r.m[2][2] = c;
        r
    }

    /// Rotation about Z (`mat4_rotate_z`).
    #[must_use]
    pub fn rotate_z(angle: f32) -> Self {
        let (c, s) = (angle.cos(), separate_sin(angle));
        let mut r = Self::IDENTITY;
        r.m[0][0] = c;
        r.m[1][0] = -s;
        r.m[0][1] = s;
        r.m[1][1] = c;
        r
    }

    /// OpenGL-style orthographic projection (`mat4_ortho`).
    #[must_use]
    pub fn ortho(left: f32, right: f32, bottom: f32, top: f32, near_z: f32, far_z: f32) -> Self {
        let mut m = Self::ZERO;
        m.m[0][0] = 2.0 / (right - left);
        m.m[1][1] = 2.0 / (top - bottom);
        m.m[2][2] = -2.0 / (far_z - near_z);
        m.m[0][3] = -(right + left) / (right - left);
        m.m[1][3] = -(top + bottom) / (top - bottom);
        m.m[2][3] = -(far_z + near_z) / (far_z - near_z);
        m.m[3][3] = 1.0;
        m
    }

    /// Right-handed view matrix (`mat4_look_at`).
    #[must_use]
    pub fn look_at(eye: Vec3, target: Vec3, up: Vec3) -> Self {
        let f = (target - eye).normalize();
        let s = f.cross(up).normalize();
        let u = s.cross(f);

        let mut r = Self::IDENTITY;
        r.m[0][0] = s.x;
        r.m[0][1] = s.y;
        r.m[0][2] = s.z;
        r.m[1][0] = u.x;
        r.m[1][1] = u.y;
        r.m[1][2] = u.z;
        r.m[2][0] = -f.x;
        r.m[2][1] = -f.y;
        r.m[2][2] = -f.z;
        r.m[0][3] = -s.dot(eye);
        r.m[1][3] = -u.dot(eye);
        r.m[2][3] = f.dot(eye);
        r
    }

    /// OpenGL-style perspective projection, `fov` in radians
    /// (`mat4_perspective`).
    #[must_use]
    pub fn perspective(fov: f32, aspect: f32, near: f32, far: f32) -> Self {
        let tan_half_fov = (fov * 0.5).tan();
        let range = near - far;
        let mut r = Self::ZERO;
        r.m[0][0] = 1.0 / (aspect * tan_half_fov);
        r.m[1][1] = 1.0 / tan_half_fov;
        r.m[2][2] = (near + far) / range;
        r.m[3][2] = -1.0;
        r.m[2][3] = (2.0 * near * far) / range;
        r
    }
}

impl core::ops::Mul for Mat4 {
    type Output = Self;
    fn mul(self, b: Self) -> Self {
        Self::product(self, b)
    }
}

#[cfg(test)]
mod tests {
    //! Ports of the checks in `tests/mat4_core_test.c`,
    //! `tests/mat4_transform_test.c` and `tests/mat4_projection_test.c`.
    use super::*;
    use core::f32::consts::FRAC_PI_2;

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() <= 1e-4
    }

    #[test]
    fn identity_and_multiply() {
        let id = Mat4::IDENTITY;
        assert!(id.is_equal(id, 0.0));
        assert!(!id.is_equal(Mat4::ZERO, 0.0));
        assert!(Mat4::product(id, id).is_equal(id, 1e-4));

        let mut left = Mat4::ZERO;
        left.m[0][0] = 2.0;
        left.m[1][0] = 4.0;
        let mut right = Mat4::ZERO;
        right.m[0][0] = 3.0;
        right.m[0][1] = 5.0;
        let product = Mat4::product(left, right);
        assert!(near(product.m[0][0], 26.0));
        assert!(near(product.m[0][1], 0.0));
        assert!(Mat4::product(left, id).is_equal(left, 1e-4));
    }

    #[test]
    fn transpose_and_determinant() {
        let mut left = Mat4::ZERO;
        left.m[0][0] = 2.0;
        left.m[1][0] = 4.0;
        let t = left.transpose();
        assert_eq!(t.m[0][1], left.m[1][0]);
        assert!(t.transpose().is_equal(left, 0.0));

        assert!(near(Mat4::IDENTITY.determinant(), 1.0));
        assert!(near(Mat4::ZERO.determinant(), 0.0));

        // Rows [[1, 7, 0, 0], [2, 3, 0, 0], [0, 0, 4, 0], [0, 0, 0, 5]]:
        // det = (1*3 - 7*2) * 4 * 5 = -220.
        let mut tri = Mat4::ZERO;
        tri.m[0][0] = 1.0;
        tri.m[1][0] = 7.0;
        tri.m[0][1] = 2.0;
        tri.m[1][1] = 3.0;
        tri.m[2][2] = 4.0;
        tri.m[3][3] = 5.0;
        assert!(near(tri.determinant(), -220.0));
    }

    #[test]
    fn inverse_keeps_c_results() {
        assert_eq!(Mat4::ZERO.inverse_c_compat(), Mat4::IDENTITY);
        assert_eq!(
            Mat4::scale(Vec3::new(2.0, 2.0, 2.0)).inverse_c_compat(),
            Mat4::ZERO
        );
    }

    #[test]
    fn vector_transforms() {
        let t = Mat4::translate(Vec3::new(1.0, 2.0, 3.0));
        let p = t.mul_vec4(Vec4::new(1.0, 1.0, 1.0, 1.0));
        assert_eq!(p, Vec4::new(2.0, 3.0, 4.0, 1.0));
        let d = t.mul_vec3(Vec3::new(1.0, 1.0, 1.0), 0.0);
        assert_eq!(d, Vec3::new(1.0, 1.0, 1.0));
        let mut proj = Mat4::IDENTITY;
        proj.m[3][3] = 2.0;
        assert_eq!(
            proj.mul_vec3(Vec3::new(2.0, 4.0, 6.0), 1.0),
            Vec3::new(1.0, 2.0, 3.0)
        );
    }

    #[test]
    fn lerp_nan_inf() {
        let half = Mat4::lerp(Mat4::ZERO, Mat4::IDENTITY, 0.5);
        assert!(near(half.m[0][0], 0.5) && near(half.m[0][1], 0.0));
        let mut bad = Mat4::IDENTITY;
        assert!(!bad.has_nan() && !bad.has_inf());
        bad.m[2][1] = f32::NAN;
        assert!(bad.has_nan() && !bad.has_inf());
        bad.m[2][1] = f32::INFINITY;
        assert!(bad.has_inf() && !bad.has_nan());
    }

    #[test]
    fn rotations() {
        let rz = Mat4::rotate_z(FRAC_PI_2);
        let x = rz.mul_vec4(Vec4::new(1.0, 0.0, 0.0, 0.0));
        // m01 = -sin, so +X maps to -Y with this convention.
        assert!(near(x.x, 0.0) && near(x.y, -1.0));
        let axis = Mat4::rotate(Vec3::new(0.0, 0.0, 2.0), FRAC_PI_2);
        let y = axis.mul_vec4(Vec4::new(1.0, 0.0, 0.0, 0.0));
        assert!(near(y.x, 0.0) && near(y.y, 1.0));
        assert_eq!(Mat4::rotate(Vec3::ZERO, 1.0), Mat4::IDENTITY);
        let s = Mat4::scale(Vec3::new(2.0, 3.0, 4.0));
        assert!(near(s.determinant(), 24.0));
        let rx = Mat4::rotate_x(0.3);
        let ry = Mat4::rotate_y(0.3);
        assert!(near(rx.determinant(), 1.0) && near(ry.determinant(), 1.0));
    }

    #[test]
    fn projections() {
        let o = Mat4::ortho(-2.0, 2.0, -1.0, 1.0, 0.1, 100.0);
        assert!(near(o.m[0][0], 0.5) && near(o.m[1][1], 1.0) && o.m[3][3] == 1.0);
        let p = Mat4::perspective(FRAC_PI_2, 1.0, 1.0, 10.0);
        assert!(near(p.m[0][0], 1.0) && near(p.m[1][1], 1.0));
        assert_eq!(p.m[3][2], -1.0); // C field m23
        // Near plane maps to NDC z = -1, far plane to +1.
        let n = p.mul_vec3(Vec3::new(0.0, 0.0, -1.0), 1.0);
        let f = p.mul_vec3(Vec3::new(0.0, 0.0, -10.0), 1.0);
        assert!(near(n.z, -1.0) && near(f.z, 1.0));

        let view = Mat4::look_at(Vec3::new(0.0, 0.0, 5.0), Vec3::ZERO, Vec3::UP);
        let origin = view.mul_vec3(Vec3::ZERO, 1.0);
        assert!(near(origin.z, -5.0) && near(origin.x, 0.0));
    }
}
