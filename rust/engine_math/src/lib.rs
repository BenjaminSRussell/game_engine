//! Vector, matrix and quaternion math for the engine.
//!
//! Rust port of the C sources under `src/engine/math/linear_algebra`:
//! `mat4_core.c`, `mat4_transform.c`, `mat4_projection.c`,
//! `vec3_geometry.c` and `quat_core.c`.
//!
//! Every function keeps the C code's operation order, so with the same
//! inputs it returns the same bits as the C version (built without
//! floating-point contraction). `tests/parity/math_parity_test.c` checks
//! this. The C engine calls these functions through [`ffi`].

pub mod ffi;
mod mat4;
mod quat;
mod vec3;

pub use mat4::Mat4;
pub use quat::Quat;
pub use vec3::{Vec3, Vec4};

/// `EPSILON` from `src/engine/include/common.h`.
pub const EPSILON: f32 = 0.000_001;

/// `sin(x)` that the optimizer cannot merge with a `cos(x)` of the same
/// argument. LLVM otherwise turns the pair into one `sincos` call, which on
/// Apple platforms (`__sincosf_stret`) can round `sin` differently by one
/// ulp from the separate `sinf` the C code calls.
#[inline]
pub(crate) fn separate_sin(x: f32) -> f32 {
    std::hint::black_box(x).sin()
}
