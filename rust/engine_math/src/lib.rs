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
