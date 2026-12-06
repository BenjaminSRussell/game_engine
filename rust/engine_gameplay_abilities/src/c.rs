//! The C functions this crate calls: the unified logger and the C library's
//! allocator and string functions, which the component's layout and the
//! string comparisons use exactly as the C code does. Also the log levels.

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
    pub(crate) fn calloc(count: usize, size: usize) -> *mut c_void;
    pub(crate) fn free(ptr: *mut c_void);
    pub(crate) fn strcmp(a: *const c_char, b: *const c_char) -> c_int;
    pub(crate) fn strlen(s: *const c_char) -> usize;
    pub(crate) fn strncpy(dst: *mut c_char, src: *const c_char, n: usize) -> *mut c_char;
}

/// `LOG_LEVEL_DEBUG`.
pub(crate) const DEBUG: c_int = 1;
/// `LOG_LEVEL_INFO`.
pub(crate) const INFO: c_int = 2;
/// `LOG_LEVEL_WARN`.
pub(crate) const WARN: c_int = 3;
/// `LOG_CAT_GENERAL`: the plain `LOG*` macros.
pub(crate) const LOG_CAT_GENERAL: c_int = 0;

/// Logs through the C unified logger with `LOG_CAT_GENERAL`.
macro_rules! clog {
    ($level:ident, $fmt:literal $(, $arg:expr)* $(,)?) => {{
        // SAFETY: the format and file strings are NUL-terminated, and the
        // arguments match the format's conversions.
        #[allow(unused_unsafe)]
        unsafe {
            $crate::c::unified_logger_log(
                $crate::c::$level,
                $crate::c::LOG_CAT_GENERAL,
                concat!(file!(), "\0").as_ptr().cast(),
                line!() as core::ffi::c_int,
                c"engine_gameplay_abilities".as_ptr(),
                $fmt.as_ptr()
                $(, $arg)*
            )
        }
    }};
}
pub(crate) use clog;
