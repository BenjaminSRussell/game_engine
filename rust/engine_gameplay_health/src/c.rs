//! The C functions this crate calls (the unified logger and the C allocator),
//! and the log levels from `core/logging/unified_logger.h`.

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
    /// C allocator. `health_create_component` returns memory the caller frees
    /// with `health_destroy_component`, so the same allocator is used.
    pub(crate) fn malloc(size: usize) -> *mut c_void;
    /// See `malloc`.
    pub(crate) fn free(ptr: *mut c_void);
}

/// `LOG_LEVEL_DEBUG`.
pub(crate) const DEBUG: c_int = 1;
/// `LOG_LEVEL_INFO`.
pub(crate) const INFO: c_int = 2;
/// `LOG_LEVEL_ERROR`.
pub(crate) const ERROR: c_int = 4;
/// `LOG_CAT_GENERAL`: the health source uses the plain `LOGD`/`LOGI`/`LOGE`.
pub(crate) const LOG_CAT_GENERAL: c_int = 0;

/// Logs through the C unified logger, the way the `LOG*` macros do. The
/// format is a C string literal with no arguments, as in `health.c`.
macro_rules! clog {
    ($level:ident, $fmt:literal) => {{
        // SAFETY: the format and file strings are NUL-terminated, and the
        // format takes no arguments.
        #[allow(unused_unsafe)]
        unsafe {
            $crate::c::unified_logger_log(
                $crate::c::$level,
                $crate::c::LOG_CAT_GENERAL,
                concat!(file!(), "\0").as_ptr().cast(),
                line!() as core::ffi::c_int,
                c"engine_gameplay_health".as_ptr(),
                $fmt.as_ptr(),
            )
        }
    }};
}
pub(crate) use clog;
