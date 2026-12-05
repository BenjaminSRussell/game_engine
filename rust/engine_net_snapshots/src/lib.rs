//! Per-client delta snapshots, entity ownership and distance relevancy
//! (`src/engine/network/network_replication.c`), ported to Rust.
//!
//! This is its own crate because it calls back into C (the logger and the
//! network manager's send functions). Binaries that link `engine_rs` for
//! other modules then don't pick up those undefined symbols.

#![allow(
    clippy::missing_safety_doc,
    reason = "every export mirrors a C function; the C header is the contract"
)]

mod c;
pub mod replication;

/// The logger and the network manager, stubbed for `cargo test`: the stubs
/// record what was sent so the tests can decode it.
#[cfg(test)]
mod test_stubs {
    use core::ffi::{c_char, c_int, c_void};
    use std::sync::{Mutex, MutexGuard, PoisonError};

    /// One packet the module handed to the network manager.
    #[derive(Clone, Debug, PartialEq)]
    pub(crate) struct Sent {
        /// 1 = to one client, 2 = broadcast, 3 = client to server.
        pub(crate) kind: u8,
        pub(crate) client_id: u32,
        pub(crate) packet_type: c_int,
        pub(crate) data: Vec<u8>,
    }

    pub(crate) struct Net {
        pub(crate) clients: Vec<u32>,
        pub(crate) sent: Vec<Sent>,
        pub(crate) logs: [u32; 5],
    }

    pub(crate) static NET: Mutex<Net> = Mutex::new(Net {
        clients: Vec::new(),
        sent: Vec::new(),
        logs: [0; 5],
    });
    /// Serialises tests (the module state is process-wide).
    static SERIAL: Mutex<()> = Mutex::new(());

    pub(crate) fn serial() -> MutexGuard<'static, ()> {
        SERIAL.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn net() -> MutexGuard<'static, Net> {
        NET.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn record(kind: u8, client_id: u32, packet_type: c_int, data: *const c_void, size: usize) {
        // SAFETY: the module passes `size` readable bytes.
        let data = unsafe { core::slice::from_raw_parts(data.cast::<u8>(), size) }.to_vec();
        net().sent.push(Sent {
            kind,
            client_id,
            packet_type,
            data,
        });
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
                net().logs[i] += 1;
            }
        }
    }

    #[unsafe(no_mangle)]
    extern "C" fn network_server_get_clients(out: *mut u32, max_count: usize) -> c_int {
        let ids = net().clients.clone();
        let n = ids.len().min(max_count);
        // SAFETY: the module passes room for `max_count` ids.
        unsafe { core::ptr::copy_nonoverlapping(ids.as_ptr(), out, n) };
        ids.len() as c_int
    }

    #[unsafe(no_mangle)]
    extern "C" fn network_server_send_to_client(
        client_id: u32,
        packet_type: c_int,
        data: *const c_void,
        size: usize,
    ) -> c_int {
        record(1, client_id, packet_type, data, size);
        0
    }

    #[unsafe(no_mangle)]
    extern "C" fn network_server_broadcast(
        packet_type: c_int,
        data: *const c_void,
        size: usize,
    ) -> c_int {
        record(2, 0, packet_type, data, size);
        0
    }

    #[unsafe(no_mangle)]
    extern "C" fn network_client_send(
        packet_type: c_int,
        data: *const c_void,
        size: usize,
    ) -> c_int {
        record(3, 0, packet_type, data, size);
        0
    }
}
