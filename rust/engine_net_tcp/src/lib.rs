//! TCP sockets (`src/engine/network/transport/tcp_socket.c`), ported to Rust.
//!
//! This is its own crate because it calls back into C (the logger), so
//! binaries that link `engine_rs` for other modules don't pick up that
//! undefined symbol.
//!
//! Unix only. The C file has a Winsock branch, but nothing in the engine
//! builds its network code on Windows (`network_impl.c` includes
//! `<arpa/inet.h>` unconditionally), so on Windows this crate is empty.

#![allow(
    clippy::missing_safety_doc,
    reason = "every export mirrors a C function; the C header is the contract"
)]

#[cfg(unix)]
mod c;
#[cfg(unix)]
pub mod tcp;

/// The logger, stubbed for `cargo test` the way the C test stubs it.
#[cfg(all(test, unix))]
mod test_stubs {
    use core::ffi::{c_char, c_int};
    use std::sync::{Mutex, MutexGuard, PoisonError};

    /// Error-level log lines seen so far.
    pub(crate) static ERROR_LOGS: Mutex<u32> = Mutex::new(0);
    /// Serialises tests that use the process-wide socket reference count.
    pub(crate) static SERIAL: Mutex<()> = Mutex::new(());

    pub(crate) fn serial() -> MutexGuard<'static, ()> {
        SERIAL.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn error_logs() -> u32 {
        *ERROR_LOGS.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Non-variadic stand-in: the tests only count error lines.
    #[unsafe(no_mangle)]
    extern "C" fn unified_logger_log(
        level: c_int,
        _category: c_int,
        _file: *const c_char,
        _line: c_int,
        _function: *const c_char,
        _format: *const c_char,
    ) {
        if level == 4 {
            *ERROR_LOGS.lock().unwrap_or_else(PoisonError::into_inner) += 1;
        }
    }
}
