//! Stand-ins for the C functions the crate calls, for `cargo test`. They
//! follow `widget.c` closely enough for the unit tests and record what the
//! tests check, per thread (tests run on several threads).

#![allow(improper_ctypes_definitions)]

use core::cell::{Cell, RefCell};
use core::ffi::{CStr, c_char, c_int, c_void};
use core::mem::size_of;

use engine_math::ffi::CVec4;

use crate::widget::{CVec2, Widget};

thread_local! {
    pub(crate) static FAIL_ALLOC: Cell<bool> = const { Cell::new(false) };
    pub(crate) static FAIL_WIDGET_CREATE: Cell<bool> = const { Cell::new(false) };
    pub(crate) static LIVE_ALLOCS: Cell<i64> = const { Cell::new(0) };
    pub(crate) static REDRAWS: Cell<u32> = const { Cell::new(0) };
    pub(crate) static SET_SIZES: RefCell<Vec<(f32, f32)>> = const { RefCell::new(Vec::new()) };
    pub(crate) static LOGS: RefCell<Vec<(c_int, String)>> = const { RefCell::new(Vec::new()) };
}

#[unsafe(no_mangle)]
extern "C" fn unified_memory_alloc(
    size: usize,
    _strategy: c_int,
    _flags: c_int,
    _file: *const c_char,
    _line: c_int,
    _function: *const c_char,
) -> *mut c_void {
    if FAIL_ALLOC.get() {
        return core::ptr::null_mut();
    }
    LIVE_ALLOCS.set(LIVE_ALLOCS.get() + 1);
    // SAFETY: plain allocation; 16-byte aligned on the 64-bit test hosts.
    unsafe { libc::malloc(size) }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn unified_memory_free(
    ptr: *mut c_void,
    _file: *const c_char,
    _line: c_int,
    _function: *const c_char,
) {
    if !ptr.is_null() {
        LIVE_ALLOCS.set(LIVE_ALLOCS.get() - 1);
    }
    // SAFETY: `ptr` came from unified_memory_alloc above.
    unsafe { libc::free(ptr) };
}

/// Non-variadic stand-in: records the level and the format string.
#[unsafe(no_mangle)]
unsafe extern "C" fn unified_logger_log(
    level: c_int,
    _category: c_int,
    _file: *const c_char,
    _line: c_int,
    _function: *const c_char,
    format: *const c_char,
) {
    // SAFETY: the crate passes NUL-terminated literals.
    let f = unsafe { CStr::from_ptr(format) }
        .to_string_lossy()
        .into_owned();
    LOGS.with_borrow_mut(|l| l.push((level, f)));
}

/// `widget_create` + `widget_init` from `widget.c`.
#[unsafe(no_mangle)]
unsafe extern "C" fn widget_create(name: *const c_char) -> *mut Widget {
    if FAIL_WIDGET_CREATE.get() {
        return core::ptr::null_mut();
    }
    let w = unified_memory_alloc(
        size_of::<Widget>(),
        0,
        0,
        core::ptr::null(),
        0,
        core::ptr::null(),
    )
    .cast::<Widget>();
    if w.is_null() {
        return w;
    }
    // SAFETY: `w` has room for a Widget; all-zero is a valid Widget (NULL
    // pointers, false, None), and the fields are then set as widget_init does.
    unsafe {
        core::ptr::write_bytes(w, 0, 1);
        let w = &mut *w;
        w.id = 7;
        w.name = crate::c::strdup(name);
        w.visible = true;
        w.enabled = true;
        w.hoverable = true;
        w.max_size = CVec2::new(f32::MAX, f32::MAX);
        w.border_color = CVec4 {
            e: [0.0, 0.0, 0.0, 1.0],
        };
        w.text_color = CVec4 { e: [1.0; 4] };
        w.opacity = 1.0;
        w.focus_navigation = 1;
        w.dirty = true;
        w.needs_layout = true;
        w.needs_redraw = true;
    }
    w
}

#[unsafe(no_mangle)]
unsafe extern "C" fn widget_get_size(widget: *const Widget) -> CVec2 {
    // SAFETY: the crate passes a live widget or NULL.
    match unsafe { widget.as_ref() } {
        Some(w) => w.size,
        None => CVec2::new(0.0, 0.0),
    }
}

/// `widget_set_size` from `widget.c`: clamps to min/max.
#[unsafe(no_mangle)]
unsafe extern "C" fn widget_set_size(widget: *mut Widget, size: CVec2) {
    SET_SIZES.with_borrow_mut(|s| s.push((size.x(), size.y())));
    // SAFETY: the crate passes a live widget or NULL.
    let Some(w) = (unsafe { widget.as_mut() }) else {
        return;
    };
    let x = w.min_size.x().max(w.max_size.x().min(size.x()));
    let y = w.min_size.y().max(w.max_size.y().min(size.y()));
    w.size = CVec2::new(x, y);
    w.needs_layout = true;
}

#[unsafe(no_mangle)]
unsafe extern "C" fn widget_is_visible(widget: *const Widget) -> bool {
    // SAFETY: the crate passes a live widget or NULL.
    unsafe { widget.as_ref() }.is_some_and(|w| w.visible)
}

#[unsafe(no_mangle)]
unsafe extern "C" fn widget_invalidate_redraw(widget: *mut Widget) {
    REDRAWS.set(REDRAWS.get() + 1);
    // SAFETY: the crate passes a live widget or NULL.
    if let Some(w) = unsafe { widget.as_mut() } {
        w.needs_redraw = true;
        w.dirty = true;
    }
}
