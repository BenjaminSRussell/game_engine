//! The mass entity system from `src/engine/ecs/mass_system.c`, ported to
//! Rust: a fixed-capacity, structure-of-arrays crowd of agents that seek a
//! target point. Every export keeps its C name and ABI
//! (`src/engine/include/ecs/mass_system.h`).
//!
//! It is self-contained: it does not use the ECS world or the mass command
//! buffer, only the math module (`quat_look_rotation`, from `engine_math`).

#![allow(
    clippy::missing_safety_doc,
    reason = "every export mirrors a C function; the C header is the contract"
)]

pub mod mass_system;
#[cfg(test)]
mod tests;

pub use mass_system::*;
