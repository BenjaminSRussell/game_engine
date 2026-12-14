//! `#[repr(C)]` copies of the C types in `src/engine/lighting/light_types.h`
//! and the `Vec3` union from `src/engine/include/core/math/types.h`. The
//! `const` checks at the bottom pin sizes and field offsets;
//! `tests/parity/light_system_parity_test.c` checks the same numbers on the C
//! side with `_Static_assert`.

use core::ffi::c_int;
use core::mem::offset_of;

#[cfg(target_arch = "aarch64")]
use core::arch::aarch64::float32x4_t as SimdVec;
#[cfg(target_arch = "x86")]
use core::arch::x86::__m128 as SimdVec;
#[cfg(target_arch = "x86_64")]
use core::arch::x86_64::__m128 as SimdVec;

/// C `vec3` / `Vec3`:
/// `union ALIGN(16) { struct { f32 x, y, z, _w; }; f32 e[4]; simd_vec_t simd; }`.
/// Sixteen bytes, sixteen-aligned; the SIMD member is copied so the layout
/// and any by-value use match C exactly.
#[repr(C, align(16))]
#[derive(Clone, Copy)]
pub union Vec3 {
    /// `e[4]`: `x`, `y`, `z`, `_w` (padding lane).
    pub e: [f32; 4],
    #[cfg(any(target_arch = "x86_64", target_arch = "x86", target_arch = "aarch64"))]
    #[allow(
        dead_code,
        reason = "present only so the layout matches the C union; never read"
    )]
    simd: SimdVec,
}

impl Vec3 {
    /// `(Vec3){x, y, z}`: the unnamed fourth lane is zero, as in a C
    /// compound literal.
    pub const fn new(x: f32, y: f32, z: f32) -> Self {
        Self { e: [x, y, z, 0.0] }
    }

    /// The four lanes.
    pub fn lanes(self) -> [f32; 4] {
        // SAFETY: every bit pattern of the sixteen bytes is four valid floats.
        unsafe { self.e }
    }
}

/// C `LightType`. Kept as a plain `int`: C stores whatever value the caller
/// passes, so a Rust enum could hold an invalid discriminant.
pub type LightType = c_int;

/// `LIGHT_TYPE_DIRECTIONAL`.
pub const LIGHT_TYPE_DIRECTIONAL: LightType = 0;
/// `LIGHT_TYPE_POINT`.
pub const LIGHT_TYPE_POINT: LightType = 1;
/// `LIGHT_TYPE_SPOT`.
pub const LIGHT_TYPE_SPOT: LightType = 2;
/// `LIGHT_TYPE_AREA`.
pub const LIGHT_TYPE_AREA: LightType = 3;
/// `LIGHT_TYPE_SKY`.
pub const LIGHT_TYPE_SKY: LightType = 4;

/// C `LightBase`: the parameters every light shares.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct LightBase {
    /// `id`; 0 means no light.
    pub id: u32,
    /// `type`.
    pub type_: LightType,
    /// `enabled`.
    pub enabled: bool,
    /// `cast_shadows`.
    pub cast_shadows: bool,
    /// `color`.
    pub color: Vec3,
    /// `intensity`.
    pub intensity: f32,
    /// `shadow_bias`.
    pub shadow_bias: f32,
    /// `shadow_normal_bias`.
    pub shadow_normal_bias: f32,
    /// `shadow_map_resolution`.
    pub shadow_map_resolution: u32,
}

/// C `DirectionalLight`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct DirectionalLight {
    /// `base`.
    pub base: LightBase,
    /// `direction`.
    pub direction: Vec3,
}

/// C `PointLight`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PointLight {
    /// `base`.
    pub base: LightBase,
    /// `position`.
    pub position: Vec3,
    /// `range`.
    pub range: f32,
    /// `constant_attenuation`.
    pub constant_attenuation: f32,
    /// `linear_attenuation`.
    pub linear_attenuation: f32,
    /// `quadratic_attenuation`.
    pub quadratic_attenuation: f32,
    /// `ies_texture_id`.
    pub ies_texture_id: u32,
    /// `use_ies_profile`.
    pub use_ies_profile: bool,
    /// `source_radius`.
    pub source_radius: f32,
    /// `source_length`.
    pub source_length: f32,
}

/// C `SpotLight`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct SpotLight {
    /// `base`.
    pub base: LightBase,
    /// `position`.
    pub position: Vec3,
    /// `direction`.
    pub direction: Vec3,
    /// `range`.
    pub range: f32,
    /// `inner_cone_angle` (radians).
    pub inner_cone_angle: f32,
    /// `outer_cone_angle` (radians).
    pub outer_cone_angle: f32,
    /// `constant_attenuation`.
    pub constant_attenuation: f32,
    /// `linear_attenuation`.
    pub linear_attenuation: f32,
    /// `quadratic_attenuation`.
    pub quadratic_attenuation: f32,
    /// `ies_texture_id`.
    pub ies_texture_id: u32,
    /// `use_ies_profile`.
    pub use_ies_profile: bool,
    /// `source_radius`.
    pub source_radius: f32,
    /// `cookie_texture_id`.
    pub cookie_texture_id: u32,
}

/// C `SkyLight`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct SkyLight {
    /// `base`.
    pub base: LightBase,
    /// `cubemap_texture_id`.
    pub cubemap_texture_id: u32,
    /// `tint_color`.
    pub tint_color: Vec3,
    /// `rotation`.
    pub rotation: f32,
    /// `contrast`.
    pub contrast: f32,
    /// `real_time_capture`.
    pub real_time_capture: bool,
}

/// C `Light`: `struct { union { LightBase base; DirectionalLight directional;
/// PointLight point; SpotLight spot; SkyLight sky; }; }`. A `repr(C)` union
/// with the same members has the same size, alignment and offsets. `raw`
/// is not in C; it covers all 128 bytes so a whole light can be zeroed and
/// copied byte for byte (padding included), like C's `memset` and struct
/// assignment.
#[repr(C)]
#[derive(Clone, Copy)]
pub union Light {
    /// `base`.
    pub base: LightBase,
    /// `directional`.
    pub directional: DirectionalLight,
    /// `point`.
    pub point: PointLight,
    /// `spot`.
    pub spot: SpotLight,
    /// `sky`.
    pub sky: SkyLight,
    /// Every byte of the light.
    pub raw: [u8; 128],
}

impl Light {
    /// All bytes zero (`memset(light, 0, sizeof(Light))`).
    pub const ZERO: Self = Self { raw: [0; 128] };
}

const _: () = {
    assert!(size_of::<Vec3>() == 16 && align_of::<Vec3>() == 16);
    assert!(size_of::<LightBase>() == 48 && align_of::<LightBase>() == 16);
    assert!(offset_of!(LightBase, type_) == 4);
    assert!(offset_of!(LightBase, enabled) == 8);
    assert!(offset_of!(LightBase, cast_shadows) == 9);
    assert!(offset_of!(LightBase, color) == 16);
    assert!(offset_of!(LightBase, intensity) == 32);
    assert!(offset_of!(LightBase, shadow_bias) == 36);
    assert!(offset_of!(LightBase, shadow_normal_bias) == 40);
    assert!(offset_of!(LightBase, shadow_map_resolution) == 44);
    assert!(size_of::<DirectionalLight>() == 64);
    assert!(offset_of!(DirectionalLight, direction) == 48);
    assert!(size_of::<PointLight>() == 96);
    assert!(offset_of!(PointLight, position) == 48);
    assert!(offset_of!(PointLight, range) == 64);
    assert!(offset_of!(PointLight, quadratic_attenuation) == 76);
    assert!(offset_of!(PointLight, ies_texture_id) == 80);
    assert!(offset_of!(PointLight, use_ies_profile) == 84);
    assert!(offset_of!(PointLight, source_radius) == 88);
    assert!(offset_of!(PointLight, source_length) == 92);
    assert!(size_of::<SpotLight>() == 128);
    assert!(offset_of!(SpotLight, direction) == 64);
    assert!(offset_of!(SpotLight, range) == 80);
    assert!(offset_of!(SpotLight, inner_cone_angle) == 84);
    assert!(offset_of!(SpotLight, outer_cone_angle) == 88);
    assert!(offset_of!(SpotLight, constant_attenuation) == 92);
    assert!(offset_of!(SpotLight, quadratic_attenuation) == 100);
    assert!(offset_of!(SpotLight, ies_texture_id) == 104);
    assert!(offset_of!(SpotLight, use_ies_profile) == 108);
    assert!(offset_of!(SpotLight, source_radius) == 112);
    assert!(offset_of!(SpotLight, cookie_texture_id) == 116);
    assert!(size_of::<SkyLight>() == 96);
    assert!(offset_of!(SkyLight, cubemap_texture_id) == 48);
    assert!(offset_of!(SkyLight, tint_color) == 64);
    assert!(offset_of!(SkyLight, rotation) == 80);
    assert!(offset_of!(SkyLight, contrast) == 84);
    assert!(offset_of!(SkyLight, real_time_capture) == 88);
    assert!(size_of::<Light>() == 128 && align_of::<Light>() == 16);
};
