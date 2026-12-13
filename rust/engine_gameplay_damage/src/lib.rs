//! Damage events, resistances and the damage queue
//! (`src/engine/gameplay/combat/damage_system.c`), ported to Rust. Every
//! exported function keeps its C name and ABI, and the structs are `#[repr(C)]`
//! with the C field order, so the C engine can keep calling them.
//!
//! The crate calls back into C for the unified logger. The logger is stubbed
//! for `cargo test`; the ECS calls go to `engine_ecs`.

#![allow(
    clippy::missing_safety_doc,
    reason = "every export mirrors a C function; the C header is the contract"
)]

mod c;
pub mod damage;
#[cfg(test)]
mod golden_tests;
#[cfg(test)]
mod tests;

/// The logger, stubbed for `cargo test`.
#[cfg(test)]
mod test_stubs {
    use core::ffi::{c_char, c_int};
    use std::sync::{Mutex, MutexGuard, PoisonError};

    /// Serialises tests: the damage queue is process-wide.
    static SERIAL: Mutex<()> = Mutex::new(());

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
}
