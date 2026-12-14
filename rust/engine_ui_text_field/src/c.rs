//! The C functions the text field calls. They stay in C: the widget base
//! (`src/engine/ui/widgets/widget.c`), the unified allocator, and libc
//! `strdup` (the placeholder is a libc copy, which C then releases with
//! `FREE`; the port keeps both calls).

use core::ffi::{c_char, c_int, c_void};

use crate::types::{BoxEdges, Vec2, Vec4, Widget};

unsafe extern "C" {
    pub(crate) fn widget_create(name: *const c_char) -> *mut Widget;
    pub(crate) fn widget_destroy(widget: *mut Widget);
    pub(crate) fn widget_set_size(widget: *mut Widget, size: Vec2);
    pub(crate) fn widget_set_background_color(widget: *mut Widget, color: Vec4);
    pub(crate) fn widget_set_border_color(widget: *mut Widget, color: Vec4);
    pub(crate) fn widget_set_border_width(widget: *mut Widget, width: f32);
    pub(crate) fn widget_set_padding(widget: *mut Widget, padding: BoxEdges);
    pub(crate) fn widget_contains_point(widget: *const Widget, point: Vec2) -> bool;
    pub(crate) fn widget_request_focus(widget: *mut Widget) -> bool;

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

    /// The MSVC CRT exports only `_strdup` (plain `strdup` lives in
    /// `oldnames.lib`, which rustc does not link); MinGW and glibc export
    /// `strdup`.
    #[cfg_attr(target_env = "msvc", link_name = "_strdup")]
    pub(crate) fn strdup(s: *const c_char) -> *mut c_char;
    #[cfg(test)]
    pub(crate) fn free(ptr: *mut c_void);
}

/// `MEMORY_STRATEGY_TRACKED`.
const MEMORY_STRATEGY_TRACKED: c_int = 4;
/// `MEMORY_FLAG_TRACK`.
const MEMORY_FLAG_TRACK: c_int = 1 << 3;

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
            c"engine_ui_text_field".as_ptr(),
        )
    }
}

/// `FREE(ptr)`.
pub(crate) unsafe fn memory_free(ptr: *mut c_void) {
    // SAFETY: the caller passes what C would pass to `FREE`.
    unsafe {
        unified_memory_free(
            ptr,
            concat!(file!(), "\0").as_ptr().cast(),
            line!() as c_int,
            c"engine_ui_text_field".as_ptr(),
        );
    }
}
