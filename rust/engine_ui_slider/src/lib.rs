//! The slider widget from `src/engine/ui/widgets/slider.c`, ported to Rust.
//! Every export keeps its C name and ABI (`slider.h`). The widget base
//! (`widget.c`), the unified allocator and logger stay in C and are called
//! through [`c`]; the private render, layout, measure, event and destroy
//! functions are installed in the widget's function table exactly as in C.
//!
//! Deliberate difference from the C code (where C reads uninitialised
//! memory): `ui_slider_create` sets `on_value_changed` and `user_data` to
//! NULL. C leaves them as whatever `memory_alloc` returned (it does not
//! zero), so the first value change before `ui_slider_set_on_value_changed`
//! called a garbage pointer.
//!
//! Every other behaviour matches C, including the quirks:
//! - the private clamp is C's `v < min ? min : v > max ? max : v`, so a NaN
//!   passes through and `min > max` returns `min` for anything below it
//!   (no panic, unlike `f32::clamp`);
//! - `ui_slider_set_value` clamps and then snaps, while a drag snaps and then
//!   clamps, so a set value can land outside the range when the step does not
//!   divide it;
//! - a NaN value never compares equal, so setting NaN redraws and calls the
//!   callback every time;
//! - the initial value from `ui_slider_create` is clamped but not snapped;
//! - a left press sets the state to `PRESSED` and then `widget_set_focused`
//!   moves it to `FOCUSED` on the first press;
//! - the wheel and key handlers step by `step`, or 5% of the range when the
//!   step is not positive (snapping only uses steps above 0.0001);
//! - every orientation value other than horizontal (0) is vertical;
//! - `ui_slider_destroy` does not free `text` or `tooltip_text`.
//!
//! Floating point follows the C expressions term by term with no fused
//! multiply-add (the parity reference is built with `-ffp-contract=off`).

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
    BoxEdges, SliderValueChangedCallback, UIEvent, UIEventData, UIKeyboardEvent, UIMouseEvent,
    UIOrientation, UISlider, Vec2, Vec4, Widget, WidgetEventFn, WidgetFn, WidgetLayoutFn,
    WidgetMeasureFn,
};

use c::clog;
use core::ffi::{c_char, c_void};
use core::ptr;

/// `UI_ORIENTATION_HORIZONTAL`.
pub const UI_ORIENTATION_HORIZONTAL: UIOrientation = 0;
/// `UI_ORIENTATION_VERTICAL`.
pub const UI_ORIENTATION_VERTICAL: UIOrientation = 1;

const WIDGET_STATE_NORMAL: u32 = 0;
const WIDGET_STATE_HOVER: u32 = 1;
const WIDGET_STATE_PRESSED: u32 = 2;

const UI_EVENT_MOUSE_ENTER: u32 = 1;
const UI_EVENT_MOUSE_LEAVE: u32 = 2;
const UI_EVENT_MOUSE_DOWN: u32 = 3;
const UI_EVENT_MOUSE_UP: u32 = 4;
const UI_EVENT_MOUSE_MOVE: u32 = 5;
const UI_EVENT_MOUSE_WHEEL: u32 = 8;
const UI_EVENT_KEY_DOWN: u32 = 9;

const UI_MOUSE_BUTTON_LEFT: u32 = 1;

/// C `ui_clamp`: NaN passes through; `min` wins when `min > max`.
fn ui_clamp(v: f32, min: f32, max: f32) -> f32 {
    if v < min {
        min
    } else if v > max {
        max
    } else {
        v
    }
}

/// C `snap_value`: rounds to the nearest whole step from `min` (half away
/// from zero, like `roundf`). A step of 0.0001 or less leaves the value
/// alone; a NaN step fails that test, so it snaps the value to NaN, like C.
fn snap_value(value: f32, step: f32, min: f32) -> f32 {
    if step <= 0.0001 {
        return value;
    }
    let relative = value - min;
    let steps = (relative / step).round();
    min + steps * step
}

/// The wheel and key step: `step` when positive, else 5% of the range.
unsafe fn change_amount(slider: *const UISlider) -> f32 {
    // SAFETY: the caller passes a live slider.
    unsafe {
        if (*slider).step > 0.0 {
            (*slider).step
        } else {
            ((*slider).max_value - (*slider).min_value) * 0.05
        }
    }
}

/// C `update_value_from_position`.
unsafe fn update_value_from_position(slider: *mut UISlider, mouse_pos: Vec2) {
    // SAFETY: the caller passes a live slider.
    unsafe {
        let base = &raw mut (*slider).base;
        let pos = c::widget_get_position(base);
        let size = c::widget_get_size(base);

        let padding = (*slider).handle_size * 0.5;
        // Vertical runs top to bottom (y grows downwards), like C.
        let (extent, mouse, origin) = if (*slider).orientation == UI_ORIENTATION_HORIZONTAL {
            (size.x(), mouse_pos.x(), pos.x())
        } else {
            (size.y(), mouse_pos.y(), pos.y())
        };
        let mut track_len = extent - 2.0 * padding;
        if track_len <= 0.0 {
            track_len = 1.0;
        }
        let relative_pos = mouse - (origin + padding);

        let t = ui_clamp(relative_pos / track_len, 0.0, 1.0);
        let mut new_value = (*slider).min_value + t * ((*slider).max_value - (*slider).min_value);
        new_value = snap_value(new_value, (*slider).step, (*slider).min_value);
        new_value = ui_clamp(new_value, (*slider).min_value, (*slider).max_value);

        if new_value != (*slider).value {
            ui_slider_set_value(slider, new_value);
        }
    }
}

/// `ui_slider_render_impl`: rendering is a TODO in C too; it only logs.
unsafe extern "C" fn render_impl(widget: *mut Widget) {
    // SAFETY: the widget table only holds this for a slider.
    unsafe {
        if widget.is_null() || !c::widget_is_visible(widget) {
            return;
        }
        let slider = widget.cast::<UISlider>();
        clog!(
            DEBUG,
            c"Slider render: val=%.2f [%.2f, %.2f]",
            f64::from((*slider).value),
            f64::from((*slider).min_value),
            f64::from((*slider).max_value),
        );
    }
}

/// `ui_slider_layout_impl`: gives a zero or negative dimension a default.
unsafe extern "C" fn layout_impl(widget: *mut Widget, available_width: f32, available_height: f32) {
    // SAFETY: the widget table only holds this for a slider.
    unsafe {
        if widget.is_null() {
            return;
        }
        let slider = widget.cast::<UISlider>();
        let size = c::widget_get_size(widget);
        let (mut x, mut y) = (size.x(), size.y());
        if x <= 0.0 || y <= 0.0 {
            if (*slider).orientation == UI_ORIENTATION_HORIZONTAL {
                if x <= 0.0 {
                    // fminf: only reached for a positive (non-NaN) width.
                    x = if available_width > 0.0 {
                        available_width.min(200.0)
                    } else {
                        200.0
                    };
                }
                if y <= 0.0 {
                    y = 20.0;
                }
            } else {
                if x <= 0.0 {
                    x = 20.0;
                }
                if y <= 0.0 {
                    y = if available_height > 0.0 {
                        available_height.min(200.0)
                    } else {
                        200.0
                    };
                }
            }
            // C writes x and y into the returned union and passes it back.
            let mut out = size;
            out.e = [x, y];
            c::widget_set_size(widget, out);
        }
        (*widget).needs_layout = false;
    }
}

/// `ui_slider_measure_impl`: a fixed 200 x 20 (or 20 x 200 when vertical).
unsafe extern "C" fn measure_impl(
    widget: *mut Widget,
    _available_width: f32,
    _available_height: f32,
) -> Vec2 {
    if widget.is_null() {
        return Vec2::new(0.0, 0.0);
    }
    // SAFETY: the widget table only holds this for a slider.
    let orientation = unsafe { (*widget.cast::<UISlider>()).orientation };
    if orientation == UI_ORIENTATION_HORIZONTAL {
        Vec2::new(200.0, 20.0)
    } else {
        Vec2::new(20.0, 200.0)
    }
}

/// `ui_slider_handle_event_impl`.
unsafe extern "C" fn handle_event_impl(widget: *mut Widget, event: *mut UIEvent) -> bool {
    // SAFETY: the widget table only holds this for a slider; `event` is NULL
    // or a live event.
    unsafe {
        if widget.is_null() || event.is_null() {
            return false;
        }
        if !c::widget_is_enabled(widget) {
            return false;
        }
        let slider = widget.cast::<UISlider>();
        match (*event).r#type {
            UI_EVENT_MOUSE_ENTER => {
                c::widget_set_state(widget, WIDGET_STATE_HOVER);
                c::widget_invalidate_redraw(widget);
            }
            UI_EVENT_MOUSE_LEAVE => {
                if !(*slider).is_dragging {
                    c::widget_set_state(widget, WIDGET_STATE_NORMAL);
                }
                c::widget_invalidate_redraw(widget);
            }
            // Each guard below is C's `if` inside its `case`; when it fails the
            // event falls through to `return false`, as C's `break` does.
            UI_EVENT_MOUSE_DOWN
                if (*event).data.mouse.button == UI_MOUSE_BUTTON_LEFT
                    && c::widget_contains_point(widget, (*event).data.mouse.position) =>
            {
                (*slider).is_dragging = true;
                c::widget_set_state(widget, WIDGET_STATE_PRESSED);
                c::widget_set_focused(widget, true);
                update_value_from_position(slider, (*event).data.mouse.position);
                (*event).handled = true;
                return true;
            }
            UI_EVENT_MOUSE_UP
                if (*event).data.mouse.button == UI_MOUSE_BUTTON_LEFT && (*slider).is_dragging =>
            {
                (*slider).is_dragging = false;
                if c::widget_contains_point(widget, (*event).data.mouse.position) {
                    c::widget_set_state(widget, WIDGET_STATE_HOVER);
                } else {
                    c::widget_set_state(widget, WIDGET_STATE_NORMAL);
                }
                c::widget_invalidate_redraw(widget);
                (*event).handled = true;
                return true;
            }
            UI_EVENT_MOUSE_MOVE if (*slider).is_dragging => {
                update_value_from_position(slider, (*event).data.mouse.position);
                (*event).handled = true;
                return true;
            }
            UI_EVENT_MOUSE_WHEEL if c::widget_is_hover(widget) || c::widget_is_focused(widget) => {
                let delta = (*event).data.mouse.wheel_delta;
                let change = change_amount(slider);
                ui_slider_set_value(slider, (*slider).value + delta * change);
                (*event).handled = true;
                return true;
            }
            UI_EVENT_KEY_DOWN if c::widget_is_focused(widget) => {
                let change = change_amount(slider);
                let key = (*event).data.keyboard.key_code;
                // 37 Left / 40 Down decrease; 39 Right / 38 Up increase.
                let handled = if key == 37 || key == 40 {
                    ui_slider_set_value(slider, (*slider).value - change);
                    true
                } else if key == 39 || key == 38 {
                    ui_slider_set_value(slider, (*slider).value + change);
                    true
                } else {
                    false
                };
                if handled {
                    (*event).handled = true;
                    return true;
                }
            }
            _ => {}
        }
        false
    }
}

/// `ui_slider_destroy_impl`: the slider owns nothing beyond the widget base.
unsafe extern "C" fn destroy_impl(_widget: *mut Widget) {}

/// Creates a slider: a widget from `widget_create` copied into a larger
/// allocation, with the slider's function table. Returns NULL when either
/// allocation fails.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_slider_create(
    name: *const c_char,
    value: f32,
    min: f32,
    max: f32,
    orientation: UIOrientation,
) -> *mut UISlider {
    // SAFETY: `name` is NULL or a C string; every write below is into the new
    // allocation, which is large enough for a UISlider.
    unsafe {
        let slider = c::memory_alloc(size_of::<UISlider>()).cast::<UISlider>();
        if slider.is_null() {
            clog!(ERROR, c"Failed to allocate UI slider");
            return ptr::null_mut();
        }

        let base = c::widget_create(if name.is_null() {
            c"Slider".as_ptr()
        } else {
            name
        });
        if base.is_null() {
            c::memory_free(slider.cast());
            return ptr::null_mut();
        }

        ptr::copy_nonoverlapping(base.cast::<u8>(), slider.cast::<u8>(), size_of::<Widget>());
        // Shell only: name and children now belong to the slider.
        c::memory_free(base.cast());

        (*slider).value = ui_clamp(value, min, max);
        (*slider).min_value = min;
        (*slider).max_value = max;
        (*slider).step = 0.0;
        (*slider).orientation = orientation;

        (*slider).track_color = Vec4::new(0.3, 0.3, 0.3, 1.0);
        (*slider).fill_color = Vec4::new(0.2, 0.6, 1.0, 1.0);
        (*slider).handle_color = Vec4::new(0.9, 0.9, 0.9, 1.0);
        (*slider).handle_hover_color = Vec4::new(1.0, 1.0, 1.0, 1.0);
        (*slider).handle_pressed_color = Vec4::new(0.8, 0.8, 0.8, 1.0);

        (*slider).track_thickness = 4.0;
        (*slider).handle_size = 16.0;
        (*slider).handle_radius = 8.0;

        (*slider).hover_progress = 0.0;
        (*slider).is_dragging = false;

        // Deliberate: C leaves these uninitialised.
        (*slider).on_value_changed = None;
        (*slider).user_data = ptr::null_mut();

        (*slider).base.render = Some(render_impl);
        (*slider).base.layout = Some(layout_impl);
        (*slider).base.measure = Some(measure_impl);
        (*slider).base.handle_event = Some(handle_event_impl);
        (*slider).base.destroy = Some(destroy_impl);

        (*slider).base.focusable = true;
        (*slider).base.hoverable = true;

        layout_impl(&raw mut (*slider).base, 0.0, 0.0);

        clog!(
            INFO,
            c"Created UI slider: %s (%.2f - %.2f)",
            if name.is_null() {
                c"unnamed".as_ptr()
            } else {
                name
            },
            f64::from(min),
            f64::from(max),
        );
        slider
    }
}

/// Destroys a slider: runs its destroy hook, then frees the children array,
/// the name and the slider. Like C, `text` and `tooltip_text` are not freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_slider_destroy(slider: *mut UISlider) {
    if slider.is_null() {
        return;
    }
    // SAFETY: `slider` came from `ui_slider_create` and is not used again.
    unsafe {
        if let Some(destroy) = (*slider).base.destroy {
            destroy(&raw mut (*slider).base);
        }
        if !(*slider).base.children.is_null() {
            c::memory_free((*slider).base.children.cast());
        }
        if !(*slider).base.name.is_null() {
            c::free((*slider).base.name.cast());
        }
        c::memory_free(slider.cast());
    }
}

/// Sets the value, clamped to the range and then snapped to the step; on a
/// change (always, for NaN), marks the widget for redraw and calls
/// `on_value_changed`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_slider_set_value(slider: *mut UISlider, value: f32) {
    if slider.is_null() {
        return;
    }
    // SAFETY: `slider` is a live slider.
    unsafe {
        let mut new_value = ui_clamp(value, (*slider).min_value, (*slider).max_value);
        new_value = snap_value(new_value, (*slider).step, (*slider).min_value);
        if new_value != (*slider).value {
            (*slider).value = new_value;
            c::widget_invalidate_redraw(&raw mut (*slider).base);
            if let Some(callback) = (*slider).on_value_changed {
                callback(slider, (*slider).value, (*slider).user_data);
            }
        }
    }
}

/// Returns the value; 0 for NULL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_slider_get_value(slider: *const UISlider) -> f32 {
    if slider.is_null() {
        return 0.0;
    }
    // SAFETY: `slider` is a live slider.
    unsafe { (*slider).value }
}

/// Sets the range (not validated, like C), re-applies the current value and
/// marks the widget for redraw.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_slider_set_range(slider: *mut UISlider, min: f32, max: f32) {
    if slider.is_null() {
        return;
    }
    // SAFETY: `slider` is a live slider.
    unsafe {
        (*slider).min_value = min;
        (*slider).max_value = max;
        ui_slider_set_value(slider, (*slider).value);
        c::widget_invalidate_redraw(&raw mut (*slider).base);
    }
}

/// Sets the step (0 for continuous). Does not re-snap the value, like C.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_slider_set_step(slider: *mut UISlider, step: f32) {
    if slider.is_null() {
        return;
    }
    // SAFETY: `slider` is a live slider.
    unsafe { (*slider).step = step }
}

/// Sets the orientation and invalidates layout and redraw.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_slider_set_orientation(
    slider: *mut UISlider,
    orientation: UIOrientation,
) {
    if slider.is_null() {
        return;
    }
    // SAFETY: `slider` is a live slider.
    unsafe {
        (*slider).orientation = orientation;
        c::widget_invalidate_layout(&raw mut (*slider).base);
        c::widget_invalidate_redraw(&raw mut (*slider).base);
    }
}

/// Sets the track, fill and handle colours.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_slider_set_colors(
    slider: *mut UISlider,
    track: Vec4,
    fill: Vec4,
    handle: Vec4,
) {
    if slider.is_null() {
        return;
    }
    // SAFETY: `slider` is a live slider.
    unsafe {
        (*slider).track_color = track;
        (*slider).fill_color = fill;
        (*slider).handle_color = handle;
        c::widget_invalidate_redraw(&raw mut (*slider).base);
    }
}

/// Sets the handle size (radius = half of it; not clamped, like C).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_slider_set_handle_size(slider: *mut UISlider, size: f32) {
    if slider.is_null() {
        return;
    }
    // SAFETY: `slider` is a live slider.
    unsafe {
        (*slider).handle_size = size;
        (*slider).handle_radius = size * 0.5;
        c::widget_invalidate_layout(&raw mut (*slider).base);
        c::widget_invalidate_redraw(&raw mut (*slider).base);
    }
}

/// Sets the value-changed callback and its user data.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_slider_set_on_value_changed(
    slider: *mut UISlider,
    callback: SliderValueChangedCallback,
    user_data: *mut c_void,
) {
    if slider.is_null() {
        return;
    }
    // SAFETY: `slider` is a live slider.
    unsafe {
        (*slider).on_value_changed = callback;
        (*slider).user_data = user_data;
    }
}

/// Returns the base widget (the same address); NULL for NULL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_slider_get_widget(slider: *mut UISlider) -> *mut Widget {
    if slider.is_null() {
        return ptr::null_mut();
    }
    // SAFETY: `slider` is a live slider; this only takes a field address.
    unsafe { &raw mut (*slider).base }
}
