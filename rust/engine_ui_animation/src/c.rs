//! The C functions the animation module calls. They stay in C: the widget
//! base (`src/engine/ui/widgets/widget.c`), the unified allocator and logger,
//! and libm. `powf` and `sinf` go through the C library on purpose, so the
//! easing curves round exactly as the C build does.

use core::ffi::{c_char, c_int, c_void};

use crate::types::{Vec2, Vec4, Widget};

unsafe extern "C" {
    pub(crate) fn widget_set_opacity(widget: *mut Widget, opacity: f32);
    pub(crate) fn widget_get_position(widget: *const Widget) -> Vec2;
    pub(crate) fn widget_set_position(widget: *mut Widget, position: Vec2);
    pub(crate) fn widget_get_size(widget: *const Widget) -> Vec2;
    pub(crate) fn widget_set_size(widget: *mut Widget, size: Vec2);
    pub(crate) fn widget_set_background_color(widget: *mut Widget, color: Vec4);
    pub(crate) fn widget_set_text_color(widget: *mut Widget, color: Vec4);
    pub(crate) fn widget_set_border_color(widget: *mut Widget, color: Vec4);
    pub(crate) fn widget_set_visible(widget: *mut Widget, visible: bool);

    /// `core/memory/unified_memory_allocator.h`; `MALLOC` expands to it.
    pub(crate) fn unified_memory_alloc(
        size: usize,
        strategy: c_int,
        flags: c_int,
        file: *const c_char,
        line: c_int,
        function: *const c_char,
    ) -> *mut c_void;
    /// `REALLOC` expands to it.
    pub(crate) fn unified_memory_realloc(
        ptr: *mut c_void,
        new_size: usize,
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

    pub(crate) fn powf(x: f32, y: f32) -> f32;
    pub(crate) fn sinf(x: f32) -> f32;
}

/// `MEMORY_STRATEGY_TRACKED`.
const MEMORY_STRATEGY_TRACKED: c_int = 4;
/// `MEMORY_FLAG_TRACK`.
const MEMORY_FLAG_TRACK: c_int = 1 << 3;

/// `LOG_LEVEL_ERROR`.
const LOG_LEVEL_ERROR: c_int = 4;
/// `LOG_CAT_ANIMATION`.
const LOG_CAT_ANIMATION: c_int = 14;

const FILE: *const c_char = concat!(file!(), "\0").as_ptr().cast();
const FUNCTION: *const c_char = c"engine_ui_animation".as_ptr();

/// `MALLOC(size)`.
pub(crate) unsafe fn memory_alloc(size: usize) -> *mut c_void {
    // SAFETY: the strings are NUL-terminated literals.
    unsafe {
        unified_memory_alloc(
            size,
            MEMORY_STRATEGY_TRACKED,
            MEMORY_FLAG_TRACK,
            FILE,
            line!() as c_int,
            FUNCTION,
        )
    }
}

/// `REALLOC(ptr, size)`.
pub(crate) unsafe fn memory_realloc(ptr: *mut c_void, size: usize) -> *mut c_void {
    // SAFETY: the caller passes NULL or a block from this allocator.
    unsafe {
        unified_memory_realloc(
            ptr,
            size,
            MEMORY_FLAG_TRACK,
            FILE,
            line!() as c_int,
            FUNCTION,
        )
    }
}

/// `FREE(ptr)`.
pub(crate) unsafe fn memory_free(ptr: *mut c_void) {
    // SAFETY: the caller passes NULL or a block from this allocator.
    unsafe { unified_memory_free(ptr, FILE, line!() as c_int, FUNCTION) }
}

/// `LOG_ERROR_CAT(LOG_CAT_ANIMATION, message)` for a message with no
/// conversions.
pub(crate) fn log_error(message: &core::ffi::CStr) {
    // SAFETY: the strings are NUL-terminated and `message` has no `%`.
    unsafe {
        unified_logger_log(
            LOG_LEVEL_ERROR,
            LOG_CAT_ANIMATION,
            FILE,
            line!() as c_int,
            FUNCTION,
            message.as_ptr(),
        );
    }
}
