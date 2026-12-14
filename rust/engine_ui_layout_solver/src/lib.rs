//! The unified UI layout solver (`src/engine/ui/layout/layout_solver.c`),
//! ported to Rust. Every exported function keeps its C name and ABI, and the
//! solver and element types are `#[repr(C)]` mirrors of the C headers.
//!
//! The solver itself only orchestrates: the flexbox and grid layouts, the
//! invalidation system, the clock and the logger are still C, and the crate
//! calls them by their C names (see `c.rs`), so it links against the C objects
//! of the Engine library. For `cargo test` they are replaced by recording
//! stubs in `tests.rs`.
//!
//! # Intentional divergence from C
//!
//! C reads `child->layout.size` before checking the child for NULL, so a NULL
//! entry in an element's children array crashes. The port skips such entries.
//! Everything else, including the order of the calls into C and the float
//! arithmetic of the time statistic, matches C.

#![allow(
    clippy::missing_safety_doc,
    reason = "every export mirrors a C function; the C header is the contract"
)]

mod c;
pub mod solver;
pub mod types;

pub use solver::*;
pub use types::*;

#[cfg(test)]
mod tests;
