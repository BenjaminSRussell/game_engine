//! Property replication (`src/engine/network/replication/net_replication.c`),
//! ported to Rust: replicated objects and their typed properties, per-client
//! relevancy, and the server tick that packs changed properties into one
//! packet per client and advances the shared delta baseline.
//!
//! This is its own crate because it calls back into C (the logger), so
//! binaries that link `engine_rs` for other modules don't pick up that
//! undefined symbol.

#![allow(
    clippy::missing_safety_doc,
    reason = "every export mirrors a C function; the C header is the contract"
)]

mod c;
pub mod replication;

/// The logger, stubbed for `cargo test` the way the C test stubs it.
#[cfg(test)]
mod test_stubs {
    use core::ffi::{c_char, c_int};
    use std::sync::{Mutex, MutexGuard, PoisonError};

    /// Log lines seen so far, by level (index 0..=4).
    pub(crate) static LOGS: Mutex<[u32; 5]> = Mutex::new([0; 5]);
    /// Serialises tests (the logger counts are process-wide).
    pub(crate) static SERIAL: Mutex<()> = Mutex::new(());

    pub(crate) fn serial() -> MutexGuard<'static, ()> {
        SERIAL.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn logs(level: usize) -> u32 {
        LOGS.lock().unwrap_or_else(PoisonError::into_inner)[level]
    }

    /// Non-variadic stand-in: the tests only count lines per level.
    #[unsafe(no_mangle)]
    extern "C" fn unified_logger_log(
        level: c_int,
        _category: c_int,
        _file: *const c_char,
        _line: c_int,
        _function: *const c_char,
        _format: *const c_char,
    ) {
        if let Ok(i) = usize::try_from(level) {
            if i < 5 {
                LOGS.lock().unwrap_or_else(PoisonError::into_inner)[i] += 1;
            }
        }
    }
}
