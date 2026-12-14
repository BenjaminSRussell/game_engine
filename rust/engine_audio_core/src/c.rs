//! The C functions this crate calls: the unified logger and libm's `sinf`.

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

    /// C libm's `sinf`, so the test tone rounds exactly like the C build.
    fn sinf(x: f32) -> f32;
}

/// `LOG_LEVEL_DEBUG`.
pub(crate) const DEBUG: c_int = 1;
/// `LOG_LEVEL_INFO`.
pub(crate) const INFO: c_int = 2;
/// `LOG_CAT_GENERAL`: the plain `LOG_DEBUG` / `LOG_INFO` macros.
pub(crate) const LOG_CAT_GENERAL: c_int = 0;

/// Calls C libm's `sinf` through an opaque function pointer, so LLVM can
/// neither constant-fold the call nor swap in its own implementation.
pub(crate) fn c_sinf(x: f32) -> f32 {
    let f = core::hint::black_box(sinf as unsafe extern "C" fn(f32) -> f32);
    // SAFETY: `sinf` takes and returns a plain float and has no other effect.
    unsafe { f(x) }
}

/// Logs through the C unified logger with `LOG_CAT_GENERAL`, passing the C
/// function name the original `__func__` would give.
macro_rules! clog {
    ($level:ident, $func:literal, $fmt:literal $(, $arg:expr)* $(,)?) => {{
        // SAFETY: the format, file and function strings are NUL-terminated,
        // and the variadic arguments are the ones the C call passes.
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
