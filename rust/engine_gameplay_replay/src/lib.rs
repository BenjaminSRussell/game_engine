//! Replay recording, playback and the replay file
//! (`src/engine/gameplay/replay_system.c`), ported to Rust. Every exported
//! function keeps its C name and ABI.
//!
//! The crate calls back into C for the unified logger. The logger is stubbed
//! for `cargo test`.

#![allow(
    clippy::missing_safety_doc,
    reason = "every export mirrors a C function; the C source is the contract"
)]

mod c;
mod replay;
pub use replay::*;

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
