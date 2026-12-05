//! The C functions these modules call: the C allocator, the engine clock,
//! the UDP socket and the unified logger.

use core::ffi::{c_char, c_int, c_void};
use std::ffi::CString;
use std::fmt::Arguments;

use crate::reliable_channel::{NetworkAddress, UDPSocket};

unsafe extern "C" {
    pub(crate) fn calloc(count: usize, size: usize) -> *mut c_void;
    pub(crate) fn malloc(size: usize) -> *mut c_void;
    pub(crate) fn free(ptr: *mut c_void);
    /// `core/utils.h`.
    pub(crate) fn get_current_time_ms() -> u64;
    /// `network/transport/udp_socket.h`.
    pub(crate) fn udp_socket_send_to(
        socket: *mut UDPSocket,
        address: *const NetworkAddress,
        data: *const c_void,
        size: u32,
    ) -> bool;
    fn unified_logger_log(
        level: c_int,
        category: c_int,
        file: *const c_char,
        line: c_int,
        function: *const c_char,
        format: *const c_char,
        ...
    );
}

/// `LogLevel` values from `core/logging/unified_logger.h`.
#[derive(Clone, Copy)]
pub(crate) enum Level {
    Debug = 1,
    Info = 2,
    Warn = 3,
    Error = 4,
}

/// `LOG_DEBUG` / `LOG_INFO` / `LOG_WARN` / `LOG_ERROR`: same message text as
/// the C code; file and line point at the Rust source.
#[track_caller]
pub(crate) fn log(level: Level, args: Arguments<'_>) {
    let location = core::panic::Location::caller();
    let message = CString::new(args.to_string().replace('\0', "")).unwrap_or_default();
    let file = CString::new(location.file()).unwrap_or_default();
    // SAFETY: NUL-terminated strings that outlive the call; "%s" consumes
    // exactly the one variadic argument.
    unsafe {
        unified_logger_log(
            level as c_int,
            0,
            file.as_ptr(),
            location.line() as c_int,
            c"engine_net_transport".as_ptr(),
            c"%s".as_ptr(),
            message.as_ptr(),
        );
    }
}
