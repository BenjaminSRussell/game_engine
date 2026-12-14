//! The C functions the button calls. They stay in C: the widget base and the
//! UI event helpers (`src/engine/ui/widgets/widget.c`), the unified allocator
//! and logger, and the C library string functions (the label is a `strdup`
//! copy that C code frees with `free`).

use core::ffi::{c_char, c_int, c_void};

use crate::types::{UIEvent, Vec2, Widget};

unsafe extern "C" {
    pub(crate) fn widget_init(widget: *mut Widget, name: *const c_char) -> bool;
    pub(crate) fn widget_set_state(widget: *mut Widget, state: u32);
    pub(crate) fn widget_invalidate_redraw(widget: *mut Widget);
    pub(crate) fn widget_request_focus(widget: *mut Widget) -> bool;
    pub(crate) fn widget_contains_point(widget: *const Widget, point: Vec2) -> bool;
    pub(crate) fn widget_emit_event(widget: *mut Widget, event: *mut UIEvent) -> bool;
    pub(crate) fn ui_event_create_mouse(r#type: u32, position: Vec2, button: u32) -> *mut UIEvent;
    pub(crate) fn ui_event_destroy(event: *mut UIEvent);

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

    /// The MSVC CRT exports only `_strdup` (plain `strdup` lives in
    /// `oldnames.lib`, which rustc does not link); MinGW and glibc export
    /// `strdup`.
    #[cfg_attr(target_env = "msvc", link_name = "_strdup")]
    pub(crate) fn strdup(s: *const c_char) -> *mut c_char;
    pub(crate) fn free(ptr: *mut c_void);
}

/// `MEMORY_STRATEGY_TRACKED`.
const MEMORY_STRATEGY_TRACKED: c_int = 4;
/// `MEMORY_FLAG_TRACK`.
const MEMORY_FLAG_TRACK: c_int = 1 << 3;

/// `LOG_LEVEL_ERROR`.
pub(crate) const LOG_LEVEL_ERROR: c_int = 4;
/// `LOG_CAT_UI`.
pub(crate) const LOG_CAT_UI: c_int = 16;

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
            c"button_create".as_ptr(),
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
            c"button_create".as_ptr(),
        );
    }
}

/// `LOG_ERROR_CAT(LOG_CAT_UI, msg)` for a message without arguments.
pub(crate) fn log_ui_error(msg: &core::ffi::CStr) {
    // SAFETY: the format and file strings are NUL-terminated, and `msg` is a
    // literal without conversions.
    unsafe {
        unified_logger_log(
            LOG_LEVEL_ERROR,
            LOG_CAT_UI,
            concat!(file!(), "\0").as_ptr().cast(),
            line!() as c_int,
            c"button_create".as_ptr(),
            msg.as_ptr(),
        );
    }
}
