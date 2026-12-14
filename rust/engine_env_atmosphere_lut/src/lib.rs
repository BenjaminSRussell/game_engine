//! The CPU atmosphere lookup tables from
//! `src/engine/environment/atmosphere/sky/atmosphere_lut.c`, ported to Rust.
//! Every export keeps its C name and ABI (`atmosphere_lut.h`). The scattering
//! physics and the LUT parameterization stay in C and are called through
//! `c`, with the same arguments in the same order, so the tables match the C
//! ones bit for bit.
//!
//! Off Apple only. On Apple `simd_float3` / `simd_float2` are Apple's
//! `<simd/simd.h>` vector types, which are passed in vector registers, not
//! the engine's `vec3` union this crate mirrors. Until that ABI is proven on
//! a Mac, the crate exports nothing there and Apple builds keep the C file.
//!
//! There are no deliberate behaviour differences from C. C reads
//! `ground_hit`, `height` and `mu` only after the C helpers have written
//! them; the port starts them at `false` / `0.0`, which is never observed.

#![allow(
    clippy::missing_safety_doc,
    reason = "every export mirrors a C function; the C header is the contract"
)]
#![allow(
    improper_ctypes,
    improper_ctypes_definitions,
    reason = "simd_float3 carries a float32x4_t / __m128 member, which rustc calls \
              FFI-unsafe, but it mirrors the C union exactly; that is what fixes \
              the calling convention"
)]

#[cfg(not(target_vendor = "apple"))]
mod c;
#[cfg(not(target_vendor = "apple"))]
mod lut;
#[cfg(all(test, not(target_vendor = "apple")))]
mod tests;

#[cfg(not(target_vendor = "apple"))]
pub use c::{
    AtmosphereDensityProfile, AtmosphereLayerParams, ScatteringCoefficients, SimdFloat2, SimdFloat3,
};
#[cfg(not(target_vendor = "apple"))]
pub use lut::{SKYVIEW_HEIGHT, SKYVIEW_WIDTH, TRANSMITTANCE_HEIGHT, TRANSMITTANCE_WIDTH};
