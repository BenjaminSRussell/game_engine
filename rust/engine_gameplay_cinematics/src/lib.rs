//! Cinematic sequences, actors, triggers and actions
//! (`src/engine/gameplay/cinematics.c`), ported to Rust. Every exported
//! function keeps its C name and ABI.
//!
//! The crate calls back into C for the unified logger. The logger is stubbed
//! for `cargo test`.
//!
//! # Intentional divergence from C
//!
//! In C, `cinematic_update_actor`, `cinematic_check_trigger` and
//! `cinematic_execute_action` dereference the playing sequence without a NULL
//! check, so calling them with no sequence playing is undefined behaviour (a
//! segfault). The port returns without changing its arguments in that case.
//! The golden tests do not call them with no sequence playing; the
//! `no_sequence_playing_is_a_noop` test pins the port's behaviour.

#![allow(
    clippy::missing_safety_doc,
    reason = "every export mirrors a C function; the C source is the contract"
)]

mod c;
mod cinematics;
pub use cinematics::*;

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
