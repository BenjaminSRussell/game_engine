//! The lookup-table state and the `atmosphere_lut_*` exports.

use core::cell::UnsafeCell;
use core::ffi::c_int;
use core::ptr;

use crate::c::{
    self, ATM_ATMOSPHERE_HEIGHT, ATM_EARTH_RADIUS, AtmosphereDensityProfile, AtmosphereLayerParams,
    ScatteringCoefficients, SimdFloat2, SimdFloat3,
};

/// `TRANSMITTANCE_WIDTH` (`atmosphere_common.h`).
pub const TRANSMITTANCE_WIDTH: c_int = 256;
/// `TRANSMITTANCE_HEIGHT`.
pub const TRANSMITTANCE_HEIGHT: c_int = 64;
/// `SKYVIEW_WIDTH`.
pub const SKYVIEW_WIDTH: c_int = 192;
/// `SKYVIEW_HEIGHT`.
pub const SKYVIEW_HEIGHT: c_int = 108;

const TRANSMITTANCE_FLOATS: usize = (TRANSMITTANCE_WIDTH * TRANSMITTANCE_HEIGHT * 4) as usize;
const SKY_VIEW_FLOATS: usize = (SKYVIEW_WIDTH * SKYVIEW_HEIGHT * 4) as usize;

/// The `float` arguments C passes for the two `double` macros.
const PLANET_RADIUS: f32 = ATM_EARTH_RADIUS as f32;
const ATMO_HEIGHT: f32 = ATM_ATMOSPHERE_HEIGHT as f32;

/// `AtmosphereLUTSystem`.
struct LutSystem {
    transmittance_lut: *mut f32,
    sky_view_lut: *mut f32,
    version: u32,
    coeffs: ScatteringCoefficients,
    layers: AtmosphereLayerParams,
    ready: bool,
}

const ZERO_PROFILE: AtmosphereDensityProfile = AtmosphereDensityProfile {
    exp_term: 0.0,
    exp_scale: 0.0,
    linear_term: 0.0,
    constant_term: 0.0,
    width: 0.0,
};

/// The zeroed state (`static` storage and `memset(0)`).
const ZERO: LutSystem = LutSystem {
    transmittance_lut: ptr::null_mut(),
    sky_view_lut: ptr::null_mut(),
    version: 0,
    coeffs: ScatteringCoefficients::ZERO,
    layers: AtmosphereLayerParams {
        rayleigh: ZERO_PROFILE,
        mie: ZERO_PROFILE,
        ozone: ZERO_PROFILE,
    },
    ready: false,
};

/// `g_lut_system`. Like the C global it has no locking: the API is
/// single-threaded.
struct Global(UnsafeCell<LutSystem>);
// SAFETY: same contract as the C global; callers do not use it from two
// threads at once.
unsafe impl Sync for Global {}

static G_LUT_SYSTEM: Global = Global(UnsafeCell::new(ZERO));

fn sys() -> *mut LutSystem {
    G_LUT_SYSTEM.0.get()
}

/// `clampf`: comparisons only, so NaN passes through.
fn clampf(v: f32, lo: f32, hi: f32) -> f32 {
    if v < lo {
        return lo;
    }
    if v > hi {
        return hi;
    }
    v
}

/// `clear_rgba`.
unsafe fn clear_rgba(out_rgba: *mut f32) {
    // SAFETY: the caller passes four writable floats.
    unsafe { ptr::copy_nonoverlapping([0.0f32; 4].as_ptr(), out_rgba, 4) };
}

/// `table_bytes`.
fn table_bytes() -> usize {
    (TRANSMITTANCE_FLOATS + SKY_VIEW_FLOATS) * size_of::<f32>()
}

/// `void atmosphere_lut_init(void)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atmosphere_lut_init() {
    let s = sys();
    // SAFETY: the global is only touched from one thread; the tables are
    // NULL or blocks from calloc.
    unsafe {
        c::free((*s).transmittance_lut.cast());
        c::free((*s).sky_view_lut.cast());
        (*s).transmittance_lut = ptr::null_mut();
        (*s).sky_view_lut = ptr::null_mut();
        (*s).ready = false;
        (*s).version = 0;

        (*s).transmittance_lut = c::calloc(TRANSMITTANCE_FLOATS, size_of::<f32>()).cast();
        (*s).sky_view_lut = c::calloc(SKY_VIEW_FLOATS, size_of::<f32>()).cast();
        if (*s).transmittance_lut.is_null() || (*s).sky_view_lut.is_null() {
            c::free((*s).transmittance_lut.cast());
            c::free((*s).sky_view_lut.cast());
            (*s).transmittance_lut = ptr::null_mut();
            (*s).sky_view_lut = ptr::null_mut();
            return;
        }

        (*s).coeffs = c::atm_get_earth_coefficients();
        c::atm_get_earth_density_profiles(&raw mut (*s).layers);
        (*s).version = 1;
        (*s).ready = true;
    }
}

/// `void atmosphere_lut_shutdown(void)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atmosphere_lut_shutdown() {
    let s = sys();
    // SAFETY: as in `atmosphere_lut_init`.
    unsafe {
        c::free((*s).transmittance_lut.cast());
        c::free((*s).sky_view_lut.cast());
        *s = ZERO;
    }
}

/// `uint32_t atmosphere_lut_version(void)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atmosphere_lut_version() -> u32 {
    // SAFETY: single-threaded read of the global.
    unsafe { (*sys()).version }
}

/// `size_t atmosphere_lut_memory_bytes(void)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atmosphere_lut_memory_bytes() -> usize {
    // SAFETY: single-threaded read of the global.
    if !unsafe { (*sys()).ready } {
        return 0;
    }
    table_bytes()
}

/// `void atmosphere_lut_transmittance_size(int *out_width, int *out_height)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atmosphere_lut_transmittance_size(
    out_width: *mut c_int,
    out_height: *mut c_int,
) {
    // SAFETY: each pointer is NULL or writable.
    unsafe {
        if !out_width.is_null() {
            *out_width = TRANSMITTANCE_WIDTH;
        }
        if !out_height.is_null() {
            *out_height = TRANSMITTANCE_HEIGHT;
        }
    }
}

/// `void atmosphere_lut_sky_view_size(int *out_width, int *out_height)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atmosphere_lut_sky_view_size(
    out_width: *mut c_int,
    out_height: *mut c_int,
) {
    // SAFETY: each pointer is NULL or writable.
    unsafe {
        if !out_width.is_null() {
            *out_width = SKYVIEW_WIDTH;
        }
        if !out_height.is_null() {
            *out_height = SKYVIEW_HEIGHT;
        }
    }
}

/// `const float *atmosphere_lut_transmittance_data(void)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atmosphere_lut_transmittance_data() -> *const f32 {
    // SAFETY: single-threaded read of the global.
    unsafe { (*sys()).transmittance_lut }
}

/// `const float *atmosphere_lut_sky_view_data(void)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atmosphere_lut_sky_view_data() -> *const f32 {
    // SAFETY: single-threaded read of the global.
    unsafe { (*sys()).sky_view_lut }
}

/// `sample_transmittance`.
unsafe fn sample_transmittance(u: f32, v: f32, out_rgba: *mut f32) {
    let s = sys();
    let u = clampf(u, 0.0, 1.0);
    let v = clampf(v, 0.0, 1.0);
    // SAFETY: `out_rgba` holds four writable floats; the global is only
    // touched from one thread.
    unsafe {
        let out = core::slice::from_raw_parts_mut(out_rgba, 4);
        out[0] = 0.0;
        out[1] = 0.0;
        out[2] = 0.0;
        out[3] = 1.0;

        let mut height = 0.0f32;
        let mut mu = 0.0f32;
        c::atm_transmittance_lut_decode(
            SimdFloat2 { x: u, y: v },
            PLANET_RADIUS,
            ATMO_HEIGHT,
            &raw mut height,
            &raw mut mu,
        );
        let sin_mu = c::sqrtf(c::fmaxf(0.0, 1.0 - mu * mu));
        let origin = SimdFloat3::new(0.0, height, 0.0);
        let dir = SimdFloat3::new(sin_mu, mu, 0.0);

        let mut ground_hit = false;
        let dist = c::atm_distance_to_atmosphere_boundary(
            origin,
            dir,
            PLANET_RADIUS,
            ATMO_HEIGHT,
            &raw mut ground_hit,
        );

        // Blocked by the planet: no path to space.
        if ground_hit {
            return;
        }

        // Already at or outside the top, looking out: nothing left to absorb.
        if dist <= 0.0 {
            out[0] = 1.0;
            out[1] = 1.0;
            out[2] = 1.0;
            return;
        }

        let tau = c::atm_optical_depth(
            origin,
            dir,
            dist,
            PLANET_RADIUS,
            ATMO_HEIGHT,
            (*s).coeffs,
            (*s).layers,
            40,
        );
        let transmittance = c::atm_transmittance_from_optical_depth(tau).lanes();
        out[0] = transmittance[0];
        out[1] = transmittance[1];
        out[2] = transmittance[2];
    }
}

/// `ATM_EARTH_RADIUS + 0.002f`: a `double` sum, narrowed to `float`.
pub(crate) const VIEW_HEIGHT: f32 = (ATM_EARTH_RADIUS + 0.002f32 as f64) as f32;

/// `sample_sky_view`.
unsafe fn sample_sky_view(u: f32, v: f32, sun_phi: f32, sun_theta: f32, out_rgba: *mut f32) {
    let s = sys();
    let u = clampf(u, 0.0, 1.0);
    let v = clampf(v, 0.0, 1.0);
    // SAFETY: as in `sample_transmittance`.
    unsafe {
        let out = core::slice::from_raw_parts_mut(out_rgba, 4);
        out[0] = 0.0;
        out[1] = 0.0;
        out[2] = 0.0;
        out[3] = 1.0;

        let sun_dir = SimdFloat3::new(
            c::sinf(sun_theta) * c::cosf(sun_phi),
            c::cosf(sun_theta),
            c::sinf(sun_theta) * c::sinf(sun_phi),
        );
        let view_height = VIEW_HEIGHT;
        let view_pos = SimdFloat3::new(0.0, view_height, 0.0);
        let up = SimdFloat3::new(0.0, 1.0, 0.0);
        let view_dir = c::atm_skyview_lut_decode(
            SimdFloat2 { x: u, y: v },
            view_height,
            PLANET_RADIUS,
            ATMO_HEIGHT,
            up,
        );

        let mut ground_hit = false;
        let dist = c::atm_distance_to_atmosphere_boundary(
            view_pos,
            view_dir,
            PLANET_RADIUS,
            ATMO_HEIGHT,
            &raw mut ground_hit,
        );
        if ground_hit || dist <= 0.0 {
            return;
        }

        let color = c::atm_combined_scattering(
            view_pos,
            view_dir,
            sun_dir,
            dist,
            PLANET_RADIUS,
            ATMO_HEIGHT,
            (*s).coeffs,
            (*s).layers,
            32,
        )
        .lanes();
        out[0] = color[0];
        out[1] = color[1];
        out[2] = color[2];
    }
}

/// `void atmosphere_lut_sample_transmittance(float u, float v, float out_rgba[4])`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atmosphere_lut_sample_transmittance(u: f32, v: f32, out_rgba: *mut f32) {
    if out_rgba.is_null() {
        return;
    }
    // SAFETY: `out_rgba` holds four writable floats.
    unsafe {
        if !(*sys()).ready {
            clear_rgba(out_rgba);
            return;
        }
        sample_transmittance(u, v, out_rgba);
    }
}

/// `void atmosphere_lut_sample_sky_view(float u, float v, float sun_phi,
/// float sun_theta, float out_rgba[4])`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atmosphere_lut_sample_sky_view(
    u: f32,
    v: f32,
    sun_phi: f32,
    sun_theta: f32,
    out_rgba: *mut f32,
) {
    if out_rgba.is_null() {
        return;
    }
    // SAFETY: `out_rgba` holds four writable floats.
    unsafe {
        if !(*sys()).ready {
            clear_rgba(out_rgba);
            return;
        }
        sample_sky_view(u, v, sun_phi, sun_theta, out_rgba);
    }
}

/// `void atmosphere_lut_generate_transmittance(void)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atmosphere_lut_generate_transmittance() {
    let s = sys();
    // SAFETY: the table holds TRANSMITTANCE_FLOATS floats while `ready`.
    unsafe {
        if !(*s).ready || (*s).transmittance_lut.is_null() {
            return;
        }
        for y in 0..TRANSMITTANCE_HEIGHT {
            for x in 0..TRANSMITTANCE_WIDTH {
                let mut rgba = [0.0f32; 4];
                let u = x as f32 / (TRANSMITTANCE_WIDTH - 1) as f32;
                let v = y as f32 / (TRANSMITTANCE_HEIGHT - 1) as f32;
                let idx = ((y * TRANSMITTANCE_WIDTH + x) * 4) as usize;

                sample_transmittance(u, v, rgba.as_mut_ptr());
                ptr::copy_nonoverlapping(rgba.as_ptr(), (*s).transmittance_lut.add(idx), 4);
            }
        }
        (*s).version = (*s).version.wrapping_add(1);
    }
}

/// `void atmosphere_lut_generate_sky_view(float sun_phi, float sun_theta)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atmosphere_lut_generate_sky_view(sun_phi: f32, sun_theta: f32) {
    let s = sys();
    // SAFETY: the table holds SKY_VIEW_FLOATS floats while `ready`.
    unsafe {
        if !(*s).ready || (*s).sky_view_lut.is_null() {
            return;
        }
        for y in 0..SKYVIEW_HEIGHT {
            for x in 0..SKYVIEW_WIDTH {
                let mut rgba = [0.0f32; 4];
                let u = x as f32 / (SKYVIEW_WIDTH - 1) as f32;
                let v = y as f32 / (SKYVIEW_HEIGHT - 1) as f32;
                let idx = ((y * SKYVIEW_WIDTH + x) * 4) as usize;

                sample_sky_view(u, v, sun_phi, sun_theta, rgba.as_mut_ptr());
                ptr::copy_nonoverlapping(rgba.as_ptr(), (*s).sky_view_lut.add(idx), 4);
            }
        }
        (*s).version = (*s).version.wrapping_add(1);
    }
}
