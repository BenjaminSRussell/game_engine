//! Packet serialization (`src/engine/network/packet.c`) and the RPC system
//! (`src/engine/network/rpc_system.c`), ported to Rust.
//!
//! This is its own crate because the RPC code calls back into C: the logger
//! and the network manager's send functions. Keeping it apart means
//! binaries that link `engine_rs` for other modules don't pick up those
//! undefined symbols.

#![allow(
    clippy::missing_safety_doc,
    reason = "every export mirrors a C function; the C header is the contract"
)]

mod c;
pub mod packet;
pub mod rpc;

/// The C functions the crate calls, stubbed for `cargo test` the way the C
/// tests stub them: sends are recorded, log errors are counted.
#[cfg(test)]
mod test_stubs {
    use core::ffi::{c_char, c_int, c_void};
    use std::sync::{Mutex, MutexGuard, PoisonError};

    /// One recorded send: (client id or `u32::MAX` for client/broadcast, type, bytes).
    pub(crate) type Sent = (u32, c_int, Vec<u8>);

    pub(crate) struct Net {
        pub(crate) sends: Vec<Sent>,
        pub(crate) error_logs: u32,
    }

    pub(crate) static NET: Mutex<Net> = Mutex::new(Net {
        sends: Vec::new(),
        error_logs: 0,
    });
    /// Serialises tests that use the process-wide RPC state or the stubs.
    pub(crate) static SERIAL: Mutex<()> = Mutex::new(());

    pub(crate) fn net() -> MutexGuard<'static, Net> {
        NET.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn serial() -> MutexGuard<'static, ()> {
        SERIAL.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn record(client: u32, packet_type: c_int, data: *const c_void, size: usize) -> c_int {
        // SAFETY: the code under test passes a buffer of `size` bytes.
        let bytes = unsafe { core::slice::from_raw_parts(data.cast::<u8>(), size) }.to_vec();
        net().sends.push((client, packet_type, bytes));
        0
    }

    #[unsafe(no_mangle)]
    extern "C" fn network_client_send(
        packet_type: c_int,
        data: *const c_void,
        size: usize,
    ) -> c_int {
        record(u32::MAX, packet_type, data, size)
    }

    #[unsafe(no_mangle)]
    extern "C" fn network_server_send_to_client(
        client: u32,
        packet_type: c_int,
        data: *const c_void,
        size: usize,
    ) -> c_int {
        record(client, packet_type, data, size)
    }

    #[unsafe(no_mangle)]
    extern "C" fn network_server_broadcast(
        packet_type: c_int,
        data: *const c_void,
        size: usize,
    ) -> c_int {
        record(u32::MAX, packet_type, data, size)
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
        _format: *const c_char,
    ) {
        if level == 4 {
            net().error_logs += 1;
        }
    }
}
