//! The high-level network manager (`src/engine/network/network_manager.c`),
//! ported to Rust: one process-wide server or client over a UDP socket,
//! with a CONNECT / AUTH_RESPONSE handshake, per-address slot caps,
//! heartbeats and timeouts, fragmentation of large payloads, compression,
//! failover to backup servers, and hand-off of RPC and replication packets.
//!
//! It exports the `network/network_manager.h` API under the C names. The
//! RPC system (`engine_net_rpc`) and snapshot replication
//! (`engine_net_snapshots`) call back into these exports.
//!
//! `src/engine/network/multiplayer/network_impl.c` defined the same
//! functions a second time (an older raw-socket implementation with its own
//! wire format and no `network_server_get_clients`); it is not ported, and
//! both C files are now left out of the Engine library.
//!
//! Unix only, like the C file (it includes `<arpa/inet.h>`
//! unconditionally). On Windows this crate is empty.

#![allow(
    clippy::missing_safety_doc,
    reason = "every export mirrors a C function; the C header is the contract"
)]

#[cfg(unix)]
mod c;
#[cfg(unix)]
pub mod manager;

/// The logger, stubbed for `cargo test`: lines are recorded by level with
/// their format string, so the tests can check what was logged.
#[cfg(all(test, unix))]
mod test_stubs {
    use core::ffi::{CStr, c_char, c_int};
    use std::sync::{Mutex, MutexGuard, PoisonError};

    /// Every logged line: (level, format string).
    pub(crate) static LOGS: Mutex<Vec<(c_int, String)>> = Mutex::new(Vec::new());
    /// Serialises tests (the manager is process-wide).
    static SERIAL: Mutex<()> = Mutex::new(());

    pub(crate) fn serial() -> MutexGuard<'static, ()> {
        SERIAL.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn logs() -> MutexGuard<'static, Vec<(c_int, String)>> {
        LOGS.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Reads only the fixed arguments, so declaring it without the variadic
    /// tail is fine.
    #[unsafe(no_mangle)]
    extern "C" fn unified_logger_log(
        level: c_int,
        _category: c_int,
        _file: *const c_char,
        _line: c_int,
        _function: *const c_char,
        format: *const c_char,
    ) {
        let text = if format.is_null() {
            String::new()
        } else {
            // SAFETY: every caller passes a NUL-terminated format string.
            unsafe { CStr::from_ptr(format) }
                .to_string_lossy()
                .into_owned()
        };
        logs().push((level, text));
    }
}
