//! The C functions this module calls: the unified logger, the engine clock,
//! `rand`, the `<stdio.h>` file calls and the C allocator.

use core::ffi::{c_char, c_int, c_long, c_void};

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
    /// `core/utils.h`: the engine clock behind every timestamp.
    pub(crate) fn get_current_time_ms() -> u64;
    /// `<stdlib.h>`: the C code draws its ids from `rand`, so the port does
    /// too; a caller's `srand` gives the same ids as before.
    pub(crate) fn rand() -> c_int;
    /// `<stdlib.h>`: the system's arrays come from, and go back to, the C
    /// allocator, so they are sized exactly like the C ones.
    pub(crate) fn calloc(count: usize, size: usize) -> *mut c_void;
    /// See `calloc`; also frees caller-owned `package_data` and
    /// `additional_files`, as in C.
    pub(crate) fn free(ptr: *mut c_void);
    /// `<stdio.h>`: the checksum and size reads use the C stream calls, so
    /// what counts as an openable file is the same as in C.
    pub(crate) fn fopen(path: *const c_char, mode: *const c_char) -> *mut c_void;
    /// See `fopen`.
    pub(crate) fn fread(buf: *mut c_void, size: usize, count: usize, file: *mut c_void) -> usize;
    /// See `fopen`.
    pub(crate) fn fseek(file: *mut c_void, offset: c_long, whence: c_int) -> c_int;
    /// See `fopen`.
    pub(crate) fn ftell(file: *mut c_void) -> c_long;
    /// See `fopen`.
    pub(crate) fn fclose(file: *mut c_void) -> c_int;
}

/// `SEEK_END` (2 on every C library the engine builds with).
pub(crate) const SEEK_END: c_int = 2;

/// `LOG_LEVEL_DEBUG`.
pub(crate) const DEBUG: c_int = 1;
/// `LOG_LEVEL_INFO`.
pub(crate) const INFO: c_int = 2;
/// `LOG_LEVEL_WARN`.
pub(crate) const WARN: c_int = 3;
/// `LOG_LEVEL_ERROR`.
pub(crate) const ERROR: c_int = 4;
/// `LOG_CAT_GENERAL`: content_sharing_system.c uses the plain `LOG_*` macros.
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
                c"engine_net_content".as_ptr(),
                $fmt.as_ptr()
                $(, $arg)*
            )
        };
    }};
}
pub(crate) use clog;
