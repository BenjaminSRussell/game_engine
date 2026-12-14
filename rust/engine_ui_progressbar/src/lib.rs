//! The progress bar widget from `src/engine/ui/widgets/progressbar.c`,
//! ported to Rust. Every export keeps its C name and ABI
//! (`src/engine/ui/widgets/progressbar.h`). The widget base (`widget.c`),
//! the memory allocator and the logger stay in C and are called through
//! [`c`].

#![allow(
    clippy::missing_safety_doc,
    reason = "every export mirrors a C function; the C header is the contract"
)]

pub(crate) mod c;
pub mod progressbar;
pub mod widget;

pub use progressbar::*;
pub use widget::{BoxEdges, CVec2, Widget};

#[cfg(test)]
mod stubs;
#[cfg(test)]
mod tests;
