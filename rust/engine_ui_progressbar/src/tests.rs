//! Unit tests against the stand-ins in `stubs.rs`. The C comparison is
//! `tests/parity/progressbar_parity_test.c`.

use core::ffi::CStr;
use core::ptr;

use engine_math::ffi::CVec4;

use crate::progressbar::*;
use crate::stubs::{FAIL_ALLOC, FAIL_WIDGET_CREATE, LIVE_ALLOCS, LOGS, REDRAWS, SET_SIZES};

fn rgba(c: CVec4) -> [f32; 4] {
    // SAFETY: every bit pattern is a valid [f32; 4].
    unsafe { c.e }
}

fn new_bar() -> *mut UIProgressBar {
    // SAFETY: plain create.
    let bar = unsafe { ui_progressbar_create(c"bar".as_ptr()) };
    assert!(!bar.is_null());
    bar
}

fn render(bar: *mut UIProgressBar) -> Vec<(i32, String)> {
    LOGS.with_borrow_mut(Vec::clear);
    // SAFETY: `bar` is live and render is installed.
    unsafe {
        let base = ui_progressbar_get_widget(bar);
        ((*base).render.unwrap())(base);
    }
    LOGS.take()
}

#[test]
fn create_sets_the_c_defaults_and_lays_out() {
    let live = LIVE_ALLOCS.get();
    SET_SIZES.with_borrow_mut(Vec::clear);
    let bar = new_bar();
    // SAFETY: `bar` is live.
    unsafe {
        let b = &*bar;
        assert_eq!(CStr::from_ptr(b.base.name), c"bar");
        assert_eq!((b.value, b.min_value, b.max_value), (0.0, 0.0, 100.0));
        assert!(!b.indeterminate && !b.show_text && !b.base.focusable);
        assert_eq!(rgba(b.background_color), [0.2, 0.2, 0.2, 1.0]);
        assert_eq!(rgba(b.fill_color), [0.2, 0.6, 1.0, 1.0]);
        assert_eq!(rgba(b.text_color), [1.0; 4]);
        assert_eq!(b.corner_radius, 4.0);
        assert_eq!(b.animation_time, 0.0);
        assert_eq!(CStr::from_ptr(b.format_text), c"%.0f%%");
        assert_eq!((b.base.size.x(), b.base.size.y()), (200.0, 24.0));
        assert!(!b.base.needs_layout);
        assert!(b.base.render.is_some() && b.base.layout.is_some());
        assert!(b.base.measure.is_some() && b.base.destroy.is_some());
        assert!(b.base.handle_event.is_none());
        // the widget shell was freed; only the bar remains
        assert_eq!(LIVE_ALLOCS.get(), live + 1);
        ui_progressbar_destroy(bar);
    }
    assert_eq!(LIVE_ALLOCS.get(), live);
    assert_eq!(SET_SIZES.take(), vec![(200.0, 24.0)]);
}

#[test]
fn null_name_uses_the_default() {
    // SAFETY: plain create/destroy.
    unsafe {
        let bar = ui_progressbar_create(ptr::null());
        assert_eq!(CStr::from_ptr((*bar).base.name), c"ProgressBar");
        ui_progressbar_destroy(bar);
    }
}

#[test]
fn failed_allocations_return_null_and_leak_nothing() {
    let live = LIVE_ALLOCS.get();
    LOGS.with_borrow_mut(Vec::clear);
    FAIL_ALLOC.set(true);
    // SAFETY: plain create.
    assert!(unsafe { ui_progressbar_create(c"x".as_ptr()) }.is_null());
    FAIL_ALLOC.set(false);
    assert_eq!(
        LOGS.take(),
        vec![(4, "Failed to allocate UI progress bar".to_owned())]
    );

    FAIL_WIDGET_CREATE.set(true);
    // SAFETY: plain create.
    assert!(unsafe { ui_progressbar_create(c"x".as_ptr()) }.is_null());
    FAIL_WIDGET_CREATE.set(false);
    assert_eq!(LIVE_ALLOCS.get(), live);
    assert!(LOGS.take().is_empty());
}

#[test]
fn set_value_clamps_and_redraws_only_on_change() {
    let bar = new_bar();
    // SAFETY: `bar` is live.
    unsafe {
        let r0 = REDRAWS.get();
        ui_progressbar_set_value(bar, 150.0);
        assert_eq!(ui_progressbar_get_value(bar), 100.0);
        ui_progressbar_set_value(bar, 120.0); // clamps to the same 100
        assert_eq!(REDRAWS.get(), r0 + 1);
        ui_progressbar_set_value(bar, -5.0);
        assert_eq!(ui_progressbar_get_value(bar), 0.0);
        // NaN passes the clamp and never compares equal, so it always redraws.
        let r1 = REDRAWS.get();
        ui_progressbar_set_value(bar, f32::NAN);
        ui_progressbar_set_value(bar, f32::NAN);
        assert!(ui_progressbar_get_value(bar).is_nan());
        assert_eq!(REDRAWS.get(), r1 + 2);
        ui_progressbar_destroy(bar);
    }
}

#[test]
fn range_reclamps_and_keeps_inverted_bounds() {
    let bar = new_bar();
    // SAFETY: `bar` is live.
    unsafe {
        ui_progressbar_set_value(bar, 50.0);
        ui_progressbar_set_range(bar, 60.0, 80.0);
        assert_eq!(ui_progressbar_get_value(bar), 60.0);
        // min > max: anything below min becomes min, even though it is > max.
        ui_progressbar_set_range(bar, 90.0, 10.0);
        assert_eq!(((*bar).min_value, (*bar).max_value), (90.0, 10.0));
        assert_eq!(ui_progressbar_get_value(bar), 90.0);
        ui_progressbar_set_value(bar, 95.0);
        assert_eq!(ui_progressbar_get_value(bar), 10.0);
        ui_progressbar_destroy(bar);
    }
}

#[test]
fn fraction_maps_onto_the_range() {
    let bar = new_bar();
    // SAFETY: `bar` is live.
    unsafe {
        ui_progressbar_set_range(bar, 10.0, 30.0);
        ui_progressbar_set_fraction(bar, 0.25);
        assert_eq!(ui_progressbar_get_value(bar), 15.0);
        ui_progressbar_set_fraction(bar, 7.0);
        assert_eq!(ui_progressbar_get_value(bar), 30.0);
        ui_progressbar_set_fraction(bar, f32::NAN);
        assert!(ui_progressbar_get_value(bar).is_nan());
        ui_progressbar_destroy(bar);
    }
}

#[test]
fn render_logs_the_fraction_or_the_animation_time() {
    let bar = new_bar();
    // SAFETY: `bar` is live.
    unsafe {
        ui_progressbar_set_value(bar, 25.0);
        assert_eq!(
            render(bar),
            vec![(1, "ProgressBar render: %.1f%%".to_owned())]
        );
        ui_progressbar_set_indeterminate(bar, true);
        assert!((*bar).indeterminate);
        assert_eq!(
            render(bar),
            vec![(
                1,
                "ProgressBar render (Indeterminate): time=%.2f".to_owned()
            )]
        );
        (*bar).base.visible = false;
        assert!(render(bar).is_empty());
        ((*bar).base.render.unwrap())(ptr::null_mut());
        ui_progressbar_destroy(bar);
    }
}

#[test]
fn layout_fills_only_non_positive_axes() {
    let bar = new_bar();
    // SAFETY: `bar` is live.
    unsafe {
        let base = ui_progressbar_get_widget(bar);
        let layout = (*base).layout.unwrap();
        (*base).size = crate::CVec2::new(0.0, 40.0);
        layout(base, 120.0, 0.0);
        assert_eq!(((*base).size.x(), (*base).size.y()), (120.0, 40.0));
        (*base).size = crate::CVec2::new(-1.0, -1.0);
        layout(base, 999.0, 0.0);
        assert_eq!(((*base).size.x(), (*base).size.y()), (200.0, 24.0));
        (*base).size = crate::CVec2::new(-1.0, 5.0);
        layout(base, f32::NAN, 0.0);
        assert_eq!((*base).size.x(), 200.0);
        assert!(!(*base).needs_layout);
        layout(ptr::null_mut(), 1.0, 1.0);

        let m = ((*base).measure.unwrap())(ptr::null_mut(), 1.0, 2.0);
        assert_eq!((m.x(), m.y()), (200.0, 24.0));
        ui_progressbar_destroy(bar);
    }
}

#[test]
fn show_text_replaces_or_keeps_the_format() {
    let bar = new_bar();
    // SAFETY: `bar` is live.
    unsafe {
        ui_progressbar_set_show_text(bar, true, c"%.2f".as_ptr());
        assert!((*bar).show_text);
        assert_eq!(CStr::from_ptr((*bar).format_text), c"%.2f");
        ui_progressbar_set_show_text(bar, false, ptr::null());
        assert!(!(*bar).show_text);
        assert_eq!(CStr::from_ptr((*bar).format_text), c"%.2f");
        // Passing the bar's own format back is safe here (C reads freed memory).
        ui_progressbar_set_show_text(bar, true, (*bar).format_text);
        assert_eq!(CStr::from_ptr((*bar).format_text), c"%.2f");
        ui_progressbar_destroy(bar);
    }
}

#[test]
fn colors_store_and_redraw() {
    let bar = new_bar();
    let c = |v: f32| CVec4 {
        e: [v, v + 0.1, v + 0.2, v + 0.3],
    };
    // SAFETY: `bar` is live.
    unsafe {
        let r0 = REDRAWS.get();
        ui_progressbar_set_colors(bar, c(0.1), c(0.5));
        ui_progressbar_set_text_color(bar, c(0.7));
        assert_eq!(rgba((*bar).background_color), rgba(c(0.1)));
        assert_eq!(rgba((*bar).fill_color), rgba(c(0.5)));
        assert_eq!(rgba((*bar).text_color), rgba(c(0.7)));
        assert_eq!(REDRAWS.get(), r0 + 2);
        ui_progressbar_destroy(bar);
    }
}

#[test]
fn null_bar_is_ignored_everywhere() {
    let z = CVec4 { e: [0.0; 4] };
    // SAFETY: every export checks for NULL.
    unsafe {
        let r0 = REDRAWS.get();
        ui_progressbar_destroy(ptr::null_mut());
        ui_progressbar_set_value(ptr::null_mut(), 1.0);
        assert_eq!(ui_progressbar_get_value(ptr::null()), 0.0);
        ui_progressbar_set_fraction(ptr::null_mut(), 0.5);
        ui_progressbar_set_range(ptr::null_mut(), 0.0, 1.0);
        ui_progressbar_set_indeterminate(ptr::null_mut(), true);
        ui_progressbar_set_colors(ptr::null_mut(), z, z);
        ui_progressbar_set_show_text(ptr::null_mut(), true, c"x".as_ptr());
        ui_progressbar_set_text_color(ptr::null_mut(), z);
        assert!(ui_progressbar_get_widget(ptr::null_mut()).is_null());
        assert_eq!(REDRAWS.get(), r0);
    }
}
