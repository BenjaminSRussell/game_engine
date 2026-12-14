//! The C functions the tab widget calls. They stay in C: the widget base
//! (`src/engine/ui/widgets/widget.c`), the button (`button.c`), and the
//! unified allocator and logger.

use core::ffi::{c_char, c_int, c_void};

use crate::types::{Button, UIEventCallback, Vec2, Vec4, Widget};

unsafe extern "C" {
    pub(crate) fn widget_init(widget: *mut Widget, name: *const c_char) -> bool;
    pub(crate) fn widget_create(name: *const c_char) -> *mut Widget;
    pub(crate) fn widget_destroy(widget: *mut Widget);
    pub(crate) fn widget_add_child(parent: *mut Widget, child: *mut Widget);
    pub(crate) fn widget_set_position(widget: *mut Widget, position: Vec2);
    pub(crate) fn widget_set_size(widget: *mut Widget, size: Vec2);
    pub(crate) fn widget_set_background_color(widget: *mut Widget, color: Vec4);
    pub(crate) fn widget_set_visible(widget: *mut Widget, visible: bool);
    pub(crate) fn widget_invalidate_layout(widget: *mut Widget);

    pub(crate) fn button_create(name: *const c_char, label: *const c_char) -> *mut Button;
    pub(crate) fn button_set_on_click(
        button: *mut Button,
        callback: UIEventCallback,
        user_data: *mut c_void,
    );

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
}

/// `MEMORY_STRATEGY_TRACKED`.
const MEMORY_STRATEGY_TRACKED: c_int = 4;
/// `MEMORY_FLAG_TRACK`.
const MEMORY_FLAG_TRACK: c_int = 1 << 3;

/// `LOG_LEVEL_ERROR`.
pub(crate) const ERROR: c_int = 4;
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
            c"tab_widget_create".as_ptr(),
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
            c"tab_widget_create".as_ptr(),
        );
    }
}

/// `LOG_ERROR_CAT(LOG_CAT_UI, msg)`: logs a fixed message (no arguments)
/// through the C unified logger.
macro_rules! log_ui_error {
    ($msg:literal) => {{
        // SAFETY: the format and file strings are NUL-terminated and the
        // message has no conversions.
        #[allow(unused_unsafe)]
        unsafe {
            $crate::c::unified_logger_log(
                $crate::c::ERROR,
                $crate::c::LOG_CAT_UI,
                concat!(file!(), "\0").as_ptr().cast(),
                line!() as core::ffi::c_int,
                c"tab_widget_create".as_ptr(),
                $msg.as_ptr(),
            )
        }
    }};
}
pub(crate) use log_ui_error;
