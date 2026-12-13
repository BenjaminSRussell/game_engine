//! The item containers and inventory components
//! (`src/engine/gameplay/inventory_system.c`), ported to Rust. Every exported
//! function keeps its C name and ABI, and the structs are `#[repr(C)]` with the
//! C field order, so the C engine can keep using them. Container storage is
//! allocated with the C allocator, as in C.
//!
//! Item stacks and the item database come from `engine_gameplay_item`. The
//! crate calls back into C for the unified logger. The logger is stubbed for
//! `cargo test`.

#![allow(
    clippy::missing_safety_doc,
    reason = "every export mirrors a C function; the C header is the contract"
)]

mod c;
mod container;
pub use container::*;
#[cfg(test)]
mod golden_tests;
#[cfg(test)]
mod tests;

/// The logger, for `cargo test`.
#[cfg(test)]
mod test_stubs {
    use core::ffi::{c_char, c_int};

    /// Non-variadic stand-in: the logged text is not checked by unit tests.
    #[unsafe(no_mangle)]
    extern "C" fn unified_logger_log(
        _level: c_int,
        _category: c_int,
        _file: *const c_char,
        _line: c_int,
        _function: *const c_char,
        _format: *const c_char,
    ) {
    }
}
