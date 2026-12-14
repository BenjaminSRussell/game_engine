//! The scroll view widget from `src/engine/ui/widgets/scroll_view.c`, ported
//! to Rust. Every export keeps its C name and ABI (`scroll_view.h`). The
//! widget base (`widget.c`), the unified allocator and logger stay in C and
//! are called through [`c`]; the private layout, event and destroy functions
//! are installed in the widget's function table exactly as in C.
//!
//! A scroll view is a plain `Widget` whose `user_data` holds a
//! [`ScrollViewData`]. Its content widget is also its child, so destroying the
//! scroll view with `widget_destroy` destroys the content too.
//!
//! Deliberate differences from the C code (all where C dereferences NULL):
//! - the layout hook returns at once for a NULL widget;
//! - the event hook returns false for a NULL widget or a NULL event.
//!
//! Every other behaviour matches C, including the quirks:
//! - scrollbars always reserve `scrollbar_width` when enabled, and a
//!   direction with its scrollbar shown lays the content out with 1e9 of room;
//! - a wheel event scrolls (and is consumed) even past the end: the offset is
//!   only clamped by the next layout;
//! - `scroll_view_set_content` keeps pointing at a content widget that was
//!   since moved to another parent, and then does not remove it again;
//! - `fmaxf` / `fminf` come from the C library, so signed zeros come out as
//!   in C on each platform.
//!
//! Not matched: which NaN `scroll_view_scroll_by` keeps when both the offset
//! and the delta are NaN. C leaves that to the compiler (gcc keeps the
//! offset's for x and the delta's for y in the same function), and so does
//! Rust; the result is a NaN either way.
//!
//! The `ScrollViewData` allocation must be 16-byte aligned (its `Vec2` is);
//! the C code needs the same, and the unified allocator provides it.

#![allow(
    clippy::missing_safety_doc,
    reason = "every export mirrors a C function; the C header is the contract"
)]
#![allow(
    improper_ctypes,
    improper_ctypes_definitions,
    reason = "Vec2 and Vec4 carry a float32x4_t / __m128 member, which rustc calls \
              FFI-unsafe, but they mirror the C unions exactly; that is what fixes \
              the calling convention"
)]

mod c;
#[cfg(test)]
mod tests;
mod types;

pub use types::{
    BoxEdges, ScrollViewData, UIEvent, UIEventData, UIMouseEvent, Vec2, Vec4, Widget,
    WidgetEventFn, WidgetFn, WidgetLayoutFn, WidgetMeasureFn,
};

use c::clog;
use core::ffi::c_char;
use core::ptr;

/// `SCROLL_BAR_WIDTH`.
const SCROLL_BAR_WIDTH: f32 = 12.0;
/// `SCROLL_SENSITIVITY`: offset change per wheel step.
const SCROLL_SENSITIVITY: f32 = 20.0;
/// Room given to the content in a direction whose scrollbar is shown.
const UNBOUNDED: f32 = 1e9;

/// `UI_EVENT_MOUSE_WHEEL`.
const UI_EVENT_MOUSE_WHEEL: u32 = 8;
/// `UI_MODIFIER_SHIFT`.
const UI_MODIFIER_SHIFT: u32 = 1;

/// The scroll view's data, or NULL for a NULL widget or one without data.
unsafe fn data_of(widget: *const Widget) -> *mut ScrollViewData {
    if widget.is_null() {
        return ptr::null_mut();
    }
    // SAFETY: the caller passes NULL or a live widget.
    unsafe { (*widget).user_data.cast() }
}

/// `scroll_view_layout`: lays out the content and clamps the offset to it,
/// then moves the content to minus the offset.
unsafe extern "C" fn layout_impl(
    widget: *mut Widget,
    _available_width: f32,
    _available_height: f32,
) {
    // SAFETY: the widget table only holds this for a scroll view, whose
    // `user_data` is its data; `content` is a live widget.
    unsafe {
        // Deliberate: C dereferences a NULL widget.
        let data = data_of(widget);
        if data.is_null() || (*data).content.is_null() {
            return;
        }

        let viewport_w = (*widget).size.x();
        let viewport_h = (*widget).size.y();

        let mut content_view_w = viewport_w;
        let mut content_view_h = viewport_h;
        if (*data).show_v_scrollbar {
            content_view_w -= (*data).scrollbar_width;
        }
        if (*data).show_h_scrollbar {
            content_view_h -= (*data).scrollbar_width;
        }

        let child_avail_w = if (*data).show_h_scrollbar {
            UNBOUNDED
        } else {
            content_view_w
        };
        let child_avail_h = if (*data).show_v_scrollbar {
            UNBOUNDED
        } else {
            content_view_h
        };

        // C reads `data->content` again at each use; so does this.
        if let Some(layout) = (*(*data).content).layout {
            layout((*data).content, child_avail_w, child_avail_h);
        }

        let content_size = (*(*data).content).size;

        let max_scroll_x = c::fmaxf(0.0, content_size.x() - content_view_w);
        let max_scroll_y = c::fmaxf(0.0, content_size.y() - content_view_h);

        let x = c::fmaxf(0.0, c::fminf((*data).scroll_offset.x(), max_scroll_x));
        (*data).scroll_offset.set_x(x);
        let y = c::fmaxf(0.0, c::fminf((*data).scroll_offset.y(), max_scroll_y));
        (*data).scroll_offset.set_y(y);

        let new_pos = Vec2::new(-(*data).scroll_offset.x(), -(*data).scroll_offset.y());
        c::widget_set_position((*data).content, new_pos);
    }
}

/// `scroll_view_destroy`: frees the data. The content is a child, so
/// `widget_destroy` destroys it afterwards.
unsafe extern "C" fn destroy_impl(widget: *mut Widget) {
    // SAFETY: the widget table only holds this for a scroll view.
    unsafe {
        if !widget.is_null() && !(*widget).user_data.is_null() {
            c::memory_free((*widget).user_data);
            (*widget).user_data = ptr::null_mut();
        }
    }
}

/// `scroll_view_handle_event`: the wheel scrolls vertically, or horizontally
/// with Shift held. Returns true (consumed) when the offset changed.
unsafe extern "C" fn handle_event_impl(widget: *mut Widget, event: *mut UIEvent) -> bool {
    // SAFETY: the widget table only holds this for a scroll view; `event` is
    // NULL or a live event.
    unsafe {
        // Deliberate: C dereferences a NULL widget.
        let data = data_of(widget);
        if data.is_null() {
            return false;
        }
        // Deliberate: C dereferences a NULL event.
        if event.is_null() {
            return false;
        }

        if (*event).r#type == UI_EVENT_MOUSE_WHEEL {
            let delta = (*event).data.mouse.wheel_delta * SCROLL_SENSITIVITY;

            let old_offset = (*data).scroll_offset;

            if (*event).modifiers & UI_MODIFIER_SHIFT != 0 {
                let x = (*data).scroll_offset.x() - delta;
                (*data).scroll_offset.set_x(x);
            } else {
                let y = (*data).scroll_offset.y() - delta;
                (*data).scroll_offset.set_y(y);
            }

            // `!=` as in C: a NaN offset always counts as a change.
            if old_offset.x() != (*data).scroll_offset.x()
                || old_offset.y() != (*data).scroll_offset.y()
            {
                c::widget_invalidate_layout(widget);
                return true;
            }
        }

        false
    }
}

/// Creates a scroll view of the given size: a widget from `widget_create`
/// with a `ScrollViewData` (both scrollbars shown, 12 wide, offset zero) and
/// the scroll view's function table. Returns NULL when either allocation
/// fails.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn scroll_view_create(name: *const c_char, size: Vec2) -> *mut Widget {
    // SAFETY: `name` is NULL or a C string; `widget` is a fresh widget and
    // `data` a fresh allocation large enough for a ScrollViewData.
    unsafe {
        let widget = c::widget_create(name);
        if widget.is_null() {
            return ptr::null_mut();
        }

        let data = c::memory_alloc(size_of::<ScrollViewData>()).cast::<ScrollViewData>();
        if data.is_null() {
            clog!(ERROR, c"Failed to allocate scroll view data");
            c::widget_destroy(widget);
            return ptr::null_mut();
        }

        ptr::write_bytes(data, 0, 1);
        (*data).scrollbar_width = SCROLL_BAR_WIDTH;
        (*data).show_h_scrollbar = true;
        (*data).show_v_scrollbar = true;

        (*widget).user_data = data.cast();
        (*widget).layout = Some(layout_impl);
        (*widget).destroy = Some(destroy_impl);
        (*widget).handle_event = Some(handle_event_impl);

        c::widget_set_size(widget, size);

        widget
    }
}

/// Replaces the content: removes the old content from the scroll view's
/// children, then adds the new one (NULL leaves it empty).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn scroll_view_set_content(scroll_view: *mut Widget, content: *mut Widget) {
    // SAFETY: `scroll_view` is NULL or a live widget; `content` is NULL or a
    // live widget.
    unsafe {
        let data = data_of(scroll_view);
        if data.is_null() {
            return;
        }

        if !(*data).content.is_null() {
            c::widget_remove_child(scroll_view, (*data).content);
        }

        (*data).content = content;
        if !content.is_null() {
            c::widget_add_child(scroll_view, content);
        }
    }
}

/// Returns the content widget; NULL for NULL or a widget without data.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn scroll_view_get_content(scroll_view: *const Widget) -> *mut Widget {
    // SAFETY: `scroll_view` is NULL or a live widget.
    unsafe {
        let data = data_of(scroll_view);
        if data.is_null() {
            return ptr::null_mut();
        }
        (*data).content
    }
}

/// Sets the scroll offset (unclamped until the next layout); on a change,
/// invalidates the layout.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn scroll_view_set_scroll_offset(scroll_view: *mut Widget, offset: Vec2) {
    // SAFETY: `scroll_view` is NULL or a live widget.
    unsafe {
        let data = data_of(scroll_view);
        if data.is_null() {
            return;
        }

        if (*data).scroll_offset.x() != offset.x() || (*data).scroll_offset.y() != offset.y() {
            (*data).scroll_offset = offset;
            c::widget_invalidate_layout(scroll_view);
        }
    }
}

/// Returns the scroll offset; zero for NULL or a widget without data.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn scroll_view_get_scroll_offset(scroll_view: *const Widget) -> Vec2 {
    // SAFETY: `scroll_view` is NULL or a live widget.
    unsafe {
        let data = data_of(scroll_view);
        if data.is_null() {
            return Vec2::new(0.0, 0.0);
        }
        (*data).scroll_offset
    }
}

/// Shows or hides each scrollbar; on a change, invalidates the layout.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn scroll_view_set_show_scrollbars(
    scroll_view: *mut Widget,
    horizontal: bool,
    vertical: bool,
) {
    // SAFETY: `scroll_view` is NULL or a live widget.
    unsafe {
        let data = data_of(scroll_view);
        if data.is_null() {
            return;
        }

        if (*data).show_h_scrollbar != horizontal || (*data).show_v_scrollbar != vertical {
            (*data).show_h_scrollbar = horizontal;
            (*data).show_v_scrollbar = vertical;
            c::widget_invalidate_layout(scroll_view);
        }
    }
}

/// Writes whether each scrollbar is shown through the non-NULL pointers;
/// writes nothing for NULL or a widget without data.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn scroll_view_get_show_scrollbars(
    scroll_view: *const Widget,
    horizontal: *mut bool,
    vertical: *mut bool,
) {
    // SAFETY: `scroll_view` is NULL or a live widget; the out pointers are
    // NULL or writable.
    unsafe {
        let data = data_of(scroll_view);
        if data.is_null() {
            return;
        }

        if !horizontal.is_null() {
            *horizontal = (*data).show_h_scrollbar;
        }
        if !vertical.is_null() {
            *vertical = (*data).show_v_scrollbar;
        }
    }
}

/// Same as `scroll_view_set_scroll_offset`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn scroll_view_scroll_to(scroll_view: *mut Widget, position: Vec2) {
    // SAFETY: forwarded unchanged.
    unsafe { scroll_view_set_scroll_offset(scroll_view, position) }
}

/// Adds `delta` to the scroll offset (from zero for NULL or a widget without
/// data, which then ignores the set).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn scroll_view_scroll_by(scroll_view: *mut Widget, delta: Vec2) {
    // SAFETY: forwarded unchanged.
    unsafe {
        let mut current = scroll_view_get_scroll_offset(scroll_view);
        current.set_x(current.x() + delta.x());
        current.set_y(current.y() + delta.y());
        scroll_view_set_scroll_offset(scroll_view, current);
    }
}
