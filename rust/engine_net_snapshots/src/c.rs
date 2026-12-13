//! The C functions this module calls: the unified logger, the network
//! manager's send and client-list functions, and `time`.

use core::ffi::{c_char, c_int, c_void};

unsafe extern "C" {
    /// `core/logging/unified_logger.h`.
    pub(crate) fn unified_logger_log(
        level: c_int,
        category: c_int,
        file: *const c_char,
        line: c_int,
        function: *const c_char,
        format: *const c_char,
        ...
    );
    /// `network/network_manager.h`: the ids of the connected clients.
    pub(crate) fn network_server_get_clients(out_client_ids: *mut u32, max_count: usize) -> c_int;
    /// `network/network_manager.h`.
    pub(crate) fn network_server_send_to_client(
        client_id: u32,
        packet_type: c_int,
        data: *const c_void,
        data_size: usize,
    ) -> c_int;
    /// `network/network_manager.h`.
    pub(crate) fn network_server_broadcast(
        packet_type: c_int,
        data: *const c_void,
        data_size: usize,
    ) -> c_int;
    /// `network/network_manager.h`.
    pub(crate) fn network_client_send(
        packet_type: c_int,
        data: *const c_void,
        data_size: usize,
    ) -> c_int;
}

#[cfg(unix)]
unsafe extern "C" {
    /// `<time.h>`: the snapshot timestamp, as in C.
    #[link_name = "time"]
    fn c_time(t: *mut i64) -> i64;
}

/// `(uint32_t)time(NULL)`. `time_t` is 64-bit on every unix target the engine
/// builds for.
#[cfg(unix)]
pub(crate) fn time_now() -> u32 {
    // SAFETY: `time(NULL)` only returns the clock.
    (unsafe { c_time(core::ptr::null_mut()) }) as u32
}

/// Windows' `time` is an inline wrapper in the UCRT headers with no symbol
/// to link, so read the same clock from std.
#[cfg(not(unix))]
pub(crate) fn time_now() -> u32 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as u32)
}

/// `LOG_LEVEL_DEBUG`.
pub(crate) const DEBUG: c_int = 1;
/// `LOG_LEVEL_INFO`.
pub(crate) const INFO: c_int = 2;
/// `LOG_LEVEL_WARN`.
pub(crate) const WARN: c_int = 3;
/// `LOG_LEVEL_ERROR`.
pub(crate) const ERROR: c_int = 4;
/// `LOG_CAT_NETWORK`: network_replication.c logs with `LOG_*_CAT(LOG_CAT_NETWORK, ...)`.
pub(crate) const LOG_CAT_NETWORK: c_int = 6;

/// `LOG_DEBUG_CAT(LOG_CAT_NETWORK, ...)` / ...: passes the C code's own format
/// string and arguments, so the logged text is the same byte for byte.
macro_rules! clog {
    ($level:ident, $fmt:literal $(, $arg:expr)* $(,)?) => {{
        // Used both inside and outside `unsafe` blocks.
        #[allow(unused_unsafe)]
        // SAFETY: NUL-terminated strings; the arguments have the types the
        // format's conversions expect.
        let () = unsafe {
            $crate::c::unified_logger_log(
                $crate::c::$level,
                $crate::c::LOG_CAT_NETWORK,
                concat!(file!(), "\0").as_ptr().cast(),
                line!() as core::ffi::c_int,
                c"engine_net_snapshots".as_ptr(),
                $fmt.as_ptr()
                $(, $arg)*
            )
        };
    }};
}
pub(crate) use clog;
