//! Unit tests. The C functions the crate calls are stood in for by the
//! `stubs` module: a copy of the `widget.c` behaviour the slider relies on,
//! a malloc-backed allocator that counts live blocks, and a logger that keeps
//! the messages' format strings.

use super::*;
use core::ffi::{CStr, c_int};
use std::cell::RefCell;

mod stubs {
    use super::super::types::{Vec2, Vec4, Widget};
    use core::ffi::{CStr, c_char, c_int, c_void};
    use std::cell::{Cell, RefCell};

    unsafe extern "C" {
        fn malloc(size: usize) -> *mut c_void;
        fn calloc(n: usize, size: usize) -> *mut c_void;
    }

    thread_local! {
        pub(super) static LIVE: Cell<i64> = const { Cell::new(0) };
        pub(super) static FAIL_ALLOC: Cell<bool> = const { Cell::new(false) };
        pub(super) static FAIL_WIDGET: Cell<bool> = const { Cell::new(false) };
        pub(super) static LOG: RefCell<Vec<(c_int, String)>> = const { RefCell::new(Vec::new()) };
        static NEXT_ID: Cell<u32> = const { Cell::new(1) };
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
        LIVE.set(LIVE.get() + 1);
        // SAFETY: plain malloc. Filled with a pattern so a field the port
        // forgets to set shows up.
        unsafe {
            let p = malloc(size);
            core::ptr::write_bytes(p.cast::<u8>(), 0xA5, size);
            p
        }
    }

    #[unsafe(no_mangle)]
    extern "C" fn unified_memory_free(
        ptr: *mut c_void,
        _file: *const c_char,
        _line: c_int,
        _function: *const c_char,
    ) {
        if !ptr.is_null() {
            LIVE.set(LIVE.get() - 1);
            // SAFETY: from malloc above.
            unsafe { super::super::c::free(ptr) };
        }
    }

    /// Non-variadic stand-in: keeps the level and the format string.
    #[unsafe(no_mangle)]
    extern "C" fn unified_logger_log(
        level: c_int,
        _category: c_int,
        _file: *const c_char,
        _line: c_int,
        _function: *const c_char,
        format: *const c_char,
    ) {
        // SAFETY: the crate always passes a literal format.
        let f = unsafe { CStr::from_ptr(format) };
        LOG.with(|l| {
            l.borrow_mut()
                .push((level, f.to_string_lossy().into_owned()))
        });
    }

    #[unsafe(no_mangle)]
    unsafe extern "C" fn widget_create(name: *const c_char) -> *mut Widget {
        if FAIL_WIDGET.get() {
            return core::ptr::null_mut();
        }
        LIVE.set(LIVE.get() + 1);
        // SAFETY: zeroed memory is a valid Widget (all pointers NULL, all
        // function slots None); `name` is a C string. The name copy is made
        // with malloc (the crate frees it with `free`), not `strdup`, which
        // the MSVC C runtime does not export under that name.
        unsafe {
            let w = calloc(1, size_of::<Widget>()).cast::<Widget>();
            (*w).id = NEXT_ID.get();
            NEXT_ID.set(NEXT_ID.get() + 1);
            let bytes = CStr::from_ptr(name).to_bytes_with_nul();
            let copy = malloc(bytes.len()).cast::<u8>();
            core::ptr::copy_nonoverlapping(bytes.as_ptr(), copy, bytes.len());
            (*w).name = copy.cast();
            (*w).visible = true;
            (*w).enabled = true;
            (*w).hoverable = true;
            (*w).max_size = Vec2::new(f32::MAX, f32::MAX);
            (*w).border_color = Vec4::new(0.0, 0.0, 0.0, 1.0);
            (*w).text_color = Vec4::new(1.0, 1.0, 1.0, 1.0);
            (*w).opacity = 1.0;
            (*w).dirty = true;
            (*w).needs_layout = true;
            (*w).needs_redraw = true;
            w
        }
    }

    #[unsafe(no_mangle)]
    unsafe extern "C" fn widget_is_visible(w: *const Widget) -> bool {
        !w.is_null() && unsafe { (*w).visible }
    }
    #[unsafe(no_mangle)]
    unsafe extern "C" fn widget_is_enabled(w: *const Widget) -> bool {
        !w.is_null() && unsafe { (*w).enabled }
    }
    #[unsafe(no_mangle)]
    unsafe extern "C" fn widget_is_focused(w: *const Widget) -> bool {
        !w.is_null() && unsafe { (*w).focused }
    }
    #[unsafe(no_mangle)]
    unsafe extern "C" fn widget_is_hover(w: *const Widget) -> bool {
        !w.is_null() && unsafe { (*w).state == 1 }
    }
    #[unsafe(no_mangle)]
    unsafe extern "C" fn widget_get_position(w: *const Widget) -> Vec2 {
        unsafe { (*w).position }
    }
    #[unsafe(no_mangle)]
    unsafe extern "C" fn widget_get_size(w: *const Widget) -> Vec2 {
        unsafe { (*w).size }
    }
    #[unsafe(no_mangle)]
    unsafe extern "C" fn widget_set_size(w: *mut Widget, size: Vec2) {
        unsafe {
            let x = (*w).min_size.x().max((*w).max_size.x().min(size.x()));
            let y = (*w).min_size.y().max((*w).max_size.y().min(size.y()));
            if (*w).size.x() != x || (*w).size.y() != y {
                (*w).size = Vec2::new(x, y);
                (*w).dirty = true;
                (*w).needs_layout = true;
            }
        }
    }
    #[unsafe(no_mangle)]
    unsafe extern "C" fn widget_set_state(w: *mut Widget, state: u32) {
        unsafe {
            (*w).state = state;
            (*w).needs_redraw = true;
            (*w).dirty = true;
        }
    }
    #[unsafe(no_mangle)]
    unsafe extern "C" fn widget_set_focused(w: *mut Widget, focused: bool) {
        unsafe {
            if !(*w).focusable || (*w).focused == focused {
                return;
            }
            (*w).focused = focused;
            (*w).state = if focused { 3 } else { 0 };
            (*w).dirty = true;
        }
    }
    #[unsafe(no_mangle)]
    unsafe extern "C" fn widget_contains_point(w: *const Widget, p: Vec2) -> bool {
        unsafe {
            (*w).visible
                && p.x() >= 0.0
                && p.x() <= (*w).size.x()
                && p.y() >= 0.0
                && p.y() <= (*w).size.y()
        }
    }
    #[unsafe(no_mangle)]
    unsafe extern "C" fn widget_invalidate_layout(w: *mut Widget) {
        unsafe {
            (*w).needs_layout = true;
            (*w).dirty = true;
        }
    }
    #[unsafe(no_mangle)]
    unsafe extern "C" fn widget_invalidate_redraw(w: *mut Widget) {
        unsafe {
            (*w).needs_redraw = true;
            (*w).dirty = true;
        }
    }
}

use stubs::{FAIL_ALLOC, FAIL_WIDGET, LIVE, LOG};

thread_local! {
    static CALLS: RefCell<Vec<(usize, f32, usize)>> = const { RefCell::new(Vec::new()) };
}

unsafe extern "C" fn record(slider: *mut UISlider, value: f32, ud: *mut c_void) {
    CALLS.with(|c| c.borrow_mut().push((slider as usize, value, ud as usize)));
}

fn calls() -> Vec<(usize, f32, usize)> {
    CALLS.with(|c| core::mem::take(&mut *c.borrow_mut()))
}

fn logs() -> Vec<(c_int, String)> {
    LOG.with(|l| core::mem::take(&mut *l.borrow_mut()))
}

fn mouse(kind: u32, button: u32, x: f32, y: f32) -> UIEvent {
    // SAFETY: all-zero is a valid UIEvent.
    let mut e: UIEvent = unsafe { core::mem::zeroed() };
    e.r#type = kind;
    e.data.mouse = UIMouseEvent {
        position: Vec2::new(x, y),
        global_position: Vec2::new(x, y),
        button,
        wheel_delta: 0.0,
        click_count: 1,
    };
    e
}

fn wheel(delta: f32) -> UIEvent {
    let mut e = mouse(UI_EVENT_MOUSE_WHEEL, 0, 0.0, 0.0);
    e.data.mouse.wheel_delta = delta;
    e
}

fn key(code: u32) -> UIEvent {
    // SAFETY: all-zero is a valid UIEvent.
    let mut e: UIEvent = unsafe { core::mem::zeroed() };
    e.r#type = UI_EVENT_KEY_DOWN;
    e.data.keyboard = UIKeyboardEvent {
        key_code: code,
        scan_code: 0,
        repeat: false,
        character: 0,
    };
    e
}

unsafe fn send(s: *mut UISlider, e: &mut UIEvent) -> bool {
    unsafe { ((*s).base.handle_event.unwrap())(&raw mut (*s).base, e) }
}

#[test]
fn clamp_and_snap_match_c() {
    assert_eq!(ui_clamp(5.0, 0.0, 1.0), 1.0);
    assert_eq!(ui_clamp(-5.0, 0.0, 1.0), 0.0);
    assert!(ui_clamp(f32::NAN, 0.0, 1.0).is_nan());
    // min > max: below min gives min, above min gives max.
    assert_eq!(ui_clamp(0.0, 10.0, 1.0), 10.0);
    assert_eq!(ui_clamp(20.0, 10.0, 1.0), 1.0);
    assert_eq!(snap_value(0.37, 0.0, 0.0), 0.37);
    assert_eq!(snap_value(0.37, 0.0001, 0.0), 0.37);
    assert_eq!(snap_value(0.37, 0.25, 0.0), 0.25);
    assert_eq!(snap_value(0.375, 0.25, 0.0), 0.5); // half away from zero
    assert_eq!(snap_value(-0.375, 0.25, 0.0), -0.5);
    assert_eq!(snap_value(7.0, 5.0, 1.0), 6.0);
    assert!(snap_value(1.0, f32::NAN, 0.0).is_nan());
}

#[test]
fn create_sets_defaults_and_sizes() {
    let _ = logs();
    unsafe {
        let s = ui_slider_create(c"vol".as_ptr(), 2.0, 0.0, 1.0, UI_ORIENTATION_HORIZONTAL);
        assert!(!s.is_null());
        assert_eq!(ui_slider_get_value(s), 1.0); // clamped
        assert_eq!(CStr::from_ptr((*s).base.name).to_str().unwrap(), "vol");
        assert_eq!(((*s).min_value, (*s).max_value, (*s).step), (0.0, 1.0, 0.0));
        assert_eq!((*s).track_color.e, [0.3, 0.3, 0.3, 1.0]);
        assert_eq!((*s).fill_color.e, [0.2, 0.6, 1.0, 1.0]);
        assert_eq!((*s).handle_color.e, [0.9, 0.9, 0.9, 1.0]);
        assert_eq!((*s).handle_hover_color.e, [1.0, 1.0, 1.0, 1.0]);
        assert_eq!((*s).handle_pressed_color.e, [0.8, 0.8, 0.8, 1.0]);
        assert_eq!(
            ((*s).track_thickness, (*s).handle_size, (*s).handle_radius),
            (4.0, 16.0, 8.0)
        );
        assert_eq!((*s).hover_progress, 0.0);
        assert!(!(*s).is_dragging);
        assert!((*s).on_value_changed.is_none());
        assert!((*s).user_data.is_null());
        assert!((*s).base.focusable && (*s).base.hoverable);
        assert!(!(*s).base.needs_layout);
        assert_eq!(((*s).base.size.x(), (*s).base.size.y()), (200.0, 20.0));
        let m = ((*s).base.measure.unwrap())(&raw mut (*s).base, 0.0, 0.0);
        assert_eq!((m.x(), m.y()), (200.0, 20.0));
        assert_eq!(ui_slider_get_widget(s), s.cast::<Widget>());
        assert_eq!(
            logs().last().unwrap(),
            &(2, "Created UI slider: %s (%.2f - %.2f)".to_string())
        );
        ui_slider_destroy(s);

        let s = ui_slider_create(ptr::null(), 0.5, 0.0, 1.0, UI_ORIENTATION_VERTICAL);
        assert_eq!(CStr::from_ptr((*s).base.name).to_str().unwrap(), "Slider");
        assert_eq!(((*s).base.size.x(), (*s).base.size.y()), (20.0, 200.0));
        let m = ((*s).base.measure.unwrap())(&raw mut (*s).base, 0.0, 0.0);
        assert_eq!((m.x(), m.y()), (20.0, 200.0));
        ui_slider_destroy(s);
    }
    assert_eq!(LIVE.get(), 0);
}

#[test]
fn allocation_failures_return_null_without_leaks() {
    FAIL_ALLOC.set(true);
    let _ = logs();
    unsafe { assert!(ui_slider_create(c"a".as_ptr(), 0.0, 0.0, 1.0, 0).is_null()) };
    FAIL_ALLOC.set(false);
    assert_eq!(
        logs(),
        vec![(4, "Failed to allocate UI slider".to_string())]
    );
    FAIL_WIDGET.set(true);
    unsafe { assert!(ui_slider_create(c"a".as_ptr(), 0.0, 0.0, 1.0, 0).is_null()) };
    FAIL_WIDGET.set(false);
    assert_eq!(LIVE.get(), 0);
}

#[test]
fn set_value_clamps_snaps_and_calls_back_on_change() {
    unsafe {
        let s = ui_slider_create(ptr::null(), 0.0, 0.0, 10.0, 0);
        ui_slider_set_on_value_changed(s, Some(record), 7usize as *mut c_void);
        let _ = calls();
        ui_slider_set_value(s, 0.0);
        assert!(calls().is_empty());
        ui_slider_set_value(s, 42.0);
        assert_eq!(calls(), vec![(s as usize, 10.0, 7)]);
        ui_slider_set_step(s, 3.0);
        ui_slider_set_value(s, 10.0);
        // Clamp then snap: 10 snaps to 9 (3 steps).
        assert_eq!(ui_slider_get_value(s), 9.0);
        ui_slider_set_value(s, 10.6);
        // 10 / 3 rounds to 3 steps again; no change, no callback.
        assert_eq!(calls(), vec![(s as usize, 9.0, 7)]);
        ui_slider_set_step(s, 4.0);
        ui_slider_set_value(s, 10.0);
        // 10 / 4 = 2.5 rounds away from zero to 3 steps: 12, above the range.
        assert_eq!(ui_slider_get_value(s), 12.0);
        // NaN never compares equal: every NaN set calls back.
        let _ = calls();
        ui_slider_set_value(s, f32::NAN);
        ui_slider_set_value(s, f32::NAN);
        assert_eq!(calls().len(), 2);
        // set_range re-applies the value.
        ui_slider_set_step(s, 0.0);
        ui_slider_set_value(s, 5.0);
        ui_slider_set_range(s, 0.0, 2.0);
        assert_eq!(ui_slider_get_value(s), 2.0);
        ui_slider_set_on_value_changed(s, None, ptr::null_mut());
        ui_slider_set_value(s, 1.0);
        assert!(calls().iter().all(|c| c.1 != 1.0));
        ui_slider_destroy(s);
    }
}

#[test]
fn dragging_maps_position_to_value() {
    unsafe {
        let s = ui_slider_create(ptr::null(), 0.0, 0.0, 100.0, 0);
        // 200 wide, handle 16: track 184 from x = 8.
        let mut e = mouse(UI_EVENT_MOUSE_DOWN, UI_MOUSE_BUTTON_LEFT, 100.0, 5.0);
        assert!(send(s, &mut e) && e.handled);
        assert!((*s).is_dragging);
        assert_eq!((*s).base.state, 3); // PRESSED, then focused
        assert_eq!(ui_slider_get_value(s), 50.0);
        let mut e = mouse(UI_EVENT_MOUSE_MOVE, 0, 500.0, 5.0);
        assert!(send(s, &mut e));
        assert_eq!(ui_slider_get_value(s), 100.0);
        let mut e = mouse(UI_EVENT_MOUSE_MOVE, 0, -500.0, 5.0);
        assert!(send(s, &mut e));
        assert_eq!(ui_slider_get_value(s), 0.0);
        // Leaving while dragging keeps the state.
        let mut e = mouse(UI_EVENT_MOUSE_LEAVE, 0, 0.0, 0.0);
        assert!(!send(s, &mut e));
        assert_eq!((*s).base.state, 3);
        // Release outside: NORMAL.
        let mut e = mouse(UI_EVENT_MOUSE_UP, UI_MOUSE_BUTTON_LEFT, -1.0, 5.0);
        assert!(send(s, &mut e));
        assert!(!(*s).is_dragging);
        assert_eq!((*s).base.state, WIDGET_STATE_NORMAL);
        // Not dragging: move and release are ignored.
        let mut e = mouse(UI_EVENT_MOUSE_MOVE, 0, 92.0, 5.0);
        assert!(!send(s, &mut e));
        let mut e = mouse(UI_EVENT_MOUSE_UP, UI_MOUSE_BUTTON_LEFT, 1.0, 5.0);
        assert!(!send(s, &mut e));
        // Press outside or with the right button: ignored.
        let mut e = mouse(UI_EVENT_MOUSE_DOWN, UI_MOUSE_BUTTON_LEFT, -1.0, 5.0);
        assert!(!send(s, &mut e));
        let mut e = mouse(UI_EVENT_MOUSE_DOWN, 2, 1.0, 5.0);
        assert!(!send(s, &mut e) && !e.handled);

        // Vertical with a step, the widget moved: y from the top.
        ui_slider_set_orientation(s, UI_ORIENTATION_VERTICAL);
        (*s).base.size = Vec2::new(20.0, 116.0);
        (*s).base.position = Vec2::new(0.0, 4.0);
        ui_slider_set_step(s, 30.0);
        let mut e = mouse(
            UI_EVENT_MOUSE_DOWN,
            UI_MOUSE_BUTTON_LEFT,
            5.0,
            4.0 + 8.0 + 80.0,
        );
        assert!(send(s, &mut e));
        // t = 0.8 -> 80, snapped to 90.
        assert_eq!(ui_slider_get_value(s), 90.0);
        // Release inside: HOVER.
        let mut e = mouse(UI_EVENT_MOUSE_UP, UI_MOUSE_BUTTON_LEFT, 5.0, 5.0);
        assert!(send(s, &mut e));
        assert_eq!((*s).base.state, WIDGET_STATE_HOVER);
        ui_slider_destroy(s);
    }
}

#[test]
fn wheel_and_keys_step_the_value() {
    unsafe {
        let s = ui_slider_create(ptr::null(), 50.0, 0.0, 100.0, 0);
        // Neither hovered nor focused: ignored.
        let mut e = wheel(1.0);
        assert!(!send(s, &mut e));
        let mut e = mouse(UI_EVENT_MOUSE_ENTER, 0, 0.0, 0.0);
        assert!(!send(s, &mut e));
        assert_eq!((*s).base.state, WIDGET_STATE_HOVER);
        let mut e = wheel(2.0);
        assert!(send(s, &mut e) && e.handled);
        assert_eq!(ui_slider_get_value(s), 60.0); // 2 * 5% of 100
        let mut e = key(39);
        assert!(!send(s, &mut e)); // not focused
        (*s).base.focused = true;
        ui_slider_set_step(s, 1.0);
        for (code, want) in [(39, 61.0), (38, 62.0), (37, 61.0), (40, 60.0)] {
            let mut e = key(code);
            assert!(send(s, &mut e) && e.handled);
            assert_eq!(ui_slider_get_value(s), want);
        }
        let mut e = key(65);
        assert!(!send(s, &mut e) && !e.handled);
        (*s).base.enabled = false;
        let mut e = key(39);
        assert!(!send(s, &mut e));
        assert!(!((*s).base.handle_event.unwrap())(
            &raw mut (*s).base,
            ptr::null_mut()
        ));
        assert!(!((*s).base.handle_event.unwrap())(ptr::null_mut(), &mut e));
        ui_slider_destroy(s);
    }
}

#[test]
fn layout_render_colors_and_handle_size() {
    unsafe {
        let s = ui_slider_create(ptr::null(), 0.0, 0.0, 1.0, 0);
        (*s).base.size = Vec2::new(0.0, 0.0);
        ((*s).base.layout.unwrap())(&raw mut (*s).base, 120.0, 0.0);
        assert_eq!(((*s).base.size.x(), (*s).base.size.y()), (120.0, 20.0));
        // A positive size is left alone.
        (*s).base.size = Vec2::new(5.0, 5.0);
        ((*s).base.layout.unwrap())(&raw mut (*s).base, 0.0, 0.0);
        assert_eq!((*s).base.size.x(), 5.0);
        ui_slider_set_handle_size(s, 10.0);
        assert_eq!(((*s).handle_size, (*s).handle_radius), (10.0, 5.0));
        assert!((*s).base.needs_layout);
        let red = Vec4::new(1.0, 0.0, 0.0, 1.0);
        ui_slider_set_colors(s, red, red, red);
        assert_eq!((*s).handle_color.e, [1.0, 0.0, 0.0, 1.0]);
        let _ = logs();
        ((*s).base.render.unwrap())(&raw mut (*s).base);
        assert_eq!(
            logs(),
            vec![(1, "Slider render: val=%.2f [%.2f, %.2f]".to_string())]
        );
        (*s).base.visible = false;
        ((*s).base.render.unwrap())(&raw mut (*s).base);
        assert!(logs().is_empty());
        ((*s).base.destroy.unwrap())(&raw mut (*s).base);
        ui_slider_destroy(s);
    }
}

#[test]
fn null_arguments_are_ignored() {
    unsafe {
        ui_slider_destroy(ptr::null_mut());
        ui_slider_set_value(ptr::null_mut(), 1.0);
        assert_eq!(ui_slider_get_value(ptr::null()), 0.0);
        ui_slider_set_range(ptr::null_mut(), 0.0, 1.0);
        ui_slider_set_step(ptr::null_mut(), 1.0);
        ui_slider_set_orientation(ptr::null_mut(), 1);
        let v = Vec4::new(0.0, 0.0, 0.0, 0.0);
        ui_slider_set_colors(ptr::null_mut(), v, v, v);
        ui_slider_set_handle_size(ptr::null_mut(), 1.0);
        ui_slider_set_on_value_changed(ptr::null_mut(), Some(record), ptr::null_mut());
        assert!(ui_slider_get_widget(ptr::null_mut()).is_null());
        render_impl(ptr::null_mut());
        layout_impl(ptr::null_mut(), 0.0, 0.0);
        destroy_impl(ptr::null_mut());
        let m = measure_impl(ptr::null_mut(), 0.0, 0.0);
        assert_eq!((m.x(), m.y()), (0.0, 0.0));
    }
}
