//! The C functions this crate calls. They all stay in C: the widget base
//! (`src/engine/ui/widgets/widget.c`), the unified memory allocator
//! (`core/memory/unified_memory_allocator.h`) and the unified logger
//! (`core/logging/unified_logger.h`).

// `CVec2` carries the C union's SIMD member so the calling convention matches;
// rustc calls that "not FFI-safe", but it mirrors the C type.
#![allow(improper_ctypes)]

use core::ffi::{c_char, c_int, c_void};

use crate::widget::{CVec2, Widget};

unsafe extern "C" {
    /// `widget.h`: allocates (with `memory_alloc`) and initialises a widget.
    pub(crate) fn widget_create(name: *const c_char) -> *mut Widget;
    /// `widget.h`.
    pub(crate) fn widget_get_size(widget: *const Widget) -> CVec2;
    /// `widget.h`: clamps to `min_size`/`max_size` and invalidates layout.
    pub(crate) fn widget_set_size(widget: *mut Widget, size: CVec2);
    /// `widget.h`.
    pub(crate) fn widget_is_visible(widget: *const Widget) -> bool;
    /// `widget.h`.
    pub(crate) fn widget_invalidate_redraw(widget: *mut Widget);

    /// `unified_memory_allocator.h`; `memory_alloc(size)` expands to it.
    pub(crate) fn unified_memory_alloc(
        size: usize,
        strategy: c_int,
        flags: c_int,
        file: *const c_char,
        line: c_int,
        function: *const c_char,
    ) -> *mut c_void;
    /// `unified_memory_allocator.h`; `memory_free(ptr)` / `FREE(ptr)` expand to it.
    pub(crate) fn unified_memory_free(
        ptr: *mut c_void,
        file: *const c_char,
        line: c_int,
        function: *const c_char,
    );

    /// C `strdup` (`string.h`). The MSVC CRT exports it only as `_strdup`
    /// (plain `strdup` lives in `oldnames.lib`, which Rust does not link), and
    /// MinGW's CRT has `_strdup` too, so Windows binds that name.
    #[cfg_attr(windows, link_name = "_strdup")]
    pub(crate) fn strdup(s: *const c_char) -> *mut c_char;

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

/// `MEMORY_STRATEGY_TRACKED`, the strategy `memory_alloc` passes.
pub(crate) const MEMORY_STRATEGY_TRACKED: c_int = 4;
/// `MEMORY_FLAG_TRACK`, the flags `memory_alloc` passes.
pub(crate) const MEMORY_FLAG_TRACK: c_int = 1 << 3;

/// `LOG_LEVEL_DEBUG`.
pub(crate) const DEBUG: c_int = 1;
/// `LOG_LEVEL_ERROR`.
pub(crate) const ERROR: c_int = 4;
/// `LOG_CAT_GENERAL`.
pub(crate) const LOG_CAT_GENERAL: c_int = 0;

/// `LOG_<level>_CAT(LOG_CAT_GENERAL, ...)` from the C function `$func`
/// (passed as `__func__` is in C).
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

/// `memory_alloc(size)` from the C function `$func`.
macro_rules! memory_alloc {
    ($size:expr, $func:literal) => {
        $crate::c::unified_memory_alloc(
            $size,
            $crate::c::MEMORY_STRATEGY_TRACKED,
            $crate::c::MEMORY_FLAG_TRACK,
            concat!(file!(), "\0").as_ptr().cast(),
            line!() as core::ffi::c_int,
            $func.as_ptr(),
        )
    };
}
pub(crate) use memory_alloc;

/// `memory_free(ptr)` / `FREE(ptr)` from the C function `$func`.
macro_rules! memory_free {
    ($ptr:expr, $func:literal) => {
        $crate::c::unified_memory_free(
            $ptr,
            concat!(file!(), "\0").as_ptr().cast(),
            line!() as core::ffi::c_int,
            $func.as_ptr(),
        )
    };
}
pub(crate) use memory_free;
