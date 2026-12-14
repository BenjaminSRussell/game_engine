//! The C functions this crate calls: the unified logger and `time`.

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

/// `LOG_LEVEL_INFO`: every log line in `analytics.c` is a `LOG_INFO`.
pub(crate) const INFO: c_int = 2;
/// `LOG_CAT_GENERAL`: the plain `LOG_INFO` macro.
pub(crate) const LOG_CAT_GENERAL: c_int = 0;

/// `time(NULL)`, as `get_current_time` in C calls it. `libc::time` links the
/// same symbol the C header maps `time` to (`time` on Linux, `_time64` on
/// 64-bit Windows), so a test that interposes the clock sees both sides.
#[cfg(not(test))]
pub(crate) fn now() -> libc::time_t {
    // SAFETY: `time` accepts a NULL output pointer.
    unsafe { libc::time(core::ptr::null_mut()) }
}

#[cfg(test)]
pub(crate) use crate::test_stubs::now;

/// Logs through the C unified logger at `LOG_LEVEL_INFO` with
/// `LOG_CAT_GENERAL`, passing the C function name `__func__` would give.
macro_rules! clog {
    ($func:literal, $fmt:literal $(, $arg:expr)* $(,)?) => {{
        // SAFETY: the format, file and function strings are NUL-terminated,
        // and the arguments match the format's conversions.
        #[allow(unused_unsafe)]
        unsafe {
            $crate::c::unified_logger_log(
                $crate::c::INFO,
                $crate::c::LOG_CAT_GENERAL,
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
