//! The single-line text field widget from `src/engine/ui/widgets/text_field.c`,
//! ported to Rust. Every export keeps its C name and ABI (`text_field.h`). The
//! widget base (`widget.c`) and the unified allocator stay in C and are called
//! through [`c`]; the private destroy, render and event functions are installed
//! in the widget's function table exactly as in C, and the per-widget state is
//! the same `TextFieldData` block (same size, same allocator calls) in
//! `Widget::user_data`.
//!
//! The text buffer is handled byte for byte as in C: it grows to
//! `max(capacity * 2, needed)` with a fresh `memory_alloc`, a `strcpy` of the
//! old text and a `FREE` of the old buffer; inserts and deletes are the same
//! `memmove`s, so even the bytes past the terminator match. All length and
//! capacity arithmetic is `uint32_t` (wrapping) where C's is.
//!
//! Deliberate differences from the C code (all where C would crash or read
//! freed memory):
//! - A NULL `widget` passed to any export, or a NULL widget or event passed to
//!   the installed `handle_event` / `destroy`, is ignored (getters return NULL
//!   or 0, `handle_event` returns false). C dereferenced it.
//! - If growing the buffer fails, C stores the NULL buffer and then writes
//!   through it. The port keeps the same allocator calls and stored state
//!   (old buffer freed, `text` NULL, capacity raised) but skips the write, so
//!   the edit is dropped; `text_field_set_text` then also leaves `length`,
//!   the cursor and the dirty flags alone.
//! - `text_field_set_placeholder` copies the new placeholder before freeing the
//!   old one, so passing the field's own placeholder back in is safe (C freed
//!   it, then copied the freed string).
//! - `text_field_set_text` copies with `memmove`, so a source that overlaps
//!   the field's own buffer (for example `text_field_get_text` plus an offset)
//!   is safe; C's `strcpy` is undefined there.
//! - A typed character is printable when it is in `0x20..=0x7E`, which is what
//!   C's `isprint` gives in the "C" locale. C passed a plain `char`, so a
//!   negative value was undefined behaviour; the port treats every byte above
//!   0x7E as not printable.
//!
//! Every other behaviour matches C, including the quirks: the placeholder is a
//! libc `strdup` copy released with `FREE`; `text_field_set_text` clamps the
//! cursor but not the selection; Backspace and Delete mark the widget dirty
//! even when nothing is deleted; Enter is consumed without effect; a mouse
//! press inside the widget requests focus and is consumed whether or not focus
//! was granted; the functions trust that `user_data` is a `TextFieldData`.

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
    BoxEdges, TextFieldData, UIEvent, UIEventData, UIKeyboardEvent, UIMouseEvent, Vec2, Vec4,
    Widget, WidgetEventFn, WidgetFn, WidgetLayoutFn, WidgetMeasureFn,
};

use core::ffi::{CStr, c_char, c_void};
use core::ptr;

const UI_EVENT_MOUSE_DOWN: u32 = 3;
const UI_EVENT_KEY_DOWN: u32 = 9;
const UI_EVENT_KEY_PRESS: u32 = 11;

// Key codes (GLFW values, as in text_field.c).
const KEY_ENTER: u32 = 257;
const KEY_BACKSPACE: u32 = 259;
const KEY_DELETE: u32 = 261;
const KEY_RIGHT: u32 = 262;
const KEY_LEFT: u32 = 263;
const KEY_HOME: u32 = 268;
const KEY_END: u32 = 269;

/// `INITIAL_BUFFER_CAPACITY`.
const INITIAL_BUFFER_CAPACITY: u32 = 64;

/// `strlen`.
unsafe fn c_strlen(s: *const c_char) -> usize {
    // SAFETY: the caller passes a NUL-terminated string.
    unsafe { CStr::from_ptr(s) }.to_bytes().len()
}

/// `ensure_capacity`: grows the buffer to `max(capacity * 2, required)`.
unsafe fn ensure_capacity(data: *mut TextFieldData, required_capacity: u32) {
    // SAFETY: the caller passes a live TextFieldData whose `text` is NULL or a
    // NUL-terminated buffer.
    unsafe {
        if required_capacity > (*data).buffer_capacity {
            let mut new_capacity = (*data).buffer_capacity.wrapping_mul(2);
            if new_capacity < required_capacity {
                new_capacity = required_capacity;
            }

            let new_text = c::memory_alloc(new_capacity as usize).cast::<c_char>();
            if !(*data).text.is_null() {
                if !new_text.is_null() {
                    // strcpy(new_text, data->text)
                    let n = c_strlen((*data).text) + 1;
                    ptr::copy_nonoverlapping((*data).text, new_text, n);
                }
                c::memory_free((*data).text.cast());
            } else if !new_text.is_null() {
                *new_text = 0;
            }

            (*data).text = new_text;
            (*data).buffer_capacity = new_capacity;
        }
    }
}

/// `insert_char`: inserts `ch` at the cursor and moves the cursor past it.
unsafe fn insert_char(data: *mut TextFieldData, ch: c_char) {
    // SAFETY: live TextFieldData; `cursor_pos <= length < buffer_capacity`.
    unsafe {
        ensure_capacity(data, (*data).length.wrapping_add(2));
        let text = (*data).text;
        if text.is_null() {
            return; // C wrote through the NULL buffer here.
        }
        let pos = (*data).cursor_pos as usize;
        let tail = ((*data).length - (*data).cursor_pos + 1) as usize;
        ptr::copy(text.add(pos), text.add(pos + 1), tail);
        *text.add(pos) = ch;
        (*data).length = (*data).length.wrapping_add(1);
        (*data).cursor_pos = (*data).cursor_pos.wrapping_add(1);
    }
}

/// `insert_text`: inserts a C string at the cursor and moves the cursor past
/// it.
unsafe fn insert_text(data: *mut TextFieldData, src: *const c_char) {
    if src.is_null() {
        return;
    }
    // SAFETY: live TextFieldData; `src` is a C string outside the buffer.
    unsafe {
        let len = c_strlen(src);
        ensure_capacity(
            data,
            ((*data).length as usize).wrapping_add(len).wrapping_add(1) as u32,
        );
        let text = (*data).text;
        if text.is_null() {
            return; // C wrote through the NULL buffer here.
        }
        let pos = (*data).cursor_pos as usize;
        let tail = ((*data).length - (*data).cursor_pos + 1) as usize;
        ptr::copy(text.add(pos), text.add(pos + len), tail);
        ptr::copy_nonoverlapping(src, text.add(pos), len);
        (*data).length = (*data).length.wrapping_add(len as u32);
        (*data).cursor_pos = (*data).cursor_pos.wrapping_add(len as u32);
    }
}

/// `delete_char_before` (Backspace).
unsafe fn delete_char_before(data: *mut TextFieldData) {
    // SAFETY: live TextFieldData with a buffer.
    unsafe {
        if (*data).cursor_pos > 0 && !(*data).text.is_null() {
            let text = (*data).text;
            let pos = (*data).cursor_pos as usize;
            let tail = ((*data).length - (*data).cursor_pos + 1) as usize;
            ptr::copy(text.add(pos), text.add(pos - 1), tail);
            (*data).length -= 1;
            (*data).cursor_pos -= 1;
        }
    }
}

/// `delete_char_at` (Delete).
unsafe fn delete_char_at(data: *mut TextFieldData) {
    // SAFETY: live TextFieldData with a buffer.
    unsafe {
        if (*data).cursor_pos < (*data).length && !(*data).text.is_null() {
            let text = (*data).text;
            let pos = (*data).cursor_pos as usize;
            let tail = ((*data).length - (*data).cursor_pos) as usize;
            ptr::copy(text.add(pos + 1), text.add(pos), tail);
            (*data).length -= 1;
        }
    }
}

/// `widget->dirty = true; widget->needs_redraw = true;`
unsafe fn mark_dirty(widget: *mut Widget) {
    // SAFETY: the caller passes a live widget.
    unsafe {
        (*widget).dirty = true;
        (*widget).needs_redraw = true;
    }
}

/// The field's `TextFieldData`, or NULL for a NULL widget.
unsafe fn data_of(widget: *const Widget) -> *mut TextFieldData {
    if widget.is_null() {
        return ptr::null_mut();
    }
    // SAFETY: the caller passes a live widget.
    unsafe { (*widget).user_data.cast() }
}

/// `isprint` in the "C" locale.
fn is_print(ch: c_char) -> bool {
    (0x20..=0x7E).contains(&(ch as i32))
}

/// `text_field_destroy`: frees the buffer, the placeholder and the data
/// block. The base widget is freed by the caller (`widget_destroy`).
unsafe extern "C" fn destroy_impl(widget: *mut Widget) {
    if widget.is_null() {
        return;
    }
    // SAFETY: the widget table only holds this for a text field.
    unsafe {
        let data = (*widget).user_data.cast::<TextFieldData>();
        if !data.is_null() {
            if !(*data).text.is_null() {
                c::memory_free((*data).text.cast());
            }
            if !(*data).placeholder.is_null() {
                c::memory_free((*data).placeholder.cast());
            }
            c::memory_free(data.cast());
            (*widget).user_data = ptr::null_mut();
        }
    }
}

/// `text_field_render`: an empty stub in C too.
unsafe extern "C" fn render_impl(_widget: *mut Widget) {}

/// `text_field_handle_event`.
unsafe extern "C" fn handle_event_impl(widget: *mut Widget, event: *mut UIEvent) -> bool {
    if widget.is_null() || event.is_null() {
        return false;
    }
    // SAFETY: the widget table only holds this for a text field; `event` is a
    // live event.
    unsafe {
        let data = (*widget).user_data.cast::<TextFieldData>();
        if data.is_null() {
            return false;
        }

        match (*event).r#type {
            UI_EVENT_MOUSE_DOWN => {
                if c::widget_contains_point(widget, (*event).data.mouse.position) {
                    c::widget_request_focus(widget);
                    // TODO in C: place the cursor from the click position.
                    return true;
                }
            }
            UI_EVENT_KEY_DOWN => {
                if !(*widget).focused {
                    return false;
                }
                match (*event).data.keyboard.key_code {
                    KEY_LEFT => {
                        if (*data).cursor_pos > 0 {
                            (*data).cursor_pos -= 1;
                            mark_dirty(widget);
                        }
                        return true;
                    }
                    KEY_RIGHT => {
                        if (*data).cursor_pos < (*data).length {
                            (*data).cursor_pos += 1;
                            mark_dirty(widget);
                        }
                        return true;
                    }
                    KEY_HOME => {
                        (*data).cursor_pos = 0;
                        mark_dirty(widget);
                        return true;
                    }
                    KEY_END => {
                        (*data).cursor_pos = (*data).length;
                        mark_dirty(widget);
                        return true;
                    }
                    KEY_BACKSPACE => {
                        delete_char_before(data);
                        mark_dirty(widget);
                        return true;
                    }
                    KEY_DELETE => {
                        delete_char_at(data);
                        mark_dirty(widget);
                        return true;
                    }
                    KEY_ENTER => return true,
                    _ => {}
                }
            }
            UI_EVENT_KEY_PRESS => {
                if !(*widget).focused {
                    return false;
                }
                let ch = (*event).data.keyboard.character;
                if is_print(ch) {
                    insert_char(data, ch);
                    mark_dirty(widget);
                    return true;
                }
            }
            _ => {}
        }
        false
    }
}

/// `text_field_create`: a focusable 200x30 field holding a copy of
/// `initial_text` (may be NULL) with the cursor at its end. Returns NULL when
/// any allocation fails, after releasing what was allocated.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn text_field_create(
    name: *const c_char,
    initial_text: *const c_char,
) -> *mut Widget {
    // SAFETY: `name` and `initial_text` are NULL or C strings; every pointer
    // used below was just allocated and checked.
    unsafe {
        let widget = c::widget_create(name);
        if widget.is_null() {
            return ptr::null_mut();
        }

        let data = c::memory_alloc(size_of::<TextFieldData>()).cast::<TextFieldData>();
        if data.is_null() {
            c::widget_destroy(widget);
            return ptr::null_mut();
        }

        (*data).buffer_capacity = INITIAL_BUFFER_CAPACITY;
        (*data).text = c::memory_alloc((*data).buffer_capacity as usize).cast();
        if (*data).text.is_null() {
            c::memory_free(data.cast());
            c::widget_destroy(widget);
            return ptr::null_mut();
        }

        *(*data).text = 0;
        (*data).length = 0;
        (*data).cursor_pos = 0;
        (*data).selection_start = 0;
        (*data).selection_end = 0;
        (*data).placeholder = ptr::null_mut();

        if !initial_text.is_null() {
            insert_text(data, initial_text);
            (*data).cursor_pos = (*data).length;
        } else {
            (*data).cursor_pos = 0;
        }

        (*widget).user_data = data.cast::<c_void>();

        (*widget).destroy = Some(destroy_impl);
        (*widget).render = Some(render_impl);
        (*widget).handle_event = Some(handle_event_impl);

        (*widget).focusable = true;
        (*widget).hoverable = true;
        c::widget_set_size(widget, Vec2::new(200.0, 30.0));
        c::widget_set_background_color(widget, Vec4::new(0.2, 0.2, 0.2, 1.0));
        c::widget_set_border_color(widget, Vec4::new(0.5, 0.5, 0.5, 1.0));
        c::widget_set_border_width(widget, 1.0);
        c::widget_set_padding(
            widget,
            BoxEdges {
                top: 5.0,
                right: 5.0,
                bottom: 5.0,
                left: 5.0,
            },
        );

        widget
    }
}

/// `text_field_set_text`: replaces the text (NULL clears it) and clamps the
/// cursor to the new length. The selection is left as it was.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn text_field_set_text(widget: *mut Widget, text: *const c_char) {
    // SAFETY: `widget` is NULL or a live text field; `text` is NULL or a C
    // string.
    unsafe {
        let data = data_of(widget);
        if data.is_null() {
            return;
        }

        if !text.is_null() {
            let len = c_strlen(text);
            if len + 1 > (*data).buffer_capacity as usize {
                ensure_capacity(data, (len as u32).wrapping_add(1));
            }
            if (*data).text.is_null() {
                return; // C strcpy'd into the NULL buffer here.
            }
            // strcpy(data->text, text), overlap-safe.
            ptr::copy(text, (*data).text, len + 1);
            (*data).length = len as u32;

            if (*data).cursor_pos > (*data).length {
                (*data).cursor_pos = (*data).length;
            }
        } else {
            if (*data).text.is_null() {
                return; // C wrote through the NULL buffer here.
            }
            *(*data).text = 0;
            (*data).length = 0;
            (*data).cursor_pos = 0;
        }

        mark_dirty(widget);
    }
}

/// `text_field_get_text`: the field's own buffer (not a copy), or NULL when
/// the widget has no text field data.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn text_field_get_text(widget: *const Widget) -> *const c_char {
    // SAFETY: `widget` is NULL or a live text field.
    unsafe {
        let data = data_of(widget);
        if data.is_null() {
            return ptr::null();
        }
        (*data).text
    }
}

/// `text_field_set_placeholder`: stores a `strdup` copy (NULL clears it).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn text_field_set_placeholder(
    widget: *mut Widget,
    placeholder: *const c_char,
) {
    // SAFETY: `widget` is NULL or a live text field; `placeholder` is NULL or
    // a C string.
    unsafe {
        let data = data_of(widget);
        if data.is_null() {
            return;
        }

        // Copied before the old one is freed (see the crate docs).
        let copy = if placeholder.is_null() {
            ptr::null_mut()
        } else {
            c::strdup(placeholder)
        };
        if !(*data).placeholder.is_null() {
            c::memory_free((*data).placeholder.cast());
        }
        (*data).placeholder = copy;

        mark_dirty(widget);
    }
}

/// `text_field_set_cursor_position`: ignored when `position` is past the end.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn text_field_set_cursor_position(widget: *mut Widget, position: u32) {
    // SAFETY: `widget` is NULL or a live text field.
    unsafe {
        let data = data_of(widget);
        if data.is_null() {
            return;
        }
        if position <= (*data).length {
            (*data).cursor_pos = position;
            mark_dirty(widget);
        }
    }
}

/// `text_field_get_cursor_position`: 0 when the widget has no data.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn text_field_get_cursor_position(widget: *const Widget) -> u32 {
    // SAFETY: `widget` is NULL or a live text field.
    unsafe {
        let data = data_of(widget);
        if data.is_null() {
            return 0;
        }
        (*data).cursor_pos
    }
}

/// `text_field_select_range`: stored only when both ends are within the
/// text (`start > end` is accepted, as in C).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn text_field_select_range(widget: *mut Widget, start: u32, end: u32) {
    // SAFETY: `widget` is NULL or a live text field.
    unsafe {
        let data = data_of(widget);
        if data.is_null() {
            return;
        }
        if start <= (*data).length && end <= (*data).length {
            (*data).selection_start = start;
            (*data).selection_end = end;
            mark_dirty(widget);
        }
    }
}
