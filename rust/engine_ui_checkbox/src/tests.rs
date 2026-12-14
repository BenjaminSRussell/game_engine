//! Unit tests. The C functions the crate calls are stood in for by the
//! `stubs` module: a copy of the `widget.c` behaviour the checkbox relies on,
//! a malloc-backed allocator that counts live blocks, and a logger that keeps
//! the formatted messages' format strings.

use super::*;
use core::ffi::{CStr, c_int};
use std::cell::RefCell;

mod stubs {
    use super::super::types::{Vec2, Vec4, Widget};
    use core::ffi::{c_char, c_int, c_void};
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
        let f = unsafe { core::ffi::CStr::from_ptr(format) };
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
        // function slots None); `name` is a C string.
        unsafe {
            let w = calloc(1, size_of::<Widget>()).cast::<Widget>();
            (*w).id = NEXT_ID.get();
            NEXT_ID.set(NEXT_ID.get() + 1);
            (*w).name = super::super::c::strdup(name);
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
    unsafe extern "C" fn widget_get_state(w: *const Widget) -> u32 {
        unsafe { (*w).state }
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
    static CALLS: RefCell<Vec<(usize, bool, usize)>> = const { RefCell::new(Vec::new()) };
}

unsafe extern "C" fn record(cb: *mut UICheckBox, checked: bool, ud: *mut c_void) {
    CALLS.with(|c| c.borrow_mut().push((cb as usize, checked, ud as usize)));
}

fn calls() -> Vec<(usize, bool, usize)> {
    CALLS.with(|c| core::mem::take(&mut *c.borrow_mut()))
}

fn logs() -> Vec<(c_int, String)> {
    LOG.with(|l| core::mem::take(&mut *l.borrow_mut()))
}

fn label(cb: *const UICheckBox) -> Option<String> {
    // SAFETY: test checkboxes are live.
    unsafe {
        let l = (*cb).label;
        (!l.is_null()).then(|| CStr::from_ptr(l).to_string_lossy().into_owned())
    }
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

fn key(code: u32) -> UIEvent {
    // SAFETY: all-zero is a valid UIEvent.
    let mut e: UIEvent = unsafe { core::mem::zeroed() };
    e.r#type = UI_EVENT_KEY_PRESS;
    e.data.keyboard = UIKeyboardEvent {
        key_code: code,
        scan_code: 0,
        repeat: false,
        character: 0,
    };
    e
}

unsafe fn send(cb: *mut UICheckBox, e: &mut UIEvent) -> bool {
    unsafe { ((*cb).base.handle_event.unwrap())(&raw mut (*cb).base, e) }
}

#[test]
fn create_sets_defaults_and_sizes_to_fit() {
    let _ = logs();
    unsafe {
        let cb = ui_checkbox_create(c"opt".as_ptr(), c"Enable".as_ptr(), true);
        assert!(!cb.is_null());
        assert!(ui_checkbox_is_checked(cb));
        assert_eq!(label(cb).as_deref(), Some("Enable"));
        assert_eq!(CStr::from_ptr((*cb).base.name).to_str().unwrap(), "opt");
        assert_eq!((*cb).box_size, 16.0);
        assert_eq!((*cb).corner_radius, 2.0);
        assert_eq!((*cb).text_padding, 8.0);
        assert_eq!((*cb).box_color.e, [0.2, 0.2, 0.2, 1.0]);
        assert_eq!((*cb).check_color.e, [0.2, 0.8, 0.2, 1.0]);
        assert_eq!((*cb).text_color.e, [1.0, 1.0, 1.0, 1.0]);
        assert_eq!((*cb).hover_color.e, [0.3, 0.3, 0.3, 1.0]);
        assert!((*cb).on_toggled.is_none());
        assert!((*cb).user_data.is_null());
        assert!((*cb).base.focusable && (*cb).base.hoverable);
        assert!(!(*cb).base.needs_layout);
        // 16 + 6 * 8 + 8 wide, max(16, 20) tall.
        assert_eq!((*cb).base.size.x(), 72.0);
        assert_eq!((*cb).base.size.y(), 20.0);
        let m = ((*cb).base.measure.unwrap())(&raw mut (*cb).base, 0.0, 0.0);
        assert_eq!((m.x(), m.y()), (72.0, 20.0));
        assert_eq!(ui_checkbox_get_widget(cb), cb.cast::<Widget>());
        let log = logs();
        assert_eq!(
            log.last().unwrap(),
            &(2, "Created UI checkbox: %s (%s)".to_string())
        );
        ui_checkbox_destroy(cb);
    }
    assert_eq!(LIVE.get(), 0);
}

#[test]
fn null_name_and_label() {
    unsafe {
        let cb = ui_checkbox_create(ptr::null(), ptr::null(), false);
        assert_eq!(
            CStr::from_ptr((*cb).base.name).to_str().unwrap(),
            "CheckBox"
        );
        assert_eq!(label(cb), None);
        assert_eq!((*cb).base.size.x(), 24.0);
        ui_checkbox_destroy(cb);
    }
    assert_eq!(LIVE.get(), 0);
}

#[test]
fn allocation_failures_return_null_without_leaks() {
    FAIL_ALLOC.set(true);
    let _ = logs();
    unsafe { assert!(ui_checkbox_create(c"a".as_ptr(), ptr::null(), false).is_null()) };
    FAIL_ALLOC.set(false);
    assert_eq!(
        logs(),
        vec![(4, "Failed to allocate UI checkbox".to_string())]
    );
    FAIL_WIDGET.set(true);
    unsafe { assert!(ui_checkbox_create(c"a".as_ptr(), ptr::null(), false).is_null()) };
    FAIL_WIDGET.set(false);
    assert_eq!(LIVE.get(), 0);
}

#[test]
fn set_checked_calls_back_only_on_change() {
    unsafe {
        let cb = ui_checkbox_create(ptr::null(), ptr::null(), false);
        ui_checkbox_set_on_toggled(cb, Some(record), 7usize as *mut c_void);
        let _ = calls();
        ui_checkbox_set_checked(cb, false);
        assert!(calls().is_empty());
        ui_checkbox_set_checked(cb, true);
        assert_eq!(calls(), vec![(cb as usize, true, 7)]);
        ui_checkbox_toggle(cb);
        assert_eq!(calls(), vec![(cb as usize, false, 7)]);
        assert!(!ui_checkbox_is_checked(cb));
        ui_checkbox_set_on_toggled(cb, None, ptr::null_mut());
        ui_checkbox_toggle(cb);
        assert!(calls().is_empty());
        assert!(ui_checkbox_is_checked(cb));
        ui_checkbox_destroy(cb);
    }
}

#[test]
fn first_click_only_focuses_second_click_toggles() {
    unsafe {
        let cb = ui_checkbox_create(ptr::null(), c"x".as_ptr(), false);
        let mut e = mouse(UI_EVENT_MOUSE_ENTER, 0, 0.0, 0.0);
        assert!(!send(cb, &mut e));
        assert_eq!((*cb).base.state, WIDGET_STATE_HOVER);

        // First press: PRESSED, then focusing moves it to FOCUSED (3).
        let mut e = mouse(UI_EVENT_MOUSE_DOWN, UI_MOUSE_BUTTON_LEFT, 1.0, 1.0);
        assert!(send(cb, &mut e) && e.handled);
        assert_eq!((*cb).base.state, 3);
        let mut e = mouse(UI_EVENT_MOUSE_UP, UI_MOUSE_BUTTON_LEFT, 1.0, 1.0);
        assert!(!send(cb, &mut e));
        assert!(!ui_checkbox_is_checked(cb));

        // Already focused: the second press stays PRESSED and the release toggles.
        let mut e = mouse(UI_EVENT_MOUSE_DOWN, UI_MOUSE_BUTTON_LEFT, 1.0, 1.0);
        assert!(send(cb, &mut e));
        let mut e = mouse(UI_EVENT_MOUSE_UP, UI_MOUSE_BUTTON_LEFT, 1.0, 1.0);
        assert!(send(cb, &mut e) && e.handled);
        assert!(ui_checkbox_is_checked(cb));
        assert_eq!((*cb).base.state, WIDGET_STATE_HOVER);

        // Release outside: no toggle, back to NORMAL.
        let mut e = mouse(UI_EVENT_MOUSE_DOWN, UI_MOUSE_BUTTON_LEFT, 1.0, 1.0);
        send(cb, &mut e);
        let mut e = mouse(UI_EVENT_MOUSE_UP, UI_MOUSE_BUTTON_LEFT, -1.0, 1.0);
        assert!(send(cb, &mut e));
        assert!(ui_checkbox_is_checked(cb));
        assert_eq!((*cb).base.state, WIDGET_STATE_NORMAL);

        // Right button is ignored.
        let mut e = mouse(UI_EVENT_MOUSE_DOWN, 2, 1.0, 1.0);
        assert!(!send(cb, &mut e) && !e.handled);
        ui_checkbox_destroy(cb);
    }
}

#[test]
fn keys_toggle_when_focused_and_disabled_ignores_events() {
    unsafe {
        let cb = ui_checkbox_create(ptr::null(), ptr::null(), false);
        let mut e = key(32);
        assert!(!send(cb, &mut e));
        (*cb).base.focused = true;
        let mut e = key(32);
        assert!(send(cb, &mut e));
        let mut e = key(13);
        assert!(send(cb, &mut e));
        let mut e = key(65);
        assert!(!send(cb, &mut e));
        assert!(!ui_checkbox_is_checked(cb));
        (*cb).base.enabled = false;
        let mut e = key(32);
        assert!(!send(cb, &mut e));
        assert!(!((*cb).base.handle_event.unwrap())(
            &raw mut (*cb).base,
            ptr::null_mut()
        ));
        assert!(!((*cb).base.handle_event.unwrap())(ptr::null_mut(), &mut e));
        ui_checkbox_destroy(cb);
    }
}

#[test]
fn label_box_size_colors_and_render() {
    unsafe {
        let cb = ui_checkbox_create(ptr::null(), c"abc".as_ptr(), false);
        ui_checkbox_set_label(cb, (*cb).label); // own label: safe here
        assert_eq!(label(cb).as_deref(), Some("abc"));
        ui_checkbox_set_label(cb, ptr::null());
        assert_eq!(label(cb), None);
        assert!((*cb).base.needs_layout);
        ui_checkbox_set_box_size(cb, f32::NAN);
        let m = ((*cb).base.measure.unwrap())(&raw mut (*cb).base, 0.0, 0.0);
        assert!(m.x().is_nan());
        assert_eq!(m.y(), 20.0);
        let red = Vec4::new(1.0, 0.0, 0.0, 1.0);
        ui_checkbox_set_colors(cb, red, red, red);
        assert_eq!((*cb).text_color.e, [1.0, 0.0, 0.0, 1.0]);
        let _ = logs();
        ((*cb).base.render.unwrap())(&raw mut (*cb).base);
        assert_eq!(logs(), vec![(1, "CheckBox render: %s (%s)".to_string())]);
        (*cb).base.visible = false;
        ((*cb).base.render.unwrap())(&raw mut (*cb).base);
        assert!(logs().is_empty());
        // Layout leaves a positive size alone.
        (*cb).base.size = Vec2::new(5.0, 5.0);
        ((*cb).base.layout.unwrap())(&raw mut (*cb).base, 0.0, 0.0);
        assert_eq!((*cb).base.size.x(), 5.0);
        ((*cb).base.destroy.unwrap())(&raw mut (*cb).base);
        ui_checkbox_destroy(cb);
    }
}

#[test]
fn null_arguments_are_ignored() {
    unsafe {
        ui_checkbox_destroy(ptr::null_mut());
        ui_checkbox_set_checked(ptr::null_mut(), true);
        assert!(!ui_checkbox_is_checked(ptr::null()));
        ui_checkbox_toggle(ptr::null_mut());
        ui_checkbox_set_label(ptr::null_mut(), c"x".as_ptr());
        let v = Vec4::new(0.0, 0.0, 0.0, 0.0);
        ui_checkbox_set_colors(ptr::null_mut(), v, v, v);
        ui_checkbox_set_box_size(ptr::null_mut(), 1.0);
        ui_checkbox_set_on_toggled(ptr::null_mut(), Some(record), ptr::null_mut());
        assert!(ui_checkbox_get_widget(ptr::null_mut()).is_null());
        render_impl(ptr::null_mut());
        layout_impl(ptr::null_mut(), 0.0, 0.0);
        destroy_impl(ptr::null_mut());
        let m = measure_impl(ptr::null_mut(), 0.0, 0.0);
        assert_eq!((m.x(), m.y()), (0.0, 0.0));
    }
}
