//! The C functions this crate calls: the unified logger and `puts`.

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

    /// `<stdio.h>`: writes the string and a newline to C's `stdout`, the
    /// stream the C file's `printf("...\n")` calls wrote to.
    #[cfg(not(test))]
    pub(crate) fn puts(s: *const c_char) -> c_int;
}

/// `LOG_LEVEL_INFO`.
pub(crate) const INFO: c_int = 2;
/// `LOG_CAT_GENERAL`: the plain `LOG_INFO` macro.
pub(crate) const LOG_CAT_GENERAL: c_int = 0;

/// Logs through the C unified logger with `LOG_CAT_GENERAL`, passing the C
/// function name the original `__func__` would give.
macro_rules! clog {
    ($level:ident, $func:literal, $fmt:literal $(, $arg:expr)* $(,)?) => {{
        // SAFETY: the format, file and function strings are NUL-terminated,
        // and the arguments match the format's conversions.
        #[allow(unused_unsafe)]
        unsafe {
            $crate::c::unified_logger_log(
                $crate::c::$level,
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

/// Writes one line (without its newline) to C's `stdout`, like
/// `printf("%s\n", line)`. Under `cargo test` the line is recorded instead.
pub(crate) fn put_line(line: &[u8]) {
    #[cfg(not(test))]
    {
        let mut buf = Vec::with_capacity(line.len() + 1);
        buf.extend_from_slice(line);
        buf.push(0);
        // SAFETY: `buf` is NUL-terminated; the lines come from C strings, so
        // they hold no interior NUL.
        unsafe {
            puts(buf.as_ptr().cast());
        }
    }
    #[cfg(test)]
    crate::test_stubs::OUT
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(line.to_vec());
}
