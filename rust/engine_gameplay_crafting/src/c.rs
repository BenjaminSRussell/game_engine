//! The C functions this crate calls (the unified logger, `rand`, and the
//! engine clock), and the log levels and categories from
//! `core/logging/unified_logger.h`.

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

unsafe extern "C" {
    /// `core/utils.h`: the engine clock, in milliseconds.
    pub(crate) fn get_current_time_ms() -> u64;
    /// The C library generator, used by `give_results`.
    pub(crate) fn rand() -> c_int;
}

/// `RAND_MAX` of the C library for this target.
#[cfg(windows)]
pub(crate) const RAND_MAX: f32 = 32767.0;
/// `RAND_MAX` of the C library for this target.
#[cfg(not(windows))]
pub(crate) const RAND_MAX: f32 = 2147483647.0;

/// `LOG_LEVEL_DEBUG`.
pub(crate) const DEBUG: c_int = 1;
/// `LOG_LEVEL_ERROR`.
pub(crate) const ERROR: c_int = 4;
/// `LOG_LEVEL_INFO`.
pub(crate) const INFO: c_int = 2;
/// `LOG_CAT_GENERAL`: item.c logs with the plain `LOG_*` macros.
pub(crate) const LOG_CAT_GENERAL: c_int = 0;

/// Logs through the C unified logger with `LOG_CAT_GENERAL`, the way the plain
/// `LOG_*` macros do. The format is a C string literal; the arguments follow
/// the C variadic rules (`u32` for `%u`).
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
                c"engine_gameplay_item".as_ptr(),
                $fmt.as_ptr()
                $(, $arg)*
            )
        }
    }};
}
pub(crate) use clog;
