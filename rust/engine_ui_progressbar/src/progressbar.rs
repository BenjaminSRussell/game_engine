//! `src/engine/ui/widgets/progressbar.c`: the progress bar widget.
//!
//! A `UIProgressBar` embeds a C `Widget` as its first member. Creation copies
//! a widget made by the C `widget_create` into the bar and installs the
//! bar's `render`/`layout`/`measure`/`destroy` callbacks, which are the Rust
//! functions below. The C render is still a stub (its draw calls are a TODO):
//! it only computes the fill fraction and logs it, and so does this port.

// `CVec2` / `CVec4` carry `__m128` / `float32x4_t`, which rustc calls FFI-unsafe,
// but they mirror the C unions exactly; that is what fixes the calling convention.
#![allow(improper_ctypes_definitions)]

use core::ffi::{c_char, c_void};
use core::mem::{offset_of, size_of};
use core::ptr;

use engine_math::ffi::CVec4;

use crate::c::{
    clog, memory_alloc, memory_free, widget_create, widget_get_size, widget_invalidate_redraw,
    widget_is_visible, widget_set_size,
};
use crate::widget::{CVec2, Widget};

/// C `struct UIProgressBar` (`progressbar.h`).
#[repr(C)]
pub struct UIProgressBar {
    /// `base`: the embedded widget (must stay first).
    pub base: Widget,
    /// `value`.
    pub value: f32,
    /// `min_value`.
    pub min_value: f32,
    /// `max_value`.
    pub max_value: f32,
    /// `indeterminate`.
    pub indeterminate: bool,
    /// `background_color`.
    pub background_color: CVec4,
    /// `fill_color`.
    pub fill_color: CVec4,
    /// `corner_radius`.
    pub corner_radius: f32,
    /// `show_text`.
    pub show_text: bool,
    /// `format_text` (`strdup`, freed with `free`).
    pub format_text: *mut c_char,
    /// `text_color`.
    pub text_color: CVec4,
    /// `animation_time`. Nothing in the C code advances it.
    pub animation_time: f32,
}

#[cfg(target_pointer_width = "64")]
const _: () = {
    assert!(offset_of!(UIProgressBar, value) == 352);
    assert!(offset_of!(UIProgressBar, min_value) == 356);
    assert!(offset_of!(UIProgressBar, max_value) == 360);
    assert!(offset_of!(UIProgressBar, indeterminate) == 364);
    assert!(offset_of!(UIProgressBar, background_color) == 368);
    assert!(offset_of!(UIProgressBar, fill_color) == 384);
    assert!(offset_of!(UIProgressBar, corner_radius) == 400);
    assert!(offset_of!(UIProgressBar, show_text) == 404);
    assert!(offset_of!(UIProgressBar, format_text) == 408);
    assert!(offset_of!(UIProgressBar, text_color) == 416);
    assert!(offset_of!(UIProgressBar, animation_time) == 432);
    assert!(size_of::<UIProgressBar>() == 448);
};

const fn rgba(r: f32, g: f32, b: f32, a: f32) -> CVec4 {
    CVec4 { e: [r, g, b, a] }
}

/// `ui_clamp`: comparisons in the C order, so NaN passes through and
/// `min > max` returns `min` for anything below it.
#[allow(
    clippy::manual_clamp,
    reason = "f32::clamp panics on min > max and differs on NaN; this is the C helper"
)]
fn ui_clamp(v: f32, min: f32, max: f32) -> f32 {
    if v < min {
        return min;
    }
    if v > max {
        return max;
    }
    v
}

/// `ui_progressbar_render_impl`: computes the fill fraction and logs it (the
/// drawing is a TODO in C too).
unsafe extern "C" fn ui_progressbar_render_impl(widget: *mut Widget) {
    // SAFETY: the caller passes a widget or NULL; widget_is_visible handles a
    // live widget.
    if widget.is_null() || !unsafe { widget_is_visible(widget) } {
        return;
    }
    // SAFETY: render is only installed on UIProgressBar, whose base is first.
    let bar = unsafe { &*widget.cast::<UIProgressBar>() };

    let mut fraction = if bar.max_value > bar.min_value {
        (bar.value - bar.min_value) / (bar.max_value - bar.min_value)
    } else {
        0.0
    };
    fraction = ui_clamp(fraction, 0.0, 1.0);

    if bar.indeterminate {
        clog!(
            DEBUG,
            c"ui_progressbar_render_impl",
            c"ProgressBar render (Indeterminate): time=%.2f",
            f64::from(bar.animation_time)
        );
    } else {
        clog!(
            DEBUG,
            c"ui_progressbar_render_impl",
            c"ProgressBar render: %.1f%%",
            f64::from(fraction * 100.0)
        );
    }
}

/// `ui_progressbar_layout_impl`: fills in a default size for any axis that
/// is not positive, then clears `needs_layout`.
unsafe extern "C" fn ui_progressbar_layout_impl(
    widget: *mut Widget,
    available_width: f32,
    _available_height: f32,
) {
    if widget.is_null() {
        return;
    }
    // SAFETY: `widget` is a live widget.
    let size = unsafe { widget_get_size(widget) };
    let (mut x, mut y) = (size.x(), size.y());

    if x <= 0.0 {
        // fminf: f32::min also returns the other operand when one is NaN.
        x = if available_width > 0.0 {
            available_width.min(200.0)
        } else {
            200.0
        };
    }
    if y <= 0.0 {
        y = 24.0;
    }

    // SAFETY: `widget` is a live widget.
    unsafe {
        widget_set_size(widget, CVec2::new(x, y));
        (*widget).needs_layout = false;
    }
}

/// `ui_progressbar_measure_impl`: always 200 x 24.
unsafe extern "C" fn ui_progressbar_measure_impl(
    _widget: *mut Widget,
    _available_width: f32,
    _available_height: f32,
) -> CVec2 {
    CVec2::new(200.0, 24.0)
}

/// `ui_progressbar_destroy_impl`: frees the format string.
unsafe extern "C" fn ui_progressbar_destroy_impl(widget: *mut Widget) {
    if widget.is_null() {
        return;
    }
    // SAFETY: destroy is only installed on UIProgressBar.
    let bar = unsafe { &mut *widget.cast::<UIProgressBar>() };
    if !bar.format_text.is_null() {
        // SAFETY: format_text came from strdup.
        unsafe { libc::free(bar.format_text.cast()) };
        bar.format_text = ptr::null_mut();
    }
}

/// `ui_progressbar_create`: NULL if either allocation fails.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_progressbar_create(name: *const c_char) -> *mut UIProgressBar {
    // SAFETY: plain allocation; the memory is written field by field below.
    let bar: *mut UIProgressBar =
        unsafe { memory_alloc!(size_of::<UIProgressBar>(), c"ui_progressbar_create").cast() };
    if bar.is_null() {
        clog!(
            ERROR,
            c"ui_progressbar_create",
            c"Failed to allocate UI progress bar"
        );
        return ptr::null_mut();
    }

    let name = if name.is_null() {
        c"ProgressBar".as_ptr()
    } else {
        name
    };
    // SAFETY: `name` is a C string.
    let base = unsafe { widget_create(name) };
    if base.is_null() {
        // SAFETY: `bar` came from memory_alloc.
        unsafe { memory_free!(bar.cast::<c_void>(), c"ui_progressbar_create") };
        return ptr::null_mut();
    }

    // SAFETY: `bar` has room for a UIProgressBar; `base` is a live widget
    // from memory_alloc. The copy is the C memcpy, after which the name and
    // children belong to `bar` and only the shell is freed. Every other field
    // is written before `bar` is read.
    unsafe {
        ptr::copy_nonoverlapping(base.cast::<u8>(), bar.cast::<u8>(), size_of::<Widget>());
        memory_free!(base.cast::<c_void>(), c"ui_progressbar_create");

        (&raw mut (*bar).value).write(0.0);
        (&raw mut (*bar).min_value).write(0.0);
        (&raw mut (*bar).max_value).write(100.0);
        (&raw mut (*bar).indeterminate).write(false);

        (&raw mut (*bar).background_color).write(rgba(0.2, 0.2, 0.2, 1.0));
        (&raw mut (*bar).fill_color).write(rgba(0.2, 0.6, 1.0, 1.0));
        (&raw mut (*bar).text_color).write(rgba(1.0, 1.0, 1.0, 1.0));
        (&raw mut (*bar).corner_radius).write(4.0);

        (&raw mut (*bar).show_text).write(false);
        (&raw mut (*bar).format_text).write(crate::c::strdup(c"%.0f%%".as_ptr()));
        (&raw mut (*bar).animation_time).write(0.0);

        let b = &mut (*bar).base;
        b.render = Some(ui_progressbar_render_impl);
        b.layout = Some(ui_progressbar_layout_impl);
        b.measure = Some(ui_progressbar_measure_impl);
        b.destroy = Some(ui_progressbar_destroy_impl);
        // Progress bars generally don't take focus or handle input.
        b.focusable = false;

        ui_progressbar_layout_impl(&raw mut (*bar).base, 0.0, 0.0);
    }
    bar
}

/// `ui_progressbar_destroy`: runs `base.destroy` (whatever it now points
/// to), then frees the children array, the name and the bar. Like C, it
/// does not free `text`, `tooltip_text` or event handlers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_progressbar_destroy(bar: *mut UIProgressBar) {
    if bar.is_null() {
        return;
    }
    // SAFETY: `bar` is a live progress bar from ui_progressbar_create.
    unsafe {
        let base = &raw mut (*bar).base;
        if let Some(destroy) = (*base).destroy {
            destroy(base);
        }
        if !(*base).children.is_null() {
            memory_free!((*base).children.cast::<c_void>(), c"ui_progressbar_destroy");
        }
        if !(*base).name.is_null() {
            libc::free((*base).name.cast());
        }
        memory_free!(bar.cast::<c_void>(), c"ui_progressbar_destroy");
    }
}

/// `ui_progressbar_set_value`: clamps into the range and invalidates only
/// when the stored value changes (so a NaN value always invalidates).
#[unsafe(no_mangle)]
#[allow(clippy::float_cmp, reason = "the C compares with !=")]
pub unsafe extern "C" fn ui_progressbar_set_value(bar: *mut UIProgressBar, value: f32) {
    // SAFETY: `bar` is a live progress bar or NULL.
    let Some(bar) = (unsafe { bar.as_mut() }) else {
        return;
    };
    let new_value = ui_clamp(value, bar.min_value, bar.max_value);
    if bar.value != new_value {
        bar.value = new_value;
        // SAFETY: the base is a live widget.
        unsafe { widget_invalidate_redraw(&raw mut bar.base) };
    }
}

/// `ui_progressbar_get_value`: 0 for NULL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_progressbar_get_value(bar: *const UIProgressBar) -> f32 {
    // SAFETY: `bar` is a live progress bar or NULL.
    match unsafe { bar.as_ref() } {
        Some(bar) => bar.value,
        None => 0.0,
    }
}

/// `ui_progressbar_set_fraction`: maps a clamped 0..1 fraction onto the range.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_progressbar_set_fraction(bar: *mut UIProgressBar, fraction: f32) {
    // SAFETY: `bar` is a live progress bar or NULL.
    let Some(b) = (unsafe { bar.as_ref() }) else {
        return;
    };
    let fraction = ui_clamp(fraction, 0.0, 1.0);
    let val = b.min_value + fraction * (b.max_value - b.min_value);
    // SAFETY: as above.
    unsafe { ui_progressbar_set_value(bar, val) };
}

/// `ui_progressbar_set_range`: stores the range as given (even `min > max`)
/// and re-clamps the value.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_progressbar_set_range(bar: *mut UIProgressBar, min: f32, max: f32) {
    // SAFETY: `bar` is a live progress bar or NULL.
    let Some(b) = (unsafe { bar.as_mut() }) else {
        return;
    };
    b.min_value = min;
    b.max_value = max;
    let value = b.value;
    // SAFETY: as above.
    unsafe { ui_progressbar_set_value(bar, value) };
}

/// `ui_progressbar_set_indeterminate`: invalidates only on a change.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_progressbar_set_indeterminate(
    bar: *mut UIProgressBar,
    indeterminate: bool,
) {
    // SAFETY: `bar` is a live progress bar or NULL.
    let Some(bar) = (unsafe { bar.as_mut() }) else {
        return;
    };
    if bar.indeterminate != indeterminate {
        bar.indeterminate = indeterminate;
        // SAFETY: the base is a live widget.
        unsafe { widget_invalidate_redraw(&raw mut bar.base) };
    }
}

/// `ui_progressbar_set_colors`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_progressbar_set_colors(
    bar: *mut UIProgressBar,
    bg: CVec4,
    fill: CVec4,
) {
    // SAFETY: `bar` is a live progress bar or NULL.
    let Some(bar) = (unsafe { bar.as_mut() }) else {
        return;
    };
    bar.background_color = bg;
    bar.fill_color = fill;
    // SAFETY: the base is a live widget.
    unsafe { widget_invalidate_redraw(&raw mut bar.base) };
}

/// `ui_progressbar_set_show_text`: a NULL format keeps the current one.
///
/// Deliberate difference: C frees the old format before duplicating the new
/// one, so passing the bar's own `format_text` back reads freed memory. This
/// port duplicates first, then frees; for any other format the result is the
/// same.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_progressbar_set_show_text(
    bar: *mut UIProgressBar,
    show: bool,
    format: *const c_char,
) {
    // SAFETY: `bar` is a live progress bar or NULL.
    let Some(bar) = (unsafe { bar.as_mut() }) else {
        return;
    };
    bar.show_text = show;

    if !format.is_null() {
        // SAFETY: `format` is a C string; the old format came from strdup.
        unsafe {
            let new = crate::c::strdup(format);
            if !bar.format_text.is_null() {
                libc::free(bar.format_text.cast());
            }
            bar.format_text = new;
        }
    }

    // SAFETY: the base is a live widget.
    unsafe { widget_invalidate_redraw(&raw mut bar.base) };
}

/// `ui_progressbar_set_text_color`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_progressbar_set_text_color(bar: *mut UIProgressBar, color: CVec4) {
    // SAFETY: `bar` is a live progress bar or NULL.
    let Some(bar) = (unsafe { bar.as_mut() }) else {
        return;
    };
    bar.text_color = color;
    // SAFETY: the base is a live widget.
    unsafe { widget_invalidate_redraw(&raw mut bar.base) };
}

/// `ui_progressbar_get_widget`: the embedded base, or NULL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_progressbar_get_widget(bar: *mut UIProgressBar) -> *mut Widget {
    if bar.is_null() {
        return ptr::null_mut();
    }
    // SAFETY: `bar` is non-null; this only computes the field address.
    unsafe { &raw mut (*bar).base }
}
