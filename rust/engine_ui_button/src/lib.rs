//! The button widget from `src/engine/ui/widgets/button.c`, ported to Rust.
//! Every export keeps its C name and ABI (`button.h`). The widget base and
//! the UI event helpers (`widget.c`), the unified allocator and logger stay
//! in C and are called through [`c`]; the private render, event and destroy
//! functions are installed in the widget's function table exactly as in C.
//!
//! Deliberate differences from the C code:
//! - `button_set_label` copies the new label before freeing the old one, so
//!   passing the button's own `label` back in is safe (C freed it, then
//!   copied the freed string).
//! - The destroy and event entries return (the event entry false) on a NULL
//!   widget, and the event entry on a NULL event, where C dereferences them
//!   and crashes.
//!
//! Every other behaviour matches C, including the quirks: the render entry
//! draws nothing (C only picks colours into unused locals); a left press
//! asks for focus and then sets `PRESSED`, so with a focusable button the
//! state ends `PRESSED` even though focusing set `FOCUSED` first; a release
//! only counts while the state is still `PRESSED`; `on_click` runs before the
//! `MOUSE_CLICK` event is emitted, and its return value is ignored; there is
//! no `button_destroy` (callers use `widget_destroy`, which calls the destroy
//! entry and frees the rest).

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
    BoxEdges, Button, UIEvent, UIEventCallback, UIEventData, UIMouseEvent, Vec2, Vec4, Widget,
    WidgetEventFn, WidgetFn, WidgetLayoutFn, WidgetMeasureFn,
};

use core::ffi::{c_char, c_void};
use core::ptr;

const WIDGET_STATE_NORMAL: u32 = 0;
const WIDGET_STATE_HOVER: u32 = 1;
const WIDGET_STATE_PRESSED: u32 = 2;
const WIDGET_STATE_DISABLED: u32 = 4;

const UI_EVENT_MOUSE_ENTER: u32 = 1;
const UI_EVENT_MOUSE_LEAVE: u32 = 2;
const UI_EVENT_MOUSE_DOWN: u32 = 3;
const UI_EVENT_MOUSE_UP: u32 = 4;
const UI_EVENT_MOUSE_CLICK: u32 = 6;

const UI_MOUSE_BUTTON_LEFT: u32 = 1;

/// `button_destroy_impl`: frees the label.
unsafe extern "C" fn destroy_impl(widget: *mut Widget) {
    if widget.is_null() {
        return;
    }
    let button = widget.cast::<Button>();
    // SAFETY: the widget table only holds this for a button; `label` is NULL
    // or a `strdup` copy.
    unsafe {
        if !(*button).label.is_null() {
            c::free((*button).label.cast());
            (*button).label = ptr::null_mut();
        }
    }
}

/// `button_render_impl`: C picks the state's colours into locals it never
/// uses (the draw call is a commented-out log line), so this does nothing.
unsafe extern "C" fn render_impl(_widget: *mut Widget) {}

/// `button_handle_event_impl`.
unsafe extern "C" fn handle_event_impl(widget: *mut Widget, event: *mut UIEvent) -> bool {
    // Deliberate: C dereferences both without a check.
    if widget.is_null() || event.is_null() {
        return false;
    }
    let button = widget.cast::<Button>();
    // SAFETY: the widget table only holds this for a button; `event` is a
    // live event. Fields are re-read after every call out to C, because the
    // callee may change them (the C code reads them through the pointer too).
    unsafe {
        if !(*widget).enabled || !(*widget).visible {
            return false;
        }
        let mut handled = false;
        // A case whose guard fails falls through to `_`, like the C `if`
        // inside each `case`.
        match (*event).r#type {
            UI_EVENT_MOUSE_ENTER
                if (*widget).state != WIDGET_STATE_PRESSED
                    && (*widget).state != WIDGET_STATE_DISABLED =>
            {
                c::widget_set_state(widget, WIDGET_STATE_HOVER);
                c::widget_invalidate_redraw(widget);
                handled = true;
            }
            UI_EVENT_MOUSE_LEAVE if (*widget).state != WIDGET_STATE_DISABLED => {
                c::widget_set_state(widget, WIDGET_STATE_NORMAL);
                c::widget_invalidate_redraw(widget);
                handled = true;
            }
            UI_EVENT_MOUSE_DOWN if (*event).data.mouse.button == UI_MOUSE_BUTTON_LEFT => {
                c::widget_request_focus(widget);
                c::widget_set_state(widget, WIDGET_STATE_PRESSED);
                c::widget_invalidate_redraw(widget);
                handled = true;
            }
            UI_EVENT_MOUSE_UP
                if (*event).data.mouse.button == UI_MOUSE_BUTTON_LEFT
                    && (*widget).state == WIDGET_STATE_PRESSED =>
            {
                if c::widget_contains_point(widget, (*event).data.mouse.position) {
                    if let Some(on_click) = (*button).on_click {
                        on_click(widget, event, (*button).on_click_user_data);
                    }
                    // Re-read: `on_click` may have moved the event.
                    let click = c::ui_event_create_mouse(
                        UI_EVENT_MOUSE_CLICK,
                        (*event).data.mouse.position,
                        UI_MOUSE_BUTTON_LEFT,
                    );
                    if !click.is_null() {
                        c::widget_emit_event(widget, click);
                        c::ui_event_destroy(click);
                    }
                    c::widget_set_state(widget, WIDGET_STATE_HOVER);
                } else {
                    c::widget_set_state(widget, WIDGET_STATE_NORMAL);
                }
                c::widget_invalidate_redraw(widget);
                handled = true;
            }
            _ => {}
        }
        handled
    }
}

/// `strdup(s)` for a non-NULL `s`, else NULL.
unsafe fn dup_or_null(s: *const c_char) -> *mut c_char {
    if s.is_null() {
        ptr::null_mut()
    } else {
        // SAFETY: `s` is a C string.
        unsafe { c::strdup(s) }
    }
}

/// Creates a button: `widget_init` on a fresh allocation, the button's
/// function table, a copy of `label` and the default colours. Returns NULL
/// when the allocation or `widget_init` fails.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn button_create(name: *const c_char, label: *const c_char) -> *mut Button {
    // SAFETY: `name` and `label` are NULL or C strings; every write below is
    // into the new allocation, which is large enough for a Button.
    unsafe {
        let button = c::memory_alloc(size_of::<Button>()).cast::<Button>();
        if button.is_null() {
            c::log_ui_error(c"Failed to allocate button");
            return ptr::null_mut();
        }

        if !c::widget_init(&raw mut (*button).widget, name) {
            c::memory_free(button.cast());
            return ptr::null_mut();
        }

        (*button).widget.destroy = Some(destroy_impl);
        (*button).widget.render = Some(render_impl);
        (*button).widget.handle_event = Some(handle_event_impl);

        (*button).label = dup_or_null(label);
        (*button).on_click = None;
        (*button).on_click_user_data = ptr::null_mut();

        (*button).normal_color = Vec4::new(0.2, 0.2, 0.2, 1.0);
        (*button).hover_color = Vec4::new(0.3, 0.3, 0.3, 1.0);
        (*button).pressed_color = Vec4::new(0.1, 0.1, 0.1, 1.0);
        (*button).disabled_color = Vec4::new(0.1, 0.1, 0.1, 0.5);

        (*button).normal_text_color = Vec4::new(1.0, 1.0, 1.0, 1.0);
        (*button).hover_text_color = Vec4::new(1.0, 1.0, 1.0, 1.0);
        (*button).pressed_text_color = Vec4::new(0.8, 0.8, 0.8, 1.0);
        (*button).disabled_text_color = Vec4::new(0.5, 0.5, 0.5, 0.5);

        (*button).widget.background_color = (*button).normal_color;
        (*button).widget.focusable = true;

        button
    }
}

/// Replaces the label with a copy of `label` (NULL clears it) and marks the
/// widget dirty and for redraw.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn button_set_label(button: *mut Button, label: *const c_char) {
    if button.is_null() {
        return;
    }
    // SAFETY: `button` is a live button; `label` is NULL or a C string.
    unsafe {
        // Deliberate: copy first, so `label == button->label` is safe.
        let copy = dup_or_null(label);
        if !(*button).label.is_null() {
            c::free((*button).label.cast());
        }
        (*button).label = copy;
        (*button).widget.dirty = true;
        c::widget_invalidate_redraw(&raw mut (*button).widget);
    }
}

/// Sets the click callback and its user data.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn button_set_on_click(
    button: *mut Button,
    callback: UIEventCallback,
    user_data: *mut c_void,
) {
    if button.is_null() {
        return;
    }
    // SAFETY: `button` is a live button.
    unsafe {
        (*button).on_click = callback;
        (*button).on_click_user_data = user_data;
    }
}

/// Sets the background colours per state; in the `NORMAL` state the widget's
/// background takes the new normal colour at once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn button_set_colors(
    button: *mut Button,
    normal: Vec4,
    hover: Vec4,
    pressed: Vec4,
    disabled: Vec4,
) {
    if button.is_null() {
        return;
    }
    // SAFETY: `button` is a live button.
    unsafe {
        (*button).normal_color = normal;
        (*button).hover_color = hover;
        (*button).pressed_color = pressed;
        (*button).disabled_color = disabled;
        if (*button).widget.state == WIDGET_STATE_NORMAL {
            (*button).widget.background_color = normal;
        }
        c::widget_invalidate_redraw(&raw mut (*button).widget);
    }
}

/// Sets the text colours per state.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn button_set_text_colors(
    button: *mut Button,
    normal: Vec4,
    hover: Vec4,
    pressed: Vec4,
    disabled: Vec4,
) {
    if button.is_null() {
        return;
    }
    // SAFETY: `button` is a live button.
    unsafe {
        (*button).normal_text_color = normal;
        (*button).hover_text_color = hover;
        (*button).pressed_text_color = pressed;
        (*button).disabled_text_color = disabled;
        c::widget_invalidate_redraw(&raw mut (*button).widget);
    }
}
