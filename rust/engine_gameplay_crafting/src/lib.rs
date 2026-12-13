//! Crafting recipes, stations and the crafting grid
//! (`src/engine/gameplay/crafting_system.c`), ported to Rust. Every exported
//! function keeps its C name and ABI, so the C engine can keep calling them.
//!
//! The crate calls back into C for the unified logger, `rand` and the engine
//! clock. The logger and the clock are stubbed for `cargo test`.

#![allow(
    clippy::missing_safety_doc,
    reason = "every export mirrors a C function; the C header is the contract"
)]

mod c;
pub mod crafting;
#[cfg(test)]
mod golden_tests;
#[cfg(test)]
mod tests;

/// The logger, the clock and the database lock, for `cargo test`.
#[cfg(test)]
mod test_stubs {
    use core::ffi::{c_char, c_int};
    use core::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Mutex, MutexGuard, PoisonError};

    /// Serialises tests: the crafting table is process-wide.
    static SERIAL: Mutex<()> = Mutex::new(());

    /// The clock the tests control.
    pub(crate) static NOW_MS: AtomicU64 = AtomicU64::new(0);

    pub(crate) fn serial() -> MutexGuard<'static, ()> {
        SERIAL.lock().unwrap_or_else(PoisonError::into_inner)
    }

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

    /// The engine clock, as the tests set it.
    #[unsafe(no_mangle)]
    extern "C" fn get_current_time_ms() -> u64 {
        NOW_MS.load(Ordering::SeqCst)
    }
}
