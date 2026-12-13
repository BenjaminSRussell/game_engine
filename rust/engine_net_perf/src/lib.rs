//! The server performance tracker
//! (`src/engine/network/server_performance_tracker.c`), ported to Rust:
//! platform CPU and memory sampling, load and health evaluation, threshold
//! alerts with recovery callbacks, a ring of past samples, averages, the
//! printed reports and the CSV export.
//!
//! This is its own crate because it calls back into C (the logger and the
//! engine clock), so binaries that link `engine_rs` for other modules don't
//! pick up those undefined symbols.

#![allow(
    clippy::missing_safety_doc,
    reason = "every export mirrors a C function; the C header is the contract"
)]

mod c;
mod cfmt;
pub mod tracker;

/// The logger and the engine clock, stubbed for `cargo test` the way the C
/// test stubs them.
#[cfg(test)]
mod test_stubs {
    use core::ffi::{c_char, c_int};
    use core::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Mutex, MutexGuard, PoisonError};

    /// Log lines seen so far, by level (index 0..=4).
    pub(crate) static LOGS: Mutex<[u32; 5]> = Mutex::new([0; 5]);
    /// Serialises tests (the counts and the clock are process-wide).
    pub(crate) static SERIAL: Mutex<()> = Mutex::new(());
    /// What `get_current_time_ms` returns.
    pub(crate) static NOW_MS: AtomicU64 = AtomicU64::new(1000);

    pub(crate) fn serial() -> MutexGuard<'static, ()> {
        SERIAL.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn logs(level: usize) -> u32 {
        LOGS.lock().unwrap_or_else(PoisonError::into_inner)[level]
    }

    pub(crate) fn set_now(ms: u64) {
        NOW_MS.store(ms, Ordering::Relaxed);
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

    #[unsafe(no_mangle)]
    extern "C" fn get_current_time_ms() -> u64 {
        NOW_MS.load(Ordering::Relaxed)
    }
}
