//! The two-pass (measure, then arrange) UI layout engine
//! (`src/engine/ui/core/ui_layout_engine.c`), ported to Rust. Every exported
//! function keeps its C name and ABI, and the public types are `#[repr(C)]`
//! mirrors of `ui_layout_engine.h`.
//!
//! The module is self-contained: it calls only the C allocator, `printf` and
//! `clock` (through C, so allocations stay interchangeable with C, the debug
//! output goes to the same C stdout, and profiling reads the same clock).
//!
//! The C quirks are kept, among them: `ui_apply_box_sizing` is the identity;
//! `ui_element_arrange_children` only recurses into a child when the element
//! has a grandparent, and then through a zeroed throwaway engine (so those
//! passes are not counted on the real engine); nothing sets `engine->root`,
//! so the engine-level invalidation and cache clearing only act on a root the
//! caller stored; `ui_layout_element_add_child` does not detach the child
//! from a previous parent; and a breakpoint that matches no range leaves the
//! active index unchanged.
//!
//! # Intentional divergence from C
//!
//! An allocation failure in element creation or in growing an array aborts
//! instead of writing through NULL. The engine's breakpoint array keeps the
//! C behaviour (left NULL if `malloc` fails).

#![allow(
    clippy::missing_safety_doc,
    reason = "every export mirrors a C function; the C header is the contract"
)]

pub mod layout;
pub mod types;

pub use layout::*;
pub use types::*;

#[cfg(test)]
mod tests;
