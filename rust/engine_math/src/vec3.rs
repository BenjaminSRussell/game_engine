//! 3- and 4-component vectors. Port of `vec3_geometry.c` and the inline
//! helpers in `vec3_ops.h` that it and the matrix code use.

/// A 3D vector.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec3 {
    /// X component.
    pub x: f32,
    /// Y component.
    pub y: f32,
    /// Z component.
    pub z: f32,
}

/// A 4D vector.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec4 {
    /// X component.
    pub x: f32,
    /// Y component.
    pub y: f32,
    /// Z component.
    pub z: f32,
    /// W component.
    pub w: f32,
}

impl Vec4 {
    /// Builds a vector from its components.
    #[must_use]
    pub const fn new(x: f32, y: f32, z: f32, w: f32) -> Self {
        Self { x, y, z, w }
    }
}

impl Vec3 {
    /// The zero vector.
    pub const ZERO: Self = Self::new(0.0, 0.0, 0.0);
    /// `vec3_up()`: +Y.
    pub const UP: Self = Self::new(0.0, 1.0, 0.0);
    /// `vec3_right()`: +X.
    pub const RIGHT: Self = Self::new(1.0, 0.0, 0.0);

    /// Builds a vector from its components.
    #[must_use]
    pub const fn new(x: f32, y: f32, z: f32) -> Self {
        Self { x, y, z }
    }

    /// Scales by `s` (`vec3_mul`).
    #[must_use]
    pub fn scale(self, s: f32) -> Self {
        Self::new(self.x * s, self.y * s, self.z * s)
    }

    /// Dot product (`vec3_dot`).
    #[must_use]
    pub fn dot(self, b: Self) -> f32 {
        self.x * b.x + self.y * b.y + self.z * b.z
    }

    /// Cross product (`vec3_cross`).
    #[must_use]
    pub fn cross(self, b: Self) -> Self {
        Self::new(
            self.y * b.z - self.z * b.y,
            self.z * b.x - self.x * b.z,
            self.x * b.y - self.y * b.x,
        )
    }

    /// Squared length (`vec3_length_sq`).
    #[must_use]
    pub fn length_sq(self) -> f32 {
        self.dot(self)
    }

    /// Length (`vec3_length`).
    #[must_use]
    pub fn length(self) -> f32 {
        self.length_sq().sqrt()
    }

    /// Unit vector, or zero when the length is below `1e-6`
    /// (`vec3_normalize`).
    #[must_use]
    pub fn normalize(self) -> Self {
        let len = self.length();
        if len < 1e-6 {
            return Self::ZERO;
        }
        self / len
    }

    /// Linear interpolation `a + (b - a) * t` (`vec3_lerp`).
    #[must_use]
    pub fn lerp(self, b: Self, t: f32) -> Self {
        self + (b - self).scale(t)
    }

    /// Angle in radians between `self` and `b`; 0 if either is shorter than
    /// `1e-6` (`vec3_angle_between`).
    #[must_use]
    pub fn angle_between(self, b: Self) -> f32 {
        let dot = self.dot(b);
        let len_a = self.length();
        let len_b = b.length();
        if len_a < 1e-6 || len_b < 1e-6 {
            return 0.0;
        }
        (dot / (len_a * len_b)).acos()
    }

    /// Spherical interpolation; falls back to [`Vec3::lerp`] for nearly
    /// parallel vectors (`vec3_slerp`).
    #[must_use]
    pub fn slerp(self, b: Self, t: f32) -> Self {
        let angle = self.angle_between(b);
        if angle < 1e-6 {
            return self.lerp(b, t);
        }
        let sin_angle = angle.sin();
        let inv_sin_angle = 1.0 / sin_angle;
        let coeff1 = ((1.0 - t) * angle).sin() * inv_sin_angle;
        let coeff2 = (t * angle).sin() * inv_sin_angle;
        self.scale(coeff1) + b.scale(coeff2)
    }

    /// Reflects `self` about `normal` (`vec3_reflect`).
    #[must_use]
    pub fn reflect(self, normal: Self) -> Self {
        let dot = self.dot(normal);
        self - normal.scale(2.0 * dot)
    }

    /// Projection onto `onto`; zero when `onto` is shorter than `1e-3`
    /// (squared length below `1e-6`) (`vec3_project`).
    #[must_use]
    pub fn project(self, onto: Self) -> Self {
        let dot = self.dot(onto);
        let len_sq = onto.dot(onto);
        if len_sq < 1e-6 {
            return Self::ZERO;
        }
        onto.scale(dot / len_sq)
    }

    /// Projection onto the plane with normal `normal`
    /// (`vec3_project_plane`).
    #[must_use]
    pub fn project_plane(self, normal: Self) -> Self {
        self - self.project(normal)
    }

    /// True when every component differs by less than `tolerance`
    /// (`vec3_is_equal`).
    #[must_use]
    pub fn is_equal(self, b: Self, tolerance: f32) -> bool {
        (self.x - b.x).abs() < tolerance
            && (self.y - b.y).abs() < tolerance
            && (self.z - b.z).abs() < tolerance
    }

    /// `n` if `n_ref` faces against `i`, otherwise `-n`
    /// (`vec3_face_forward`).
    #[must_use]
    pub fn face_forward(n: Self, i: Self, n_ref: Self) -> Self {
        if n_ref.dot(i) < 0.0 { n } else { n.scale(-1.0) }
    }

    /// The part of `self` orthogonal to `reference` (`vec3_orthogonal`).
    #[must_use]
    pub fn orthogonal(self, reference: Self) -> Self {
        let parallel = self.project(reference);
        self - parallel
    }
}

impl core::ops::Add for Vec3 {
    type Output = Self;
    /// Component-wise sum (`vec3_add`).
    fn add(self, b: Self) -> Self {
        Self::new(self.x + b.x, self.y + b.y, self.z + b.z)
    }
}

impl core::ops::Sub for Vec3 {
    type Output = Self;
    /// Component-wise difference (`vec3_sub`).
    fn sub(self, b: Self) -> Self {
        Self::new(self.x - b.x, self.y - b.y, self.z - b.z)
    }
}

impl core::ops::Div<f32> for Vec3 {
    type Output = Self;
    /// Multiplies by `1 / s`, as `vec3_div` does. This rounds differently
    /// from dividing each component by `s`.
    fn div(self, s: f32) -> Self {
        let inv = 1.0 / s;
        Self::new(self.x * inv, self.y * inv, self.z * inv)
    }
}

#[cfg(test)]
mod tests {
    //! Port of `tests/vec3_geometry_test.c`.
    use super::*;
    use core::f32::consts::FRAC_PI_2;

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() <= 1e-4
    }

    #[test]
    fn angle_between() {
        let x = Vec3::new(1.0, 0.0, 0.0);
        let y = Vec3::new(0.0, 1.0, 0.0);
        assert!(near(x.angle_between(y), FRAC_PI_2));
        assert!(near(x.angle_between(x), 0.0));
        assert!(near(x.angle_between(x.scale(-1.0)), core::f32::consts::PI));
        assert_eq!(Vec3::ZERO.angle_between(x), 0.0);
    }

    #[test]
    fn slerp_endpoints_and_midpoint() {
        let x = Vec3::new(1.0, 0.0, 0.0);
        let y = Vec3::new(0.0, 1.0, 0.0);
        assert!(x.slerp(y, 0.0).is_equal(x, 1e-4));
        assert!(x.slerp(y, 1.0).is_equal(y, 1e-4));
        let h = core::f32::consts::FRAC_1_SQRT_2;
        assert!(x.slerp(y, 0.5).is_equal(Vec3::new(h, h, 0.0), 1e-4));
        // Parallel vectors take the lerp path.
        assert!(
            x.slerp(x.scale(2.0), 0.5)
                .is_equal(Vec3::new(1.5, 0.0, 0.0), 1e-4)
        );
    }

    #[test]
    fn reflect_project() {
        let v = Vec3::new(1.0, -1.0, 0.0);
        let n = Vec3::new(0.0, 1.0, 0.0);
        assert!(v.reflect(n).is_equal(Vec3::new(1.0, 1.0, 0.0), 1e-6));
        assert!(v.project(n).is_equal(Vec3::new(0.0, -1.0, 0.0), 1e-6));
        assert!(v.project_plane(n).is_equal(Vec3::new(1.0, 0.0, 0.0), 1e-6));
        assert_eq!(v.project(Vec3::ZERO), Vec3::ZERO);
        assert!(v.orthogonal(n).is_equal(Vec3::new(1.0, 0.0, 0.0), 1e-6));
    }

    #[test]
    fn face_forward_and_equality() {
        let n = Vec3::new(0.0, 0.0, 1.0);
        let into = Vec3::new(0.0, 0.0, -1.0);
        assert_eq!(Vec3::face_forward(n, into, n), n);
        assert_eq!(Vec3::face_forward(n, n, n), n.scale(-1.0));
        assert!(!n.is_equal(n, 0.0), "tolerance is strict (<)");
        assert!(near(Vec3::new(3.0, 4.0, 0.0).length(), 5.0));
        assert_eq!(Vec3::new(1e-7, 0.0, 0.0).normalize(), Vec3::ZERO);
    }
}
