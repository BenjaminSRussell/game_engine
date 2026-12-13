//! The array and error helpers from `src/engine/core/utils.c`, ported to
//! Rust: `array_shuffle`, `array_bsearch` and `error_code_to_string`. Every
//! export keeps its C name and ABI. The clock and stopwatch functions stay in
//! C (`src/engine/core/clock.c`): several tests stub the engine clock in C, and
//! a second definition in `libengine_rs` would clash with those stubs.

#![allow(
    clippy::missing_safety_doc,
    reason = "every export mirrors a C function; the C header is the contract"
)]

#[cfg(test)]
mod tests;
pub mod utils;
