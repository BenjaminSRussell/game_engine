//! The C functions this module calls: the unified logger and the engine
//! clock.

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
    /// `core/utils.h`: stamps updates and alerts.
    pub(crate) fn get_current_time_ms() -> u64;
}

/// `LOG_LEVEL_INFO`.
pub(crate) const INFO: c_int = 2;
/// `LOG_LEVEL_WARN`: the platform samplers macOS does not need.
#[cfg_attr(target_vendor = "apple", allow(dead_code))]
pub(crate) const WARN: c_int = 3;
/// `LOG_LEVEL_ERROR`.
pub(crate) const ERROR: c_int = 4;
/// `LOG_CAT_GENERAL`: server_performance_tracker.c uses the plain `LOG_*`
/// macros.
pub(crate) const LOG_CAT_GENERAL: c_int = 0;

/// `LOG_INFO(...)` / `LOG_WARN(...)` / `LOG_ERROR(...)`: passes the C code's
/// own format string and arguments, so the logged text is the same byte for
/// byte.
macro_rules! clog {
    ($level:ident, $fmt:literal $(, $arg:expr)* $(,)?) => {{
        // Used both inside and outside `unsafe` blocks.
        #[allow(unused_unsafe)]
        // SAFETY: NUL-terminated strings; the arguments have the types the
        // format's conversions expect.
        let () = unsafe {
            $crate::c::unified_logger_log(
                $crate::c::$level,
                $crate::c::LOG_CAT_GENERAL,
                concat!(file!(), "\0").as_ptr().cast(),
                line!() as core::ffi::c_int,
                c"engine_net_perf".as_ptr(),
                $fmt.as_ptr()
                $(, $arg)*
            )
        };
    }};
}
pub(crate) use clog;
