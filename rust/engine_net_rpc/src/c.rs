//! The C functions these modules call: the unified logger and the network
//! manager's send functions.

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
    /// `network/network_manager.h`.
    pub(crate) fn network_client_send(
        packet_type: c_int,
        data: *const c_void,
        data_size: usize,
    ) -> c_int;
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
}

/// `LOG_LEVEL_DEBUG`.
pub(crate) const DEBUG: c_int = 1;
/// `LOG_LEVEL_INFO`.
pub(crate) const INFO: c_int = 2;
/// `LOG_LEVEL_WARN`.
pub(crate) const WARN: c_int = 3;
/// `LOG_LEVEL_ERROR`.
pub(crate) const ERROR: c_int = 4;
/// `LOG_CAT_NETWORK`.
pub(crate) const LOG_CAT_NETWORK: c_int = 6;

/// `LOG_*_CAT(LOG_CAT_NETWORK, ...)`: passes the C code's own format string
/// and arguments, so the logged text is the same byte for byte.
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
                c"engine_net_rpc".as_ptr(),
                $fmt.as_ptr()
                $(, $arg)*
            )
        };
    }};
}
pub(crate) use clog;
