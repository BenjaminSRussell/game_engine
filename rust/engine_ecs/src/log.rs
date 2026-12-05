//! Logging through the engine's C logger, as `ecs.c` does with `LOG_INFO` /
//! `LOG_ERROR` (`core/logging/unified_logger.h`). The message text is the
//! same; file, line and function name point at this Rust source.

use core::ffi::{c_char, c_int};
use std::ffi::CString;
use std::fmt::Arguments;

const LOG_LEVEL_INFO: c_int = 2;
const LOG_LEVEL_ERROR: c_int = 4;
const LOG_CAT_GENERAL: c_int = 0;

unsafe extern "C" {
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

#[track_caller]
fn log(level: c_int, args: Arguments<'_>) {
    let location = core::panic::Location::caller();
    let message = CString::new(args.to_string().replace('\0', "")).unwrap_or_default();
    let file = CString::new(location.file()).unwrap_or_default();
    // SAFETY: every pointer is a NUL-terminated string that outlives the
    // call; "%s" consumes exactly the one variadic argument.
    unsafe {
        unified_logger_log(
            level,
            LOG_CAT_GENERAL,
            file.as_ptr(),
            location.line() as c_int,
            c"engine_ecs".as_ptr(),
            c"%s".as_ptr(),
            message.as_ptr(),
        );
    }
}

/// `LOG_INFO`.
#[track_caller]
pub(crate) fn log_info(args: Arguments<'_>) {
    log(LOG_LEVEL_INFO, args);
}

/// `LOG_ERROR`.
#[track_caller]
pub(crate) fn log_error(args: Arguments<'_>) {
    log(LOG_LEVEL_ERROR, args);
}
