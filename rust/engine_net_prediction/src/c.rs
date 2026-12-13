//! The C functions this module calls: the allocator and the unified logger.

use core::ffi::{c_char, c_int, c_void};

unsafe extern "C" {
    pub(crate) fn calloc(count: usize, size: usize) -> *mut c_void;
    pub(crate) fn malloc(size: usize) -> *mut c_void;
    pub(crate) fn free(ptr: *mut c_void);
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
}

/// `LOG_LEVEL_DEBUG`.
pub(crate) const DEBUG: c_int = 1;
/// `LOG_LEVEL_INFO`.
pub(crate) const INFO: c_int = 2;
/// `LOG_LEVEL_ERROR`.
pub(crate) const ERROR: c_int = 4;

/// `log_debug` / `log_info` / `log_error`: passes the C code's own format
/// string and arguments (floats promoted to `double`, as C does), so the
/// logged text is the same byte for byte. Category is `LOG_CAT_GENERAL`.
macro_rules! clog {
    ($level:ident, $fmt:literal $(, $arg:expr)* $(,)?) => {{
        // Used both inside and outside `unsafe` blocks.
        #[allow(unused_unsafe)]
        // SAFETY: NUL-terminated strings; the arguments have the types the
        // format's conversions expect.
        let () = unsafe {
            $crate::c::unified_logger_log(
                $crate::c::$level,
                0,
                concat!(file!(), "\0").as_ptr().cast(),
                line!() as core::ffi::c_int,
                c"engine_net_prediction".as_ptr(),
                $fmt.as_ptr()
                $(, $arg)*
            )
        };
    }};
}
pub(crate) use clog;
