//! The C functions the radio button calls. They stay in C: the widget base
//! (`src/engine/ui/widgets/widget.c`), the unified allocator and logger, and
//! the C library string functions (the label and widget name are `strdup`
//! copies that C code frees with `free`).

use core::ffi::{c_char, c_int, c_void};

use crate::types::{Vec2, Widget};

unsafe extern "C" {
    pub(crate) fn widget_create(name: *const c_char) -> *mut Widget;
    pub(crate) fn widget_is_visible(widget: *const Widget) -> bool;
    pub(crate) fn widget_is_enabled(widget: *const Widget) -> bool;
    pub(crate) fn widget_is_focused(widget: *const Widget) -> bool;
    pub(crate) fn widget_get_size(widget: *const Widget) -> Vec2;
    pub(crate) fn widget_set_size(widget: *mut Widget, size: Vec2);
    pub(crate) fn widget_get_state(widget: *const Widget) -> u32;
    pub(crate) fn widget_set_state(widget: *mut Widget, state: u32);
    pub(crate) fn widget_set_focused(widget: *mut Widget, focused: bool);
    pub(crate) fn widget_contains_point(widget: *const Widget, point: Vec2) -> bool;
    pub(crate) fn widget_invalidate_layout(widget: *mut Widget);
    pub(crate) fn widget_invalidate_redraw(widget: *mut Widget);

    /// `core/memory/unified_memory_allocator.h`; `memory_alloc` expands to it.
    pub(crate) fn unified_memory_alloc(
        size: usize,
        strategy: c_int,
        flags: c_int,
        file: *const c_char,
        line: c_int,
        function: *const c_char,
    ) -> *mut c_void;
    /// `FREE` / `memory_free` expand to it.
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

    /// The MSVC CRT exports only `_strdup` (plain `strdup` lives in
    /// `oldnames.lib`, which rustc does not link); MinGW and glibc export
    /// `strdup`.
    #[cfg_attr(target_env = "msvc", link_name = "_strdup")]
    pub(crate) fn strdup(s: *const c_char) -> *mut c_char;
    pub(crate) fn strlen(s: *const c_char) -> usize;
    pub(crate) fn free(ptr: *mut c_void);
}

/// `MEMORY_STRATEGY_TRACKED`.
const MEMORY_STRATEGY_TRACKED: c_int = 4;
/// `MEMORY_FLAG_TRACK`.
const MEMORY_FLAG_TRACK: c_int = 1 << 3;

/// `LOG_LEVEL_DEBUG`.
pub(crate) const DEBUG: c_int = 1;
/// `LOG_LEVEL_INFO`.
pub(crate) const INFO: c_int = 2;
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
            c"ui_radio_button".as_ptr(),
        )
    }
}

/// `FREE(ptr)`.
pub(crate) unsafe fn memory_free(ptr: *mut c_void) {
    // SAFETY: the caller passes a pointer from `memory_alloc` (or NULL).
    unsafe {
        unified_memory_free(
            ptr,
            concat!(file!(), "\0").as_ptr().cast(),
            line!() as c_int,
            c"ui_radio_button".as_ptr(),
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
                c"engine_ui_radio_button".as_ptr(),
                $fmt.as_ptr()
                $(, $arg)*
            )
        }
    }};
}
pub(crate) use clog;
