//! The constraint-based UI layout system
//! (`src/engine/ui/layout/constraint_layout.c`), ported to Rust. Every
//! exported function keeps its C name and ABI, and the public types are
//! `#[repr(C)]` mirrors of `constraint_layout.h`.
//!
//! The module is self-contained: it calls only the C allocator and `printf`
//! (through `libc`, so allocations stay interchangeable with C and the
//! debug output goes to the same C stdout).
//!
//! The C quirks are kept, among them: the element's `var_*` fields are value
//! copies of the layouter's variables, so the solver never updates what
//! `constraint_element_get_layout` reads; every solve appends four more
//! root constraints; inequalities only affect convergence; the layout cache
//! is never filled; and `constraint_layouter_destroy` leaks the elements'
//! derived constraints and names.
//!
//! # Intentional divergence from C
//!
//! Where C `assert`s a pointer argument (and dereferences it when asserts are
//! compiled out), the port returns early with NULL, `false` or nothing. A
//! NULL entry in `constraint_add_linear`'s variable array is skipped. An
//! allocation failure aborts instead of writing through NULL.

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
