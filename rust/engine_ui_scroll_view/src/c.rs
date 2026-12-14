//! The C functions the scroll view calls. They stay in C: the widget base
//! (`src/engine/ui/widgets/widget.c`), the unified allocator and logger, and
//! the C library's `fmaxf` / `fminf`.

use core::ffi::{c_char, c_int, c_void};

use crate::types::{Vec2, Widget};

unsafe extern "C" {
    pub(crate) fn widget_create(name: *const c_char) -> *mut Widget;
    pub(crate) fn widget_destroy(widget: *mut Widget);
    pub(crate) fn widget_add_child(parent: *mut Widget, child: *mut Widget);
    pub(crate) fn widget_remove_child(parent: *mut Widget, child: *mut Widget);
    pub(crate) fn widget_set_position(widget: *mut Widget, position: Vec2);
    pub(crate) fn widget_set_size(widget: *mut Widget, size: Vec2);
    pub(crate) fn widget_invalidate_layout(widget: *mut Widget);

    /// `core/memory/unified_memory_allocator.h`; `memory_alloc` expands to it.
    pub(crate) fn unified_memory_alloc(
        size: usize,
        strategy: c_int,
        flags: c_int,
        file: *const c_char,
        line: c_int,
        function: *const c_char,
    ) -> *mut c_void;
    /// `memory_free` expands to it.
    pub(crate) fn unified_memory_free(
        ptr: *mut c_void,
        file: *const c_char,
        line: c_int,
        function: *const c_char,
    );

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

    /// The C library's `fmaxf`. Called rather than `f32::max` so that the
    /// result for `+0.0` against `-0.0`, which C leaves to the library (glibc
    /// and MinGW return an argument by position, AArch64 `fmaxnm` orders the
    /// zeros), is exactly what the C code got on the same platform.
    pub(crate) fn fmaxf(x: f32, y: f32) -> f32;
    /// The C library's `fminf`; see `fmaxf`.
    pub(crate) fn fminf(x: f32, y: f32) -> f32;
}

/// `MEMORY_STRATEGY_TRACKED`.
const MEMORY_STRATEGY_TRACKED: c_int = 4;
/// `MEMORY_FLAG_TRACK`.
const MEMORY_FLAG_TRACK: c_int = 1 << 3;

/// `LOG_LEVEL_ERROR`.
pub(crate) const ERROR: c_int = 4;
/// `LOG_CAT_GENERAL`.
pub(crate) const LOG_CAT_GENERAL: c_int = 0;

/// `memory_alloc(size)`.
pub(crate) unsafe fn memory_alloc(size: usize) -> *mut c_void {
    // SAFETY: the strings are NUL-terminated literals.
    unsafe {
        unified_memory_alloc(
            size,
            MEMORY_STRATEGY_TRACKED,
            MEMORY_FLAG_TRACK,
            concat!(file!(), "\0").as_ptr().cast(),
            line!() as c_int,
            c"scroll_view".as_ptr(),
        )
    }
}

/// `memory_free(ptr)`.
pub(crate) unsafe fn memory_free(ptr: *mut c_void) {
    // SAFETY: the caller passes a pointer from `memory_alloc` (or NULL).
    unsafe {
        unified_memory_free(
            ptr,
            concat!(file!(), "\0").as_ptr().cast(),
            line!() as c_int,
            c"scroll_view".as_ptr(),
        );
    }
}

/// Logs through the C unified logger with `LOG_CAT_GENERAL`.
macro_rules! clog {
    ($level:ident, $fmt:literal $(, $arg:expr)* $(,)?) => {{
        // SAFETY: the format and file strings are NUL-terminated, and the
        // arguments match the format's conversions.
        #[allow(unused_unsafe)]
        unsafe {
            $crate::c::unified_logger_log(
                $crate::c::$level,
                $crate::c::LOG_CAT_GENERAL,
                concat!(file!(), "\0").as_ptr().cast(),
                line!() as core::ffi::c_int,
                c"engine_ui_scroll_view".as_ptr(),
                $fmt.as_ptr()
                $(, $arg)*
            )
        }
    }};
}
pub(crate) use clog;
