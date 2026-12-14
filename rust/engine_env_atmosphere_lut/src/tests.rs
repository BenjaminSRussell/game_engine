//! Unit tests. The C scattering and parameterization functions are stood in
//! for by the recording stubs below, with simple made-up physics that makes
//! each branch easy to reach. The bit-for-bit comparison with the real C code
//! is `tests/parity/atmosphere_lut_parity_test.c`.

use super::c::{AtmosphereLayerParams, ScatteringCoefficients, SimdFloat2, SimdFloat3};
use super::lut::*;
use core::ffi::c_int;
use std::sync::{Mutex, MutexGuard};

/// Every stub call: its name and its arguments as floats.
static CALLS: Mutex<Vec<(&'static str, Vec<f32>)>> = Mutex::new(Vec::new());
/// The LUT state is one global, so the tests run one at a time.
static SERIAL: Mutex<()> = Mutex::new(());

fn record(name: &'static str, args: Vec<f32>) {
    CALLS.lock().unwrap().push((name, args));
}

fn take_calls() -> Vec<(&'static str, Vec<f32>)> {
    core::mem::take(&mut *CALLS.lock().unwrap())
}

fn serial() -> MutexGuard<'static, ()> {
    let g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    // SAFETY: serialised by the guard.
    unsafe { atmosphere_lut_shutdown() };
    take_calls();
    g
}

fn v3(v: SimdFloat3) -> [f32; 3] {
    let l = v.lanes();
    [l[0], l[1], l[2]]
}

#[allow(
    clippy::too_many_arguments,
    reason = "the stubs mirror the C signatures"
)]
mod stubs {
    use super::*;

    #[unsafe(no_mangle)]
    extern "C" fn atm_get_earth_coefficients() -> ScatteringCoefficients {
        record("coeffs", vec![]);
        ScatteringCoefficients {
            rayleigh: SimdFloat3::new(1.0, 2.0, 3.0),
            mie: 4.0,
            ozone: SimdFloat3::new(5.0, 6.0, 7.0),
        }
    }

    #[unsafe(no_mangle)]
    unsafe extern "C" fn atm_get_earth_density_profiles(out: *mut AtmosphereLayerParams) {
        record("profiles", vec![]);
        // SAFETY: the port passes its own layers field.
        unsafe {
            (*out).rayleigh.exp_scale = 8.0;
            (*out).mie.exp_scale = 1.2;
            (*out).ozone.width = 25.0;
        }
    }

    /// height = R + v * H; mu = 2u - 1.
    #[unsafe(no_mangle)]
    unsafe extern "C" fn atm_transmittance_lut_decode(
        uv: SimdFloat2,
        planet_radius: f32,
        atmo_height: f32,
        out_height: *mut f32,
        out_mu: *mut f32,
    ) {
        record("tdecode", vec![uv.x, uv.y, planet_radius, atmo_height]);
        // SAFETY: the port passes two writable floats.
        unsafe {
            *out_height = planet_radius + uv.y * atmo_height;
            *out_mu = 2.0 * uv.x - 1.0;
        }
    }

    /// Ground when looking more than half down; distance 0 at or above the
    /// top; otherwise 10 + pos.y - R.
    #[unsafe(no_mangle)]
    unsafe extern "C" fn atm_distance_to_atmosphere_boundary(
        pos: SimdFloat3,
        dir: SimdFloat3,
        planet_radius: f32,
        atmo_height: f32,
        ground: *mut bool,
    ) -> f32 {
        let (p, d) = (pos.lanes(), dir.lanes());
        record(
            "dist",
            vec![
                p[0],
                p[1],
                p[2],
                p[3],
                d[0],
                d[1],
                d[2],
                d[3],
                planet_radius,
                atmo_height,
            ],
        );
        // SAFETY: the port passes a writable bool.
        unsafe { *ground = d[1] < -0.5 };
        if p[1] >= planet_radius + atmo_height {
            return 0.0;
        }
        10.0 + p[1] - planet_radius
    }

    #[unsafe(no_mangle)]
    extern "C" fn atm_optical_depth(
        origin: SimdFloat3,
        dir: SimdFloat3,
        max_distance: f32,
        planet_radius: f32,
        atmo_height: f32,
        coeffs: ScatteringCoefficients,
        profiles: AtmosphereLayerParams,
        num_samples: c_int,
    ) -> SimdFloat3 {
        let mut a: Vec<f32> = v3(origin).into();
        a.extend(v3(dir));
        a.extend([max_distance, planet_radius, atmo_height]);
        a.extend(v3(coeffs.rayleigh));
        a.push(coeffs.mie);
        a.extend(v3(coeffs.ozone));
        a.extend([
            profiles.rayleigh.exp_scale,
            profiles.mie.exp_scale,
            profiles.ozone.width,
        ]);
        a.push(num_samples as f32);
        record("optical", a);
        SimdFloat3::new(max_distance, coeffs.mie, num_samples as f32)
    }

    #[unsafe(no_mangle)]
    extern "C" fn atm_transmittance_from_optical_depth(tau: SimdFloat3) -> SimdFloat3 {
        let t = v3(tau);
        record("trans", t.into());
        SimdFloat3::new(t[0] * 0.5, t[1] + 0.25, t[2] - 1.0)
    }

    /// Direction (u, 1 - 2v, 0): v = 1 looks straight down.
    #[unsafe(no_mangle)]
    extern "C" fn atm_skyview_lut_decode(
        uv: SimdFloat2,
        view_height: f32,
        planet_radius: f32,
        atmo_height: f32,
        up: SimdFloat3,
    ) -> SimdFloat3 {
        let mut a = vec![uv.x, uv.y, view_height, planet_radius, atmo_height];
        a.extend(v3(up));
        record("skydecode", a);
        SimdFloat3::new(uv.x, 1.0 - 2.0 * uv.y, 0.0)
    }

    #[unsafe(no_mangle)]
    extern "C" fn atm_combined_scattering(
        view_origin: SimdFloat3,
        view_dir: SimdFloat3,
        sun_dir: SimdFloat3,
        max_distance: f32,
        planet_radius: f32,
        atmo_height: f32,
        coeffs: ScatteringCoefficients,
        profiles: AtmosphereLayerParams,
        num_samples: c_int,
    ) -> SimdFloat3 {
        let mut a: Vec<f32> = v3(view_origin).into();
        a.extend(v3(view_dir));
        a.extend(v3(sun_dir));
        a.extend([max_distance, planet_radius, atmo_height, coeffs.mie]);
        a.push(profiles.mie.exp_scale);
        a.push(num_samples as f32);
        record("combined", a);
        sun_dir
    }
}

#[test]
fn before_init_everything_is_empty() {
    let _g = serial();
    // SAFETY: serialised; out-pointers are valid or NULL.
    unsafe {
        assert_eq!(atmosphere_lut_version(), 0);
        assert_eq!(atmosphere_lut_memory_bytes(), 0);
        assert!(atmosphere_lut_transmittance_data().is_null());
        assert!(atmosphere_lut_sky_view_data().is_null());
        let mut rgba = [9.0f32; 4];
        atmosphere_lut_sample_transmittance(0.5, 0.5, rgba.as_mut_ptr());
        assert_eq!(rgba, [0.0; 4]);
        rgba = [9.0; 4];
        atmosphere_lut_sample_sky_view(0.5, 0.5, 0.0, 0.0, rgba.as_mut_ptr());
        assert_eq!(rgba, [0.0; 4]);
        atmosphere_lut_sample_transmittance(0.5, 0.5, core::ptr::null_mut());
        atmosphere_lut_sample_sky_view(0.5, 0.5, 0.0, 0.0, core::ptr::null_mut());
        atmosphere_lut_generate_transmittance();
        atmosphere_lut_generate_sky_view(0.0, 0.0);
        assert_eq!(atmosphere_lut_version(), 0);
    }
    assert!(take_calls().is_empty());
}

#[test]
fn sizes_and_null_outputs() {
    let _g = serial();
    let (mut w, mut h) = (0, 0);
    // SAFETY: valid or NULL pointers.
    unsafe {
        atmosphere_lut_transmittance_size(&raw mut w, &raw mut h);
        assert_eq!((w, h), (256, 64));
        atmosphere_lut_sky_view_size(&raw mut w, &raw mut h);
        assert_eq!((w, h), (192, 108));
        w = -1;
        atmosphere_lut_transmittance_size(&raw mut w, core::ptr::null_mut());
        assert_eq!(w, 256);
        h = -1;
        atmosphere_lut_sky_view_size(core::ptr::null_mut(), &raw mut h);
        assert_eq!(h, 108);
        atmosphere_lut_transmittance_size(core::ptr::null_mut(), core::ptr::null_mut());
    }
}

#[test]
fn init_reinit_and_shutdown() {
    let _g = serial();
    // SAFETY: serialised; the tables hold the sizes the header gives.
    unsafe {
        atmosphere_lut_init();
        let calls: Vec<_> = take_calls().into_iter().map(|c| c.0).collect();
        assert_eq!(calls, ["coeffs", "profiles"]);
        assert_eq!(atmosphere_lut_version(), 1);
        assert_eq!(
            atmosphere_lut_memory_bytes(),
            (256 * 64 + 192 * 108) * 4 * 4
        );
        let t = atmosphere_lut_transmittance_data();
        let s = atmosphere_lut_sky_view_data();
        assert!(!t.is_null() && !s.is_null());
        assert!(
            core::slice::from_raw_parts(t, 256 * 64 * 4)
                .iter()
                .all(|&f| f == 0.0)
        );
        assert!(
            core::slice::from_raw_parts(s, 192 * 108 * 4)
                .iter()
                .all(|&f| f == 0.0)
        );

        atmosphere_lut_generate_transmittance();
        assert_eq!(atmosphere_lut_version(), 2);
        atmosphere_lut_init();
        assert_eq!(atmosphere_lut_version(), 1);
        assert!(
            core::slice::from_raw_parts(atmosphere_lut_transmittance_data(), 256 * 64 * 4)
                .iter()
                .all(|&f| f == 0.0)
        );

        atmosphere_lut_shutdown();
        assert_eq!(atmosphere_lut_version(), 0);
        assert_eq!(atmosphere_lut_memory_bytes(), 0);
        assert!(atmosphere_lut_transmittance_data().is_null());
        atmosphere_lut_shutdown();
        assert_eq!(atmosphere_lut_version(), 0);
    }
}

#[test]
fn transmittance_branches_and_arguments() {
    let _g = serial();
    let mut rgba = [9.0f32; 4];
    // SAFETY: serialised; valid output buffer.
    unsafe {
        atmosphere_lut_init();
        take_calls();

        // u = 0: mu = -1, into the ground.
        atmosphere_lut_sample_transmittance(0.0, 0.5, rgba.as_mut_ptr());
        assert_eq!(rgba, [0.0, 0.0, 0.0, 1.0]);
        let calls = take_calls();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0], ("tdecode", vec![0.0, 0.5, 6360.0, 100.0]));
        // origin (0, 6410, 0, pad 0), dir (sqrt(1 - 1), -1, 0, pad 0).
        assert_eq!(
            calls[1],
            (
                "dist",
                vec![0.0, 6410.0, 0.0, 0.0, 0.0, -1.0, 0.0, 0.0, 6360.0, 100.0]
            )
        );

        // v = 1 (clamped from 3): at the top, distance 0, fully transparent.
        atmosphere_lut_sample_transmittance(1.0, 3.0, rgba.as_mut_ptr());
        assert_eq!(rgba, [1.0, 1.0, 1.0, 1.0]);
        let calls = take_calls();
        assert_eq!(calls[0].1[..2], [1.0, 1.0]);
        assert_eq!(calls.len(), 2);

        // Middle: optical depth with 40 samples and the stored coefficients.
        atmosphere_lut_sample_transmittance(0.75, -2.0, rgba.as_mut_ptr());
        let calls = take_calls();
        assert_eq!(calls[0].1[..2], [0.75, 0.0]);
        let sin_mu = (1.0f32 - 0.5 * 0.5).sqrt();
        assert_eq!(
            calls[2],
            (
                "optical",
                vec![
                    0.0, 6360.0, 0.0, sin_mu, 0.5, 0.0, 10.0, 6360.0, 100.0, 1.0, 2.0, 3.0, 4.0,
                    5.0, 6.0, 7.0, 8.0, 1.2, 25.0, 40.0
                ]
            )
        );
        assert_eq!(calls[3], ("trans", vec![10.0, 4.0, 40.0]));
        assert_eq!(rgba, [5.0, 4.25, 39.0, 1.0]);

        // NaN passes the clamp untouched.
        atmosphere_lut_sample_transmittance(f32::NAN, 0.25, rgba.as_mut_ptr());
        let calls = take_calls();
        assert!(calls[0].1[0].is_nan());
    }
}

#[test]
fn sky_view_branches_and_arguments() {
    let _g = serial();
    let mut rgba = [9.0f32; 4];
    let (phi, theta) = (0.7f32, 1.1f32);
    // SAFETY: serialised; valid output buffer.
    unsafe {
        atmosphere_lut_init();
        take_calls();

        // v = 1: looking straight down, ground.
        atmosphere_lut_sample_sky_view(0.3, 1.0, phi, theta, rgba.as_mut_ptr());
        assert_eq!(rgba, [0.0, 0.0, 0.0, 1.0]);
        let calls = take_calls();
        assert_eq!(calls.len(), 2);
        let vh = (6360.0f64 + f64::from(0.002f32)) as f32;
        assert_eq!(
            calls[0],
            (
                "skydecode",
                vec![0.3, 1.0, vh, 6360.0, 100.0, 0.0, 1.0, 0.0]
            )
        );

        atmosphere_lut_sample_sky_view(2.0, 0.0, phi, theta, rgba.as_mut_ptr());
        let calls = take_calls();
        assert_eq!(calls[0].1[..2], [1.0, 0.0]);
        let sun = [
            c_sin(theta) * c_cos(phi),
            c_cos(theta),
            c_sin(theta) * c_sin(phi),
        ];
        let mut want = vec![0.0, vh, 0.0, 1.0, 1.0, 0.0];
        want.extend(sun);
        want.extend([10.0 + vh - 6360.0, 6360.0, 100.0, 4.0, 1.2, 32.0]);
        assert_eq!(calls[2], ("combined", want));
        assert_eq!(rgba, [sun[0], sun[1], sun[2], 1.0]);
    }
}

fn c_sin(x: f32) -> f32 {
    // SAFETY: plain libm call.
    unsafe { super::c::sinf(x) }
}

fn c_cos(x: f32) -> f32 {
    // SAFETY: plain libm call.
    unsafe { super::c::cosf(x) }
}

#[test]
fn generate_fills_every_texel_in_order() {
    let _g = serial();
    // SAFETY: serialised; the tables hold the sizes the header gives.
    unsafe {
        atmosphere_lut_init();
        take_calls();
        atmosphere_lut_generate_transmittance();
        assert_eq!(atmosphere_lut_version(), 2);
        let calls = take_calls();
        let decodes: Vec<_> = calls.iter().filter(|c| c.0 == "tdecode").collect();
        assert_eq!(decodes.len(), 256 * 64);
        // Row-major: x fastest; u = x / 255, v = y / 63.
        assert_eq!(decodes[1].1[..2], [1.0 / 255.0, 0.0]);
        assert_eq!(decodes[256].1[..2], [0.0, 1.0 / 63.0]);
        let t = core::slice::from_raw_parts(atmosphere_lut_transmittance_data(), 256 * 64 * 4);
        for (i, px) in t.chunks(4).enumerate() {
            let (x, y) = ((i % 256) as f32, (i / 256) as f32);
            let mut want = [0.0f32; 4];
            atmosphere_lut_sample_transmittance(x / 255.0, y / 63.0, want.as_mut_ptr());
            assert_eq!(px, want, "texel {i}");
        }
        take_calls();

        atmosphere_lut_generate_sky_view(0.4, 0.9);
        assert_eq!(atmosphere_lut_version(), 3);
        let n = take_calls().iter().filter(|c| c.0 == "skydecode").count();
        assert_eq!(n, 192 * 108);
        let s = core::slice::from_raw_parts(atmosphere_lut_sky_view_data(), 192 * 108 * 4);
        for (i, px) in s.chunks(4).enumerate() {
            let (x, y) = ((i % 192) as f32, (i / 192) as f32);
            let mut want = [0.0f32; 4];
            atmosphere_lut_sample_sky_view(x / 191.0, y / 107.0, 0.4, 0.9, want.as_mut_ptr());
            assert_eq!(px, want, "texel {i}");
        }
        atmosphere_lut_shutdown();
    }
}

#[test]
fn view_height_is_the_double_sum() {
    assert_eq!(
        super::lut::VIEW_HEIGHT.to_bits(),
        ((6360.0f64 + 0.002f32 as f64) as f32).to_bits()
    );
    assert_eq!(super::lut::VIEW_HEIGHT, 6360.002);
}
