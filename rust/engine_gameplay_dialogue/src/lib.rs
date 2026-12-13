//! The dialogue trees and the conversation session
//! (`src/engine/gameplay/dialogue_system.c`), ported to Rust. Every exported
//! function keeps its C name and ABI.
//!
//! The C version kept 512 trees of 512 nodes inline in a static table, about
//! 300 MB. Here the tree table is a heap `Vec` allocated at init, and each
//! tree's nodes are a `Vec` reserved to the same 512 on creation. The limits
//! and the error paths are the same as in C.
//!
//! The crate calls back into C for the unified logger. The logger is stubbed
//! for `cargo test`.

#![allow(
    clippy::missing_safety_doc,
    reason = "every export mirrors a C function; the C header is the contract"
)]

mod c;
mod dialogue;
#[cfg(test)]
mod golden_tests;
pub use dialogue::*;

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
