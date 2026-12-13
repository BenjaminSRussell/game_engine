//! The save slots (`src/engine/gameplay/save_system.c`), ported to Rust. Every
//! exported function keeps its C name and ABI. Save files keep the C byte
//! format: a 28-byte header of native-endian words followed by the payload.
//!
//! The clock is injectable through `save_set_clock`. The default is
//! `time(NULL)`, as in C.
//!
//! The crate calls back into C for the unified logger. The logger is stubbed
//! for `cargo test`.

#![allow(
    clippy::missing_safety_doc,
    reason = "every export mirrors a C function; the C header is the contract"
)]

mod c;
mod save;
pub use save::*;

/// The logger, for `cargo test`.
#[cfg(test)]
mod golden_tests;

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
