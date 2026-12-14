//! The C types and functions the lookup tables use. The scattering physics
//! (`atmosphere_scattering.c`) and the LUT parameterization
//! (`atmosphere_lut_parameterization.c`) stay in C, as does the C library
//! (`calloc` / `free` and the `<math.h>` functions, called through C so the
//! results are bit for bit those of the C code).

use core::ffi::{c_int, c_void};

#[cfg(target_arch = "aarch64")]
use core::arch::aarch64::float32x4_t as SimdVec;
#[cfg(target_arch = "x86")]
use core::arch::x86::__m128 as SimdVec;
#[cfg(target_arch = "x86_64")]
use core::arch::x86_64::__m128 as SimdVec;

/// `simd_float3` off Apple: the engine's `vec3`
/// (`union ALIGN(16) { struct { f32 x, y, z, _w; }; f32 e[4]; simd_vec_t simd; }`).
/// The SIMD member is what fixes the calling convention (see
/// `engine_math::ffi`).
#[repr(C, align(16))]
#[derive(Clone, Copy)]
pub union SimdFloat3 {
    /// `e[4]`: x, y, z and the padding lane.
    pub e: [f32; 4],
    #[cfg(any(target_arch = "x86_64", target_arch = "x86", target_arch = "aarch64"))]
    #[allow(
        dead_code,
        reason = "present only so the C calling convention matches; never read"
    )]
    simd: SimdVec,
}

impl SimdFloat3 {
    /// The C compound literal `(simd_float3){x, y, z}`: the padding lane is 0.
    pub const fn new(x: f32, y: f32, z: f32) -> Self {
        Self { e: [x, y, z, 0.0] }
    }

    /// The four lanes.
    pub fn lanes(self) -> [f32; 4] {
        // SAFETY: every bit pattern of the union is a valid `[f32; 4]`.
        unsafe { self.e }
    }
}

/// `simd_float2` off Apple: `struct { float x, y; }`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SimdFloat2 {
    /// `x`.
    pub x: f32,
    /// `y`.
    pub y: f32,
}

/// `AtmosphereDensityProfile` (`atmosphere_scattering.h`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AtmosphereDensityProfile {
    /// Exponential coefficient.
    pub exp_term: f32,
    /// Scale height for the exponential term (km).
    pub exp_scale: f32,
    /// Linear coefficient.
    pub linear_term: f32,
    /// Constant offset.
    pub constant_term: f32,
    /// Layer width (km).
    pub width: f32,
}

/// `AtmosphereLayerParams` (`atmosphere_scattering.h`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AtmosphereLayerParams {
    /// Rayleigh layer.
    pub rayleigh: AtmosphereDensityProfile,
    /// Mie layer.
    pub mie: AtmosphereDensityProfile,
    /// Ozone layer.
    pub ozone: AtmosphereDensityProfile,
}

/// `ScatteringCoefficients` (`atmosphere_scattering.h`), m^-1.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ScatteringCoefficients {
    /// Rayleigh scattering per channel.
    pub rayleigh: SimdFloat3,
    /// Mie scattering.
    pub mie: f32,
    /// Ozone absorption per channel.
    pub ozone: SimdFloat3,
}

impl ScatteringCoefficients {
    /// All zero, as `memset(0)` leaves it.
    pub const ZERO: Self = Self {
        rayleigh: SimdFloat3::new(0.0, 0.0, 0.0),
        mie: 0.0,
        ozone: SimdFloat3::new(0.0, 0.0, 0.0),
    };
}

/// `ATM_EARTH_RADIUS` (a `double` macro, 6360.0 km).
pub(crate) const ATM_EARTH_RADIUS: f64 = 6360.0;
/// `ATM_ATMOSPHERE_HEIGHT` (a `double` macro, 100.0 km).
pub(crate) const ATM_ATMOSPHERE_HEIGHT: f64 = 100.0;

unsafe extern "C" {
    // ---- atmosphere_scattering.c ----
    pub(crate) fn atm_get_earth_coefficients() -> ScatteringCoefficients;
    pub(crate) fn atm_get_earth_density_profiles(out_params: *mut AtmosphereLayerParams);
    #[allow(clippy::too_many_arguments, reason = "mirrors the C signature")]
    pub(crate) fn atm_optical_depth(
        origin: SimdFloat3,
        direction: SimdFloat3,
        max_distance: f32,
        planet_radius: f32,
        atmo_height: f32,
        coeffs: ScatteringCoefficients,
        profiles: AtmosphereLayerParams,
        num_samples: c_int,
    ) -> SimdFloat3;
    pub(crate) fn atm_transmittance_from_optical_depth(optical_depth: SimdFloat3) -> SimdFloat3;
    #[allow(clippy::too_many_arguments, reason = "mirrors the C signature")]
    pub(crate) fn atm_combined_scattering(
        view_origin: SimdFloat3,
        view_dir: SimdFloat3,
        sun_dir: SimdFloat3,
        max_distance: f32,
        planet_radius: f32,
        atmo_height: f32,
        coeffs: ScatteringCoefficients,
        profiles: AtmosphereLayerParams,
        num_samples: c_int,
    ) -> SimdFloat3;

    // ---- atmosphere_lut_parameterization.c ----
    pub(crate) fn atm_transmittance_lut_decode(
        uv: SimdFloat2,
        planet_radius: f32,
        atmo_height: f32,
        out_height: *mut f32,
        out_view_zenith_cos: *mut f32,
    );
    pub(crate) fn atm_skyview_lut_decode(
        uv: SimdFloat2,
        view_height: f32,
        planet_radius: f32,
        atmo_height: f32,
        up_dir: SimdFloat3,
    ) -> SimdFloat3;
    pub(crate) fn atm_distance_to_atmosphere_boundary(
        pos: SimdFloat3,
        dir: SimdFloat3,
        planet_radius: f32,
        atmo_height: f32,
        intersect_ground: *mut bool,
    ) -> f32;

    // ---- C library ----
    pub(crate) fn calloc(count: usize, size: usize) -> *mut c_void;
    pub(crate) fn free(ptr: *mut c_void);
    pub(crate) fn sqrtf(x: f32) -> f32;
    pub(crate) fn fmaxf(x: f32, y: f32) -> f32;
    pub(crate) fn sinf(x: f32) -> f32;
    pub(crate) fn cosf(x: f32) -> f32;
}
