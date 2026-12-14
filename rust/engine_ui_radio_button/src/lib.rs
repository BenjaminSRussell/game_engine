//! The radio button widget from `src/engine/ui/widgets/radio_button.c`,
//! ported to Rust. Every export keeps its C name and ABI (`radio_button.h`).
//! The widget base (`widget.c`), the unified allocator and logger stay in C
//! and are called through [`c`]; the private render, layout, measure, event
//! and destroy functions are installed in the widget's function table exactly
//! as in C.
//!
//! A radio button recognises its siblings the way C does: a sibling is a
//! radio button when its `render` slot holds this module's render function.
//! Selecting a button deselects every other selected radio button under the
//! same parent with the same `group_id`, calling each one's `on_selected`
//! with `false`, before the button's own `on_selected` runs.
//!
//! Deliberate differences from the C code (all where C reads uninitialised
//! memory or uses freed memory):
//! - `ui_radio_button_create` sets `on_selected` and `user_data` to NULL. C
//!   leaves them as whatever `memory_alloc` returned (it does not zero), so the
//!   first selection change before `ui_radio_button_set_on_selected` called a
//!   garbage pointer.
//! - `ui_radio_button_set_label` copies the new label before freeing the old
//!   one, so passing the button's own `label` back in is safe (C freed it, then
//!   copied the freed string).
//!
//! Every other behaviour matches C, including the quirks: a left press sets
//! the state to `PRESSED` and then `widget_set_focused` moves it to `FOCUSED`
//! on the first press, so the first click on an unfocused button does not
//! select it; `ui_radio_button_set_selected(radio, false)` is allowed and
//! leaves the group with nothing selected; the sibling loop re-reads the
//! parent's `child_count` and `children` on every step, so a callback that
//! changes them is seen; `ui_radio_button_destroy` does not free `text` or
//! `tooltip_text` and does not detach the button from its parent.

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
    BoxEdges, RadioButtonSelectedCallback, UIEvent, UIEventData, UIKeyboardEvent, UIMouseEvent,
    UIRadioButton, Vec2, Vec4, Widget, WidgetEventFn, WidgetFn, WidgetLayoutFn, WidgetMeasureFn,
};

use c::clog;
use core::ffi::{c_char, c_int, c_void};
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
unsafe fn natural_size(radio: *const UIRadioButton) -> (f32, f32) {
    // SAFETY: the caller passes a live radio button; `label` is NULL or a C
    // string.
    unsafe {
        let label_width = if (*radio).label.is_null() {
            0.0
        } else {
            c::strlen((*radio).label) as f32 * 8.0
        };
        let width = (*radio).circle_size + label_width + (*radio).text_padding;
        // fmaxf: a NaN circle_size gives 20, like f32::max.
        let height = (*radio).circle_size.max(20.0);
        (width, height)
    }
}

/// `is_radio_button`: a non-NULL widget whose `render` slot is
/// [`render_impl`].
unsafe fn is_radio_button(widget: *const Widget) -> bool {
    if widget.is_null() {
        return false;
    }
    // SAFETY: `widget` is a live widget (a child of a live parent).
    match unsafe { (*widget).render } {
        Some(render) => ptr::fn_addr_eq(render, render_impl as unsafe extern "C" fn(*mut Widget)),
        None => false,
    }
}

/// `ui_radio_button_render_impl`: rendering is a TODO in C too; it only logs.
/// Never inlined: its address identifies radio buttons (see
/// [`is_radio_button`]).
#[inline(never)]
unsafe extern "C" fn render_impl(widget: *mut Widget) {
    // SAFETY: the widget table only holds this for a radio button.
    unsafe {
        if widget.is_null() || !c::widget_is_visible(widget) {
            return;
        }
        let radio = widget.cast::<UIRadioButton>();
        let label: *const c_char = if (*radio).label.is_null() {
            c"unnamed".as_ptr()
        } else {
            (*radio).label
        };
        let state = if (*radio).selected {
            c"selected".as_ptr()
        } else {
            c"unselected".as_ptr()
        };
        clog!(
            DEBUG,
            c"RadioButton render: %s group=%d (%s)",
            label,
            (*radio).group_id,
            state
        );
    }
}

/// `ui_radio_button_layout_impl`: sizes a zero or negative dimension to fit.
unsafe extern "C" fn layout_impl(
    widget: *mut Widget,
    _available_width: f32,
    _available_height: f32,
) {
    // SAFETY: the widget table only holds this for a radio button.
    unsafe {
        if widget.is_null() {
            return;
        }
        let radio = widget.cast::<UIRadioButton>();
        let size = c::widget_get_size(widget);
        let (mut x, mut y) = (size.x(), size.y());
        if x <= 0.0 || y <= 0.0 {
            let (width, height) = natural_size(radio);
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

/// `ui_radio_button_measure_impl`.
unsafe extern "C" fn measure_impl(
    widget: *mut Widget,
    _available_width: f32,
    _available_height: f32,
) -> Vec2 {
    if widget.is_null() {
        return Vec2::new(0.0, 0.0);
    }
    // SAFETY: the widget table only holds this for a radio button.
    let (width, height) = unsafe { natural_size(widget.cast::<UIRadioButton>()) };
    Vec2::new(width, height)
}

/// `ui_radio_button_destroy_impl`: frees the label.
unsafe extern "C" fn destroy_impl(widget: *mut Widget) {
    if widget.is_null() {
        return;
    }
    let radio = widget.cast::<UIRadioButton>();
    // SAFETY: the widget table only holds this for a radio button; `label` is
    // NULL or a `strdup` copy.
    unsafe {
        if !(*radio).label.is_null() {
            c::free((*radio).label.cast());
            (*radio).label = ptr::null_mut();
        }
    }
}

/// `deselect_siblings`: deselects every selected radio button with the same
/// group under the same parent, skipping `radio` itself.
unsafe fn deselect_siblings(radio: *mut UIRadioButton) {
    // SAFETY: `radio` is a live radio button; its parent (if any) is a live
    // widget whose `children[0..child_count]` are NULL or live widgets.
    unsafe {
        if radio.is_null() || (*radio).base.parent.is_null() {
            return;
        }
        let parent = (*radio).base.parent;
        let mut i: u32 = 0;
        // Like C, re-read child_count and children each step: a callback may
        // change them.
        while i < (*parent).child_count {
            let sibling = *(*parent).children.add(i as usize);
            if sibling != &raw mut (*radio).base && is_radio_button(sibling) {
                let sibling_radio = sibling.cast::<UIRadioButton>();
                if (*sibling_radio).group_id == (*radio).group_id && (*sibling_radio).selected {
                    (*sibling_radio).selected = false;
                    c::widget_invalidate_redraw(sibling);
                    if let Some(callback) = (*sibling_radio).on_selected {
                        callback(sibling_radio, false, (*sibling_radio).user_data);
                    }
                }
            }
            i += 1;
        }
    }
}

/// `ui_radio_button_handle_event_impl`.
unsafe extern "C" fn handle_event_impl(widget: *mut Widget, event: *mut UIEvent) -> bool {
    // SAFETY: the widget table only holds this for a radio button; `event` is
    // NULL or a live event.
    unsafe {
        if widget.is_null() || event.is_null() {
            return false;
        }
        if !c::widget_is_enabled(widget) {
            return false;
        }
        let radio = widget.cast::<UIRadioButton>();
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
                        ui_radio_button_set_selected(radio, true);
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
                    ui_radio_button_set_selected(radio, true);
                    (*event).handled = true;
                    return true;
                }
            }
            _ => {}
        }
        false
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

/// Creates a radio button: a widget from `widget_create` copied into a larger
/// allocation, with the radio button's function table. Returns NULL when
/// either allocation fails.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_radio_button_create(
    name: *const c_char,
    label: *const c_char,
    group_id: c_int,
) -> *mut UIRadioButton {
    // SAFETY: `name` and `label` are NULL or C strings; every write below is
    // into the new allocation, which is large enough for a UIRadioButton.
    unsafe {
        let radio = c::memory_alloc(size_of::<UIRadioButton>()).cast::<UIRadioButton>();
        if radio.is_null() {
            clog!(ERROR, c"Failed to allocate UI radio button");
            return ptr::null_mut();
        }

        let base = c::widget_create(if name.is_null() {
            c"RadioButton".as_ptr()
        } else {
            name
        });
        if base.is_null() {
            c::memory_free(radio.cast());
            return ptr::null_mut();
        }

        ptr::copy_nonoverlapping(base.cast::<u8>(), radio.cast::<u8>(), size_of::<Widget>());
        // Shell only: name and children now belong to the radio button.
        c::memory_free(base.cast());

        (*radio).selected = false;
        (*radio).group_id = group_id;
        (*radio).label = dup_or_null(label);

        (*radio).circle_size = 16.0;
        (*radio).text_padding = 8.0;

        (*radio).circle_color = Vec4::new(0.2, 0.2, 0.2, 1.0);
        (*radio).selected_color = Vec4::new(0.2, 0.6, 1.0, 1.0);
        (*radio).text_color = Vec4::new(1.0, 1.0, 1.0, 1.0);
        (*radio).hover_color = Vec4::new(0.3, 0.3, 0.3, 1.0);

        // Deliberate: C leaves these uninitialised.
        (*radio).on_selected = None;
        (*radio).user_data = ptr::null_mut();

        (*radio).base.render = Some(render_impl);
        (*radio).base.layout = Some(layout_impl);
        (*radio).base.measure = Some(measure_impl);
        (*radio).base.handle_event = Some(handle_event_impl);
        (*radio).base.destroy = Some(destroy_impl);

        (*radio).base.focusable = true;
        (*radio).base.hoverable = true;

        layout_impl(&raw mut (*radio).base, 0.0, 0.0);

        clog!(
            INFO,
            c"Created UI radio button: %s (%s, group=%d)",
            if name.is_null() {
                c"unnamed".as_ptr()
            } else {
                name
            },
            if label.is_null() { c"".as_ptr() } else { label },
            group_id,
        );
        radio
    }
}

/// Destroys a radio button: runs its destroy hook, then frees the children
/// array, the name and the button. Like C, `text` and `tooltip_text` are not
/// freed and the button is not removed from its parent.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_radio_button_destroy(radio: *mut UIRadioButton) {
    if radio.is_null() {
        return;
    }
    // SAFETY: `radio` came from `ui_radio_button_create` and is not used again.
    unsafe {
        if let Some(destroy) = (*radio).base.destroy {
            destroy(&raw mut (*radio).base);
        }
        if !(*radio).base.children.is_null() {
            c::memory_free((*radio).base.children.cast());
        }
        if !(*radio).base.name.is_null() {
            c::free((*radio).base.name.cast());
        }
        c::memory_free(radio.cast());
    }
}

/// Sets the selected state. On a change: marks the widget for redraw, then
/// (when selecting) deselects the group's other buttons under the same parent,
/// then calls `on_selected` with the current state.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_radio_button_set_selected(radio: *mut UIRadioButton, selected: bool) {
    if radio.is_null() {
        return;
    }
    // SAFETY: `radio` is a live radio button.
    unsafe {
        if (*radio).selected != selected {
            (*radio).selected = selected;
            c::widget_invalidate_redraw(&raw mut (*radio).base);
            if selected {
                deselect_siblings(radio);
            }
            // Like C, re-read the callback and state: a sibling's callback may
            // have changed them.
            if let Some(callback) = (*radio).on_selected {
                callback(radio, (*radio).selected, (*radio).user_data);
            }
        }
    }
}

/// Returns the selected state; false for NULL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_radio_button_is_selected(radio: *const UIRadioButton) -> bool {
    if radio.is_null() {
        return false;
    }
    // SAFETY: `radio` is a live radio button.
    unsafe { (*radio).selected }
}

/// Sets the group id. Like C, it neither deselects nor redraws.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_radio_button_set_group(radio: *mut UIRadioButton, group_id: c_int) {
    if radio.is_null() {
        return;
    }
    // SAFETY: `radio` is a live radio button.
    unsafe { (*radio).group_id = group_id }
}

/// Replaces the label with a copy of `label` (NULL clears it).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_radio_button_set_label(
    radio: *mut UIRadioButton,
    label: *const c_char,
) {
    if radio.is_null() {
        return;
    }
    // SAFETY: `radio` is a live radio button; `label` is NULL or a C string.
    unsafe {
        // Deliberate: copy first, so `label == radio->label` is safe.
        let copy = dup_or_null(label);
        if !(*radio).label.is_null() {
            c::free((*radio).label.cast());
        }
        (*radio).label = copy;
        c::widget_invalidate_layout(&raw mut (*radio).base);
        c::widget_invalidate_redraw(&raw mut (*radio).base);
    }
}

/// Sets the circle, inner dot and text colours.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_radio_button_set_colors(
    radio: *mut UIRadioButton,
    circle: Vec4,
    selected: Vec4,
    text: Vec4,
) {
    if radio.is_null() {
        return;
    }
    // SAFETY: `radio` is a live radio button.
    unsafe {
        (*radio).circle_color = circle;
        (*radio).selected_color = selected;
        (*radio).text_color = text;
        c::widget_invalidate_redraw(&raw mut (*radio).base);
    }
}

/// Sets the circle diameter (not clamped, like C).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_radio_button_set_circle_size(radio: *mut UIRadioButton, size: f32) {
    if radio.is_null() {
        return;
    }
    // SAFETY: `radio` is a live radio button.
    unsafe {
        (*radio).circle_size = size;
        c::widget_invalidate_layout(&raw mut (*radio).base);
        c::widget_invalidate_redraw(&raw mut (*radio).base);
    }
}

/// Sets the selection callback and its user data.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_radio_button_set_on_selected(
    radio: *mut UIRadioButton,
    callback: RadioButtonSelectedCallback,
    user_data: *mut c_void,
) {
    if radio.is_null() {
        return;
    }
    // SAFETY: `radio` is a live radio button.
    unsafe {
        (*radio).on_selected = callback;
        (*radio).user_data = user_data;
    }
}

/// Returns the base widget (the same address); NULL for NULL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_radio_button_get_widget(radio: *mut UIRadioButton) -> *mut Widget {
    if radio.is_null() {
        return ptr::null_mut();
    }
    // SAFETY: `radio` is a live radio button; this only takes a field address.
    unsafe { &raw mut (*radio).base }
}
