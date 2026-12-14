//! Shadow-cascade map resolution, texel density and quality presets from
//! `src/engine/lighting/cascades/cascade_resolution.c`, ported to Rust. Every
//! export keeps its C name and ABI (`cascade_resolution.h`).
//!
//! Behaviour matches C exactly, quirks included:
//! - `cascade_calculate_resolution` rounds the request up with `ceilf`
//!   (called through the C library, as in C), converts it to `uint32_t`,
//!   rounds to the next power of two with the engine's
//!   `next_power_of_two` (`core/utils.h`), then clamps to 256..=8192. That
//!   helper wraps: a request above 2^31 pixels becomes 0 and so clamps to
//!   the minimum, 256, not the maximum.
//! - A request outside `uint32_t` (negative, NaN, infinite, 2^32 and above)
//!   is undefined behaviour in C; [`float_to_u32`] reproduces what the
//!   compiled C does on each target (see there).
//! - `cascade_calculate_texel_density` returns 0 for a size `<= 0.001`; a NaN
//!   size fails that test and divides, as in C.
//! - `cascade_apply_quality_preset` gives every cascade the same resolution;
//!   an unknown preset keeps the 1024 default.
//!
//! Deliberate difference: none in behaviour. A NULL `out_resolutions` returns
//! early, as in C.

#![allow(
    clippy::missing_safety_doc,
    reason = "every export mirrors a C function; the C header is the contract"
)]

use core::ffi::c_int;

#[cfg(test)]
mod tests;

unsafe extern "C" {
    /// The C library `ceilf`, so results are bit for bit those of C.
    fn ceilf(x: f32) -> f32;
}

/// `cascade_quality_preset_t`: a C enum, passed as `int`.
pub type CascadeQualityPreset = c_int;
/// `CASCADE_QUALITY_LOW`: 512 per cascade.
pub const CASCADE_QUALITY_LOW: CascadeQualityPreset = 0;
/// `CASCADE_QUALITY_MEDIUM`: 1024 per cascade.
pub const CASCADE_QUALITY_MEDIUM: CascadeQualityPreset = 1;
/// `CASCADE_QUALITY_HIGH`: 2048 per cascade.
pub const CASCADE_QUALITY_HIGH: CascadeQualityPreset = 2;
/// `CASCADE_QUALITY_ULTRA`: 4096 per cascade.
pub const CASCADE_QUALITY_ULTRA: CascadeQualityPreset = 3;

/// `MIN_CASCADE_RESOLUTION`.
pub const MIN_CASCADE_RESOLUTION: u32 = 256;
/// `MAX_CASCADE_RESOLUTION`.
pub const MAX_CASCADE_RESOLUTION: u32 = 8192;

/// `next_power_of_two` from `src/engine/include/core/utils.h`, wrapping
/// arithmetic included: 0 gives 0 and anything above 2^31 gives 0.
#[must_use]
pub const fn next_power_of_two(v: u32) -> u32 {
    let mut v = v.wrapping_sub(1);
    v |= v >> 1;
    v |= v >> 2;
    v |= v >> 4;
    v |= v >> 8;
    v |= v >> 16;
    v.wrapping_add(1)
}

/// The C cast `(uint32_t)x`, as the compiled C does it on each target.
///
/// In range (`-1 < x < 2^32`) it truncates toward zero on every target.
/// Outside that range C leaves the result undefined, and the compilers do:
/// - aarch64 (`fcvtzu`): saturate to 0..=`u32::MAX`, NaN to 0; Rust's `as`
///   does exactly this.
/// - x86 / x86_64 (`cvttss2si` into a 64-bit register, low 32 bits kept):
///   truncate to `i64`, any value outside `i64` (and NaN) becomes
///   `i64::MIN`, then the low 32 bits.
#[must_use]
pub fn float_to_u32(x: f32) -> u32 {
    #[cfg(target_arch = "aarch64")]
    {
        x as u32
    }
    #[cfg(not(target_arch = "aarch64"))]
    {
        // 2^63 is exact in f32; NaN fails both comparisons.
        const LIMIT: f32 = 9_223_372_036_854_775_808.0;
        let wide = if (-LIMIT..LIMIT).contains(&x) {
            x as i64
        } else {
            i64::MIN
        };
        wide as u32
    }
}

/// `cascade_calculate_resolution`: the power-of-two map size for a cascade
/// whose frustum diagonal is `frustum_diagonal_size` world units, at
/// `texel_density_target` pixels per unit, clamped to 256..=8192. A density
/// `<= 0` returns 1024.
#[unsafe(no_mangle)]
pub extern "C" fn cascade_calculate_resolution(
    frustum_diagonal_size: f32,
    texel_density_target: f32,
) -> u32 {
    if texel_density_target <= 0.0 {
        return 1024;
    }
    let required_pixels = frustum_diagonal_size * texel_density_target;
    // SAFETY: ceilf is a pure C library function.
    let resolution = float_to_u32(unsafe { ceilf(required_pixels) });
    let resolution = next_power_of_two(resolution);
    // C: `if (< MIN) MIN; if (> MAX) MAX;` -- the same as a clamp, as MIN < MAX.
    resolution.clamp(MIN_CASCADE_RESOLUTION, MAX_CASCADE_RESOLUTION)
}

/// `cascade_calculate_texel_density`: pixels per world unit for a map of
/// `resolution` covering `world_diagonal_size`; 0 for a size `<= 0.001`.
#[unsafe(no_mangle)]
pub extern "C" fn cascade_calculate_texel_density(
    resolution: u32,
    world_diagonal_size: f32,
) -> f32 {
    if world_diagonal_size <= 0.001 {
        return 0.0;
    }
    resolution as f32 / world_diagonal_size
}

/// `cascade_apply_quality_preset`: writes the preset's resolution into the
/// first `count` entries of `out_resolutions`. Does nothing for NULL or a
/// zero count.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cascade_apply_quality_preset(
    preset: CascadeQualityPreset,
    out_resolutions: *mut u32,
    count: u32,
) {
    if out_resolutions.is_null() || count == 0 {
        return;
    }
    let base_res: u32 = match preset {
        CASCADE_QUALITY_LOW => 512,
        CASCADE_QUALITY_MEDIUM => 1024,
        CASCADE_QUALITY_HIGH => 2048,
        CASCADE_QUALITY_ULTRA => 4096,
        _ => 1024,
    };
    for i in 0..count as usize {
        // SAFETY: the caller passes room for `count` entries, as in C.
        unsafe { out_resolutions.add(i).write(base_res) };
    }
}
