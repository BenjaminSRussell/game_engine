//! The C functions this module calls: the unified logger, the engine clock,
//! `time` and `strtol`.

use core::ffi::{c_char, c_int, c_long};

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
    /// `core/utils.h`: the engine clock the key expiry times use.
    pub(crate) fn get_current_time_ms() -> u64;
    /// `<stdlib.h>`; the C code's hex-pair decoder.
    pub(crate) fn strtol(s: *const c_char, end: *mut *mut c_char, base: c_int) -> c_long;
}

#[cfg(unix)]
unsafe extern "C" {
    /// `<time.h>`; seeds the key generator, as in C.
    #[link_name = "time"]
    fn c_time(t: *mut i64) -> i64;
}

/// `(uint32_t)time(NULL)`. `time_t` is 64-bit on every unix target the engine
/// builds for.
#[cfg(unix)]
pub(crate) fn time_now() -> u32 {
    // SAFETY: `time(NULL)` only returns the clock.
    (unsafe { c_time(core::ptr::null_mut()) }) as u32
}

/// Windows' `time` is an inline wrapper in the UCRT headers with no symbol
/// to link, so read the same clock from std.
#[cfg(not(unix))]
pub(crate) fn time_now() -> u32 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as u32)
}

/// `LOG_LEVEL_DEBUG`.
pub(crate) const DEBUG: c_int = 1;
/// `LOG_LEVEL_INFO`.
pub(crate) const INFO: c_int = 2;
/// `LOG_LEVEL_WARN`.
pub(crate) const WARN: c_int = 3;
/// `LOG_LEVEL_ERROR`.
pub(crate) const ERROR: c_int = 4;
/// `LOG_CAT_GENERAL`: encryption.c uses the plain `LOG_*` macros.
pub(crate) const LOG_CAT_GENERAL: c_int = 0;

/// `LOG_DEBUG(...)` / `LOG_INFO(...)` / ...: passes the C code's own format
/// string and arguments, so the logged text is the same byte for byte.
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
                c"engine_net_encryption".as_ptr(),
                $fmt.as_ptr()
                $(, $arg)*
            )
        };
    }};
}
pub(crate) use clog;
