//! The C logger this crate calls, and the log levels and categories it uses.

use core::ffi::{c_char, c_int};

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
}

/// `LOG_LEVEL_INFO`.
pub(crate) const INFO: c_int = 2;
/// `LOG_LEVEL_ERROR`.
pub(crate) const ERROR: c_int = 4;
/// `LOG_CAT_GENERAL`: the plain `LOG_INFO` macro.
pub(crate) const LOG_CAT_GENERAL: c_int = 0;
/// `LOG_CAT_IO`.
pub(crate) const LOG_CAT_IO: c_int = 9;

/// Logs through the C unified logger, passing the C function name as
/// `__func__` would.
macro_rules! clog {
    ($level:ident, $cat:ident, $func:literal, $fmt:literal $(, $arg:expr)* $(,)?) => {{
        // SAFETY: the format, file and function strings are NUL-terminated,
        // and the arguments match the format's conversions.
        #[allow(unused_unsafe)]
        unsafe {
            $crate::c::unified_logger_log(
                $crate::c::$level,
                $crate::c::$cat,
                concat!(file!(), "\0").as_ptr().cast(),
                line!() as core::ffi::c_int,
                $func.as_ptr(),
                $fmt.as_ptr()
                $(, $arg)*
            )
        }
    }};
}
pub(crate) use clog;
