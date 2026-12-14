//! The C functions the combo box calls. They stay in C: the widget base
//! (`src/engine/ui/widgets/widget.c`), the unified allocator, and the C
//! library string functions (the items are `strdup` copies freed with `free`,
//! exactly as in C).

use core::ffi::{c_char, c_int, c_void};

use crate::types::{UIEventCallback, Vec2, Widget};

unsafe extern "C" {
    pub(crate) fn widget_create(name: *const c_char) -> *mut Widget;
    pub(crate) fn widget_destroy(widget: *mut Widget);
    pub(crate) fn widget_add_child(parent: *mut Widget, child: *mut Widget);
    pub(crate) fn widget_remove_child(parent: *mut Widget, child: *mut Widget);
    pub(crate) fn widget_set_position(widget: *mut Widget, position: Vec2);
    pub(crate) fn widget_set_size(widget: *mut Widget, size: Vec2);
    pub(crate) fn widget_set_text(widget: *mut Widget, text: *const c_char);
    pub(crate) fn widget_set_visible(widget: *mut Widget, visible: bool);
    pub(crate) fn widget_add_event_handler(
        widget: *mut Widget,
        event_type: u32,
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
    /// `memory_realloc` expands to it.
    pub(crate) fn unified_memory_realloc(
        ptr: *mut c_void,
        new_size: usize,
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
            c"ui_combobox".as_ptr(),
        )
    }
}

/// `memory_realloc(ptr, size)`.
pub(crate) unsafe fn memory_realloc(ptr: *mut c_void, size: usize) -> *mut c_void {
    // SAFETY: the caller passes a pointer from `memory_alloc` (or NULL).
    unsafe {
        unified_memory_realloc(
            ptr,
            size,
            MEMORY_FLAG_TRACK,
            concat!(file!(), "\0").as_ptr().cast(),
            line!() as c_int,
            c"ui_combobox".as_ptr(),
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
            c"ui_combobox".as_ptr(),
        );
    }
}
