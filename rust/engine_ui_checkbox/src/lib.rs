//! The checkbox widget from `src/engine/ui/widgets/checkbox.c`, ported to
//! Rust. Every export keeps its C name and ABI (`checkbox.h`). The widget
//! base (`widget.c`), the unified allocator and logger stay in C and are
//! called through [`c`]; the private render, layout, measure, event and
//! destroy functions are installed in the widget's function table exactly as
//! in C.
//!
//! Deliberate differences from the C code (all where C reads uninitialised
//! memory or uses freed memory):
//! - `ui_checkbox_create` sets `on_toggled` and `user_data` to NULL. C leaves
//!   them as whatever `memory_alloc` returned (it does not zero), so the first
//!   toggle before `ui_checkbox_set_on_toggled` called a garbage pointer.
//! - `ui_checkbox_set_label` copies the new label before freeing the old one,
//!   so passing the checkbox's own `label` back in is safe (C freed it, then
//!   copied the freed string).
//!
//! Every other behaviour matches C, including the quirks: a left press sets
//! the state to `PRESSED` and then `widget_set_focused` moves it to `FOCUSED`
//! on the first press, so the first click on an unfocused checkbox does not
//! toggle it; `ui_checkbox_destroy` does not free `text` or `tooltip_text`.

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
    BoxEdges, CheckBoxToggledCallback, UICheckBox, UIEvent, UIEventData, UIKeyboardEvent,
    UIMouseEvent, Vec2, Vec4, Widget, WidgetEventFn, WidgetFn, WidgetLayoutFn, WidgetMeasureFn,
};

use c::clog;
use core::ffi::{c_char, c_void};
use core::ptr;

const WIDGET_STATE_NORMAL: u32 = 0;
const WIDGET_STATE_HOVER: u32 = 1;
const WIDGET_STATE_PRESSED: u32 = 2;

const UI_EVENT_MOUSE_ENTER: u32 = 1;
const UI_EVENT_MOUSE_LEAVE: u32 = 2;
const UI_EVENT_MOUSE_DOWN: u32 = 3;
const UI_EVENT_MOUSE_UP: u32 = 4;
const UI_EVENT_KEY_PRESS: u32 = 11;

const UI_MOUSE_BUTTON_LEFT: u32 = 1;

/// `(label ? strlen(label) * 8.0f : 0.0f)`, then the width and height the
/// layout and measure functions share, in C's evaluation order.
unsafe fn natural_size(cb: *const UICheckBox) -> (f32, f32) {
    // SAFETY: the caller passes a live checkbox; `label` is NULL or a C string.
    unsafe {
        let label_width = if (*cb).label.is_null() {
            0.0
        } else {
            c::strlen((*cb).label) as f32 * 8.0
        };
        let width = (*cb).box_size + label_width + (*cb).text_padding;
        // fmaxf: a NaN box_size gives 20, like f32::max.
        let height = (*cb).box_size.max(20.0);
        (width, height)
    }
}

/// `ui_checkbox_render_impl`: rendering is a TODO in C too; it only logs.
unsafe extern "C" fn render_impl(widget: *mut Widget) {
    // SAFETY: the widget table only holds this for a checkbox.
    unsafe {
        if widget.is_null() || !c::widget_is_visible(widget) {
            return;
        }
        let cb = widget.cast::<UICheckBox>();
        let label: *const c_char = if (*cb).label.is_null() {
            c"unnamed".as_ptr()
        } else {
            (*cb).label
        };
        let state = if (*cb).checked {
            c"checked".as_ptr()
        } else {
            c"unchecked".as_ptr()
        };
        clog!(DEBUG, c"CheckBox render: %s (%s)", label, state);
    }
}

/// `ui_checkbox_layout_impl`: sizes a zero or negative dimension to fit.
unsafe extern "C" fn layout_impl(
    widget: *mut Widget,
    _available_width: f32,
    _available_height: f32,
) {
    // SAFETY: the widget table only holds this for a checkbox.
    unsafe {
        if widget.is_null() {
            return;
        }
        let cb = widget.cast::<UICheckBox>();
        let size = c::widget_get_size(widget);
        let (mut x, mut y) = (size.x(), size.y());
        if x <= 0.0 || y <= 0.0 {
            let (width, height) = natural_size(cb);
            if x <= 0.0 {
                x = width;
            }
            if y <= 0.0 {
                y = height;
            }
            // C writes x and y into the returned union and passes it back.
            let mut out = size;
            out.e = [x, y];
            c::widget_set_size(widget, out);
        }
        (*widget).needs_layout = false;
    }
}

/// `ui_checkbox_measure_impl`.
unsafe extern "C" fn measure_impl(
    widget: *mut Widget,
    _available_width: f32,
    _available_height: f32,
) -> Vec2 {
    if widget.is_null() {
        return Vec2::new(0.0, 0.0);
    }
    // SAFETY: the widget table only holds this for a checkbox.
    let (width, height) = unsafe { natural_size(widget.cast::<UICheckBox>()) };
    Vec2::new(width, height)
}

/// `ui_checkbox_handle_event_impl`.
unsafe extern "C" fn handle_event_impl(widget: *mut Widget, event: *mut UIEvent) -> bool {
    // SAFETY: the widget table only holds this for a checkbox; `event` is
    // NULL or a live event.
    unsafe {
        if widget.is_null() || event.is_null() {
            return false;
        }
        if !c::widget_is_enabled(widget) {
            return false;
        }
        let cb = widget.cast::<UICheckBox>();
        match (*event).r#type {
            UI_EVENT_MOUSE_ENTER => {
                c::widget_set_state(widget, WIDGET_STATE_HOVER);
                c::widget_invalidate_redraw(widget);
            }
            UI_EVENT_MOUSE_LEAVE => {
                c::widget_set_state(widget, WIDGET_STATE_NORMAL);
                c::widget_invalidate_redraw(widget);
            }
            UI_EVENT_MOUSE_DOWN => {
                if (*event).data.mouse.button == UI_MOUSE_BUTTON_LEFT {
                    c::widget_set_state(widget, WIDGET_STATE_PRESSED);
                    c::widget_set_focused(widget, true);
                    (*event).handled = true;
                    return true;
                }
            }
            UI_EVENT_MOUSE_UP => {
                if (*event).data.mouse.button == UI_MOUSE_BUTTON_LEFT
                    && c::widget_get_state(widget) == WIDGET_STATE_PRESSED
                {
                    if c::widget_contains_point(widget, (*event).data.mouse.position) {
                        ui_checkbox_toggle(cb);
                        c::widget_set_state(widget, WIDGET_STATE_HOVER);
                    } else {
                        c::widget_set_state(widget, WIDGET_STATE_NORMAL);
                    }
                    (*event).handled = true;
                    return true;
                }
            }
            UI_EVENT_KEY_PRESS => {
                // Space or Enter.
                if c::widget_is_focused(widget)
                    && ((*event).data.keyboard.key_code == 32
                        || (*event).data.keyboard.key_code == 13)
                {
                    ui_checkbox_toggle(cb);
                    (*event).handled = true;
                    return true;
                }
            }
            _ => {}
        }
        false
    }
}

/// `ui_checkbox_destroy_impl`: frees the label.
unsafe extern "C" fn destroy_impl(widget: *mut Widget) {
    if widget.is_null() {
        return;
    }
    let cb = widget.cast::<UICheckBox>();
    // SAFETY: the widget table only holds this for a checkbox; `label` is
    // NULL or a `strdup` copy.
    unsafe {
        if !(*cb).label.is_null() {
            c::free((*cb).label.cast());
            (*cb).label = ptr::null_mut();
        }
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

/// Creates a checkbox: a widget from `widget_create` copied into a larger
/// allocation, with the checkbox's function table. Returns NULL when either
/// allocation fails.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_checkbox_create(
    name: *const c_char,
    label: *const c_char,
    checked: bool,
) -> *mut UICheckBox {
    // SAFETY: `name` and `label` are NULL or C strings; every write below is
    // into the new allocation, which is large enough for a UICheckBox.
    unsafe {
        let cb = c::memory_alloc(size_of::<UICheckBox>()).cast::<UICheckBox>();
        if cb.is_null() {
            clog!(ERROR, c"Failed to allocate UI checkbox");
            return ptr::null_mut();
        }

        let base = c::widget_create(if name.is_null() {
            c"CheckBox".as_ptr()
        } else {
            name
        });
        if base.is_null() {
            c::memory_free(cb.cast());
            return ptr::null_mut();
        }

        ptr::copy_nonoverlapping(base.cast::<u8>(), cb.cast::<u8>(), size_of::<Widget>());
        // Shell only: name and children now belong to the checkbox.
        c::memory_free(base.cast());

        (*cb).checked = checked;
        (*cb).label = dup_or_null(label);

        (*cb).box_size = 16.0;
        (*cb).corner_radius = 2.0;
        (*cb).text_padding = 8.0;

        (*cb).box_color = Vec4::new(0.2, 0.2, 0.2, 1.0);
        (*cb).check_color = Vec4::new(0.2, 0.8, 0.2, 1.0);
        (*cb).text_color = Vec4::new(1.0, 1.0, 1.0, 1.0);
        (*cb).hover_color = Vec4::new(0.3, 0.3, 0.3, 1.0);

        // Deliberate: C leaves these uninitialised.
        (*cb).on_toggled = None;
        (*cb).user_data = ptr::null_mut();

        (*cb).base.render = Some(render_impl);
        (*cb).base.layout = Some(layout_impl);
        (*cb).base.measure = Some(measure_impl);
        (*cb).base.handle_event = Some(handle_event_impl);
        (*cb).base.destroy = Some(destroy_impl);

        (*cb).base.focusable = true;
        (*cb).base.hoverable = true;

        layout_impl(&raw mut (*cb).base, 0.0, 0.0);

        clog!(
            INFO,
            c"Created UI checkbox: %s (%s)",
            if name.is_null() {
                c"unnamed".as_ptr()
            } else {
                name
            },
            if label.is_null() { c"".as_ptr() } else { label },
        );
        cb
    }
}

/// Destroys a checkbox: runs its destroy hook, then frees the children array,
/// the name and the checkbox. Like C, `text` and `tooltip_text` are not freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_checkbox_destroy(checkbox: *mut UICheckBox) {
    if checkbox.is_null() {
        return;
    }
    // SAFETY: `checkbox` came from `ui_checkbox_create` and is not used again.
    unsafe {
        if let Some(destroy) = (*checkbox).base.destroy {
            destroy(&raw mut (*checkbox).base);
        }
        if !(*checkbox).base.children.is_null() {
            c::memory_free((*checkbox).base.children.cast());
        }
        if !(*checkbox).base.name.is_null() {
            c::free((*checkbox).base.name.cast());
        }
        c::memory_free(checkbox.cast());
    }
}

/// Sets the checked state; on a change, marks the widget for redraw and calls
/// `on_toggled`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_checkbox_set_checked(checkbox: *mut UICheckBox, checked: bool) {
    if checkbox.is_null() {
        return;
    }
    // SAFETY: `checkbox` is a live checkbox.
    unsafe {
        if (*checkbox).checked != checked {
            (*checkbox).checked = checked;
            c::widget_invalidate_redraw(&raw mut (*checkbox).base);
            if let Some(callback) = (*checkbox).on_toggled {
                callback(checkbox, (*checkbox).checked, (*checkbox).user_data);
            }
        }
    }
}

/// Returns the checked state; false for NULL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_checkbox_is_checked(checkbox: *const UICheckBox) -> bool {
    if checkbox.is_null() {
        return false;
    }
    // SAFETY: `checkbox` is a live checkbox.
    unsafe { (*checkbox).checked }
}

/// Flips the checked state through `ui_checkbox_set_checked`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_checkbox_toggle(checkbox: *mut UICheckBox) {
    if checkbox.is_null() {
        return;
    }
    // SAFETY: `checkbox` is a live checkbox.
    unsafe { ui_checkbox_set_checked(checkbox, !(*checkbox).checked) }
}

/// Replaces the label with a copy of `label` (NULL clears it).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_checkbox_set_label(checkbox: *mut UICheckBox, label: *const c_char) {
    if checkbox.is_null() {
        return;
    }
    // SAFETY: `checkbox` is a live checkbox; `label` is NULL or a C string.
    unsafe {
        // Deliberate: copy first, so `label == checkbox->label` is safe.
        let copy = dup_or_null(label);
        if !(*checkbox).label.is_null() {
            c::free((*checkbox).label.cast());
        }
        (*checkbox).label = copy;
        c::widget_invalidate_layout(&raw mut (*checkbox).base);
        c::widget_invalidate_redraw(&raw mut (*checkbox).base);
    }
}

/// Sets the box, check mark and text colours.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_checkbox_set_colors(
    checkbox: *mut UICheckBox,
    r#box: Vec4,
    check: Vec4,
    text: Vec4,
) {
    if checkbox.is_null() {
        return;
    }
    // SAFETY: `checkbox` is a live checkbox.
    unsafe {
        (*checkbox).box_color = r#box;
        (*checkbox).check_color = check;
        (*checkbox).text_color = text;
        c::widget_invalidate_redraw(&raw mut (*checkbox).base);
    }
}

/// Sets the box size (not clamped, like C).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_checkbox_set_box_size(checkbox: *mut UICheckBox, size: f32) {
    if checkbox.is_null() {
        return;
    }
    // SAFETY: `checkbox` is a live checkbox.
    unsafe {
        (*checkbox).box_size = size;
        c::widget_invalidate_layout(&raw mut (*checkbox).base);
        c::widget_invalidate_redraw(&raw mut (*checkbox).base);
    }
}

/// Sets the toggle callback and its user data.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_checkbox_set_on_toggled(
    checkbox: *mut UICheckBox,
    callback: CheckBoxToggledCallback,
    user_data: *mut c_void,
) {
    if checkbox.is_null() {
        return;
    }
    // SAFETY: `checkbox` is a live checkbox.
    unsafe {
        (*checkbox).on_toggled = callback;
        (*checkbox).user_data = user_data;
    }
}

/// Returns the base widget (the same address); NULL for NULL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_checkbox_get_widget(checkbox: *mut UICheckBox) -> *mut Widget {
    if checkbox.is_null() {
        return ptr::null_mut();
    }
    // SAFETY: `checkbox` is a live checkbox; this only takes a field address.
    unsafe { &raw mut (*checkbox).base }
}
