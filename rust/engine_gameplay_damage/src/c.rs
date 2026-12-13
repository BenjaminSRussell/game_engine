//! The C function this crate calls (the unified logger), and the log levels
//! from `core/logging/unified_logger.h`.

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

/// `LOG_LEVEL_DEBUG`.
pub(crate) const DEBUG: c_int = 1;
/// `LOG_LEVEL_INFO`.
pub(crate) const INFO: c_int = 2;
/// `LOG_LEVEL_WARN`.
pub(crate) const WARN: c_int = 3;
/// `LOG_CAT_GENERAL`: damage_system.c uses the plain `LOGD`/`LOGI`/`LOGW`.
pub(crate) const LOG_CAT_GENERAL: c_int = 0;

/// Logs through the C unified logger, the way the `LOG*` macros do. The
/// format is a C string literal; the arguments follow the C variadic rules
/// (`u32` for `%u`, `c_int` for `%d`, `f64` for `%f`).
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
                c"engine_gameplay_damage".as_ptr(),
                $fmt.as_ptr()
                $(, $arg)*
            )
        }
    }};
}
pub(crate) use clog;
