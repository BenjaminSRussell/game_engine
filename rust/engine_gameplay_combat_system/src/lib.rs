//! Combat system glue (`src/engine/gameplay/combat_system_impl.c`), ported to
//! Rust. Every exported function keeps its C name and ABI. The hitbox,
//! projectile, damage and status subsystems are the Rust ports they call into.
//!
//! The crate calls the C unified logger, which is stubbed for `cargo test`.

#![allow(
    clippy::missing_safety_doc,
    reason = "every export mirrors a C function; the C header is the contract"
)]
#![allow(
    improper_ctypes_definitions,
    reason = "Vec3 carries the C union's SIMD member so it is passed by value as C passes it; rustc calls that member not FFI-safe"
)]

mod c;
pub mod combat_system;
#[cfg(test)]
mod golden_tests;
#[cfg(test)]
mod tests;

/// The logger, for `cargo test`. The dependency crates use the same symbol.
#[cfg(test)]
mod test_stubs {
    use core::ffi::{c_char, c_int};
    use std::sync::{Mutex, MutexGuard, PoisonError};

    /// Serialises tests: the combat subsystems' state is process-wide.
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
