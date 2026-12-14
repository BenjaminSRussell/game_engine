//! The C functions this crate calls: the unified logger and `snprintf`.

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

#[cfg_attr(
    all(windows, target_env = "msvc"),
    link(name = "legacy_stdio_definitions")
)]
unsafe extern "C" {
    /// The C library's `snprintf`, so `%.1f` and `%.2f` round as C does.
    pub(crate) fn snprintf(buffer: *mut c_char, size: usize, format: *const c_char, ...) -> c_int;
}

/// `LOG_LEVEL_WARN`.
pub(crate) const WARN: c_int = 3;
/// `LOG_CAT_GENERAL`: the plain `LOG_WARN` macro.
pub(crate) const LOG_CAT_GENERAL: c_int = 0;
