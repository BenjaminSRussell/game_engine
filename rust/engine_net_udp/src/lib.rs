//! UDP transport sockets (`src/engine/network/transport/udp_socket.c`),
//! ported to Rust: IPv4 datagram sockets with a default remote address,
//! "host:port" address parsing and formatting, statistics and the
//! `network_initialize` flag.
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
pub mod udp;

/// The logger, stubbed for `cargo test` the way the C tests stub it.
#[cfg(all(test, unix))]
mod test_stubs {
    use core::ffi::{c_char, c_int};
    use std::sync::{Mutex, MutexGuard, PoisonError};

    /// Log lines seen so far, by level (index 0..=4).
    pub(crate) static LOGS: Mutex<[u32; 5]> = Mutex::new([0; 5]);
    /// Serialises tests (the counts are process-wide).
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
