//! Unit tests. The C functions the crate calls are stood in for by the
//! `stubs` module: a copy of the `widget.c` behaviour the button relies on,
//! a malloc-backed allocator that counts live blocks, and a logger that keeps
//! the messages' format strings.

use super::*;
use core::ffi::{CStr, c_int};
use std::cell::RefCell;

mod stubs {
    use super::super::types::{UIEvent, Vec2, Vec4, Widget};
    use core::ffi::{c_char, c_int, c_void};
    use std::cell::{Cell, RefCell};

    unsafe extern "C" {
        fn malloc(size: usize) -> *mut c_void;
        fn calloc(n: usize, size: usize) -> *mut c_void;
    }

    thread_local! {
        pub(super) static LIVE: Cell<i64> = const { Cell::new(0) };
        pub(super) static FAIL_ALLOC: Cell<bool> = const { Cell::new(false) };
        pub(super) static FAIL_INIT: Cell<bool> = const { Cell::new(false) };
        pub(super) static LOG: RefCell<Vec<(c_int, c_int, String)>> = const { RefCell::new(Vec::new()) };
        /// (event type, x, y, button, state of the widget) per emitted event.
        pub(super) static EMITTED: RefCell<Vec<(u32, f32, f32, u32)>> = const { RefCell::new(Vec::new()) };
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

    /// Non-variadic stand-in: keeps the level, category and format string.
    #[unsafe(no_mangle)]
    extern "C" fn unified_logger_log(
        level: c_int,
        category: c_int,
        _file: *const c_char,
        _line: c_int,
        _function: *const c_char,
        format: *const c_char,
    ) {
        // SAFETY: the crate always passes a literal format.
        let f = unsafe { core::ffi::CStr::from_ptr(format) };
        LOG.with(|l| {
            l.borrow_mut()
                .push((level, category, f.to_string_lossy().into_owned()))
        });
    }

    #[unsafe(no_mangle)]
    unsafe extern "C" fn widget_init(w: *mut Widget, name: *const c_char) -> bool {
        if FAIL_INIT.get() {
            return false;
        }
        // SAFETY: zeroed memory is a valid Widget; `name` is NULL or a C string.
        unsafe {
            core::ptr::write_bytes(w, 0, 1);
            (*w).name = super::super::c::strdup(if name.is_null() {
                c"Widget".as_ptr()
            } else {
                name
            });
            (*w).visible = true;
            (*w).enabled = true;
            (*w).hoverable = true;
            (*w).max_size = Vec2::new(f32::MAX, f32::MAX);
            (*w).border_color = Vec4::new(0.0, 0.0, 0.0, 1.0);
            (*w).text_color = Vec4::new(1.0, 1.0, 1.0, 1.0);
            (*w).opacity = 1.0;
            (*w).focus_navigation = 1;
            (*w).dirty = true;
            (*w).needs_layout = true;
            (*w).needs_redraw = true;
        }
        true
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
    unsafe extern "C" fn widget_invalidate_redraw(w: *mut Widget) {
        unsafe {
            (*w).needs_redraw = true;
            (*w).dirty = true;
        }
    }
    #[unsafe(no_mangle)]
    unsafe extern "C" fn widget_request_focus(w: *mut Widget) -> bool {
        unsafe {
            if !((*w).visible && (*w).enabled && (*w).focusable) {
                return false;
            }
            if !(*w).focused {
                (*w).focused = true;
                (*w).state = 3;
                (*w).dirty = true;
            }
        }
        true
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
    unsafe extern "C" fn ui_event_create_mouse(kind: u32, pos: Vec2, button: u32) -> *mut UIEvent {
        LIVE.set(LIVE.get() + 1);
        // SAFETY: zeroed memory is a valid UIEvent.
        unsafe {
            let e = calloc(1, size_of::<UIEvent>()).cast::<UIEvent>();
            (*e).r#type = kind;
            (*e).data.mouse.position = pos;
            (*e).data.mouse.button = button;
            e
        }
    }
    #[unsafe(no_mangle)]
    unsafe extern "C" fn widget_emit_event(w: *mut Widget, e: *mut UIEvent) -> bool {
        unsafe {
            let m = (*e).data.mouse;
            EMITTED.with(|v| {
                v.borrow_mut()
                    .push(((*e).r#type, m.position.x(), m.position.y(), m.button))
            });
            ((*w).handle_event.unwrap())(w, e)
        }
    }
    #[unsafe(no_mangle)]
    unsafe extern "C" fn ui_event_destroy(e: *mut UIEvent) {
        LIVE.set(LIVE.get() - 1);
        unsafe { super::super::c::free(e.cast()) };
    }
}

use stubs::{EMITTED, FAIL_ALLOC, FAIL_INIT, LIVE, LOG};

thread_local! {
    static CLICKS: RefCell<Vec<(usize, u32, usize)>> = const { RefCell::new(Vec::new()) };
}

unsafe extern "C" fn record(w: *mut Widget, e: *mut UIEvent, ud: *mut c_void) -> bool {
    // SAFETY: the button passes the event it is handling.
    let t = unsafe { (*e).r#type };
    CLICKS.with(|c| c.borrow_mut().push((w as usize, t, ud as usize)));
    true
}

fn clicks() -> Vec<(usize, u32, usize)> {
    CLICKS.with(|c| core::mem::take(&mut *c.borrow_mut()))
}

fn emitted() -> Vec<(u32, f32, f32, u32)> {
    EMITTED.with(|c| core::mem::take(&mut *c.borrow_mut()))
}

fn logs() -> Vec<(c_int, c_int, String)> {
    LOG.with(|l| core::mem::take(&mut *l.borrow_mut()))
}

fn label(b: *const Button) -> Option<String> {
    // SAFETY: test buttons are live.
    unsafe {
        let l = (*b).label;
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

unsafe fn send(b: *mut Button, e: &mut UIEvent) -> bool {
    unsafe { ((*b).widget.handle_event.unwrap())(&raw mut (*b).widget, e) }
}

/// What `widget_destroy` does for a button without children or handlers.
unsafe fn destroy(b: *mut Button) {
    unsafe {
        ((*b).widget.destroy.unwrap())(&raw mut (*b).widget);
        c::free((*b).widget.name.cast());
        c::memory_free(b.cast());
    }
}

#[test]
fn create_sets_defaults() {
    unsafe {
        let b = button_create(c"ok".as_ptr(), c"OK".as_ptr());
        assert!(!b.is_null());
        assert_eq!(label(b).as_deref(), Some("OK"));
        assert_eq!(CStr::from_ptr((*b).widget.name).to_str().unwrap(), "ok");
        assert!((*b).on_click.is_none());
        assert!((*b).on_click_user_data.is_null());
        assert_eq!((*b).normal_color.e, [0.2, 0.2, 0.2, 1.0]);
        assert_eq!((*b).hover_color.e, [0.3, 0.3, 0.3, 1.0]);
        assert_eq!((*b).pressed_color.e, [0.1, 0.1, 0.1, 1.0]);
        assert_eq!((*b).disabled_color.e, [0.1, 0.1, 0.1, 0.5]);
        assert_eq!((*b).normal_text_color.e, [1.0; 4]);
        assert_eq!((*b).hover_text_color.e, [1.0; 4]);
        assert_eq!((*b).pressed_text_color.e, [0.8, 0.8, 0.8, 1.0]);
        assert_eq!((*b).disabled_text_color.e, [0.5; 4]);
        assert_eq!((*b).widget.background_color.e, [0.2, 0.2, 0.2, 1.0]);
        assert!((*b).widget.focusable);
        assert!((*b).widget.render.is_some());
        assert!((*b).widget.layout.is_none() && (*b).widget.measure.is_none());
        destroy(b);
        let b = button_create(ptr::null(), ptr::null());
        assert_eq!(label(b), None);
        destroy(b);
    }
    assert_eq!(LIVE.get(), 0);
}

#[test]
fn failures_return_null_without_leaks() {
    let _ = logs();
    FAIL_ALLOC.set(true);
    unsafe { assert!(button_create(c"a".as_ptr(), c"b".as_ptr()).is_null()) };
    FAIL_ALLOC.set(false);
    assert_eq!(
        logs(),
        vec![(4, 16, "Failed to allocate button".to_string())]
    );
    FAIL_INIT.set(true);
    unsafe { assert!(button_create(c"a".as_ptr(), c"b".as_ptr()).is_null()) };
    FAIL_INIT.set(false);
    assert!(logs().is_empty());
    assert_eq!(LIVE.get(), 0);
}

#[test]
fn click_inside_calls_back_and_emits_click() {
    unsafe {
        let b = button_create(ptr::null(), c"Go".as_ptr());
        (*b).widget.size = Vec2::new(50.0, 20.0);
        button_set_on_click(b, Some(record), 9usize as *mut c_void);

        let mut e = mouse(UI_EVENT_MOUSE_ENTER, 0, 0.0, 0.0);
        assert!(send(b, &mut e));
        assert_eq!((*b).widget.state, WIDGET_STATE_HOVER);

        let mut e = mouse(UI_EVENT_MOUSE_DOWN, UI_MOUSE_BUTTON_LEFT, 5.0, 5.0);
        assert!(send(b, &mut e));
        assert!((*b).widget.focused);
        assert_eq!((*b).widget.state, WIDGET_STATE_PRESSED);
        // A pressed button ignores ENTER.
        let mut e = mouse(UI_EVENT_MOUSE_ENTER, 0, 0.0, 0.0);
        assert!(!send(b, &mut e));

        let mut e = mouse(UI_EVENT_MOUSE_UP, UI_MOUSE_BUTTON_LEFT, 5.0, 6.0);
        assert!(send(b, &mut e));
        assert!(!e.handled);
        assert_eq!(clicks(), vec![(b as usize, UI_EVENT_MOUSE_UP, 9)]);
        assert_eq!(
            emitted(),
            vec![(UI_EVENT_MOUSE_CLICK, 5.0, 6.0, UI_MOUSE_BUTTON_LEFT)]
        );
        assert_eq!((*b).widget.state, WIDGET_STATE_HOVER);

        // Release without a press: ignored.
        let mut e = mouse(UI_EVENT_MOUSE_UP, UI_MOUSE_BUTTON_LEFT, 5.0, 6.0);
        assert!(!send(b, &mut e));
        assert!(clicks().is_empty());

        // Release outside: no click, back to NORMAL.
        let mut e = mouse(UI_EVENT_MOUSE_DOWN, UI_MOUSE_BUTTON_LEFT, 5.0, 5.0);
        send(b, &mut e);
        let mut e = mouse(UI_EVENT_MOUSE_UP, UI_MOUSE_BUTTON_LEFT, 60.0, 5.0);
        assert!(send(b, &mut e));
        assert!(clicks().is_empty() && emitted().is_empty());
        assert_eq!((*b).widget.state, WIDGET_STATE_NORMAL);

        // Other buttons and the leave event.
        let mut e = mouse(UI_EVENT_MOUSE_DOWN, 2, 5.0, 5.0);
        assert!(!send(b, &mut e));
        (*b).widget.state = WIDGET_STATE_DISABLED;
        let mut e = mouse(UI_EVENT_MOUSE_LEAVE, 0, 0.0, 0.0);
        assert!(!send(b, &mut e));
        (*b).widget.state = WIDGET_STATE_PRESSED;
        assert!(send(b, &mut e));
        assert_eq!((*b).widget.state, WIDGET_STATE_NORMAL);

        // Disabled or hidden widgets ignore everything.
        (*b).widget.enabled = false;
        let mut e = mouse(UI_EVENT_MOUSE_ENTER, 0, 0.0, 0.0);
        assert!(!send(b, &mut e));
        (*b).widget.enabled = true;
        (*b).widget.visible = false;
        assert!(!send(b, &mut e));
        assert!(!handle_event_impl(&raw mut (*b).widget, ptr::null_mut()));
        assert!(!handle_event_impl(ptr::null_mut(), &mut e));
        destroy(b);
    }
    assert_eq!(LIVE.get(), 0);
}

#[test]
fn label_and_colors() {
    unsafe {
        let b = button_create(ptr::null(), c"abc".as_ptr());
        (*b).widget.dirty = false;
        button_set_label(b, (*b).label); // own label: safe here
        assert_eq!(label(b).as_deref(), Some("abc"));
        assert!((*b).widget.dirty);
        button_set_label(b, ptr::null());
        assert_eq!(label(b), None);

        let red = Vec4::new(1.0, 0.0, 0.0, 1.0);
        let blue = Vec4::new(0.0, 0.0, 1.0, 1.0);
        button_set_colors(b, red, blue, blue, blue);
        assert_eq!((*b).widget.background_color.e, red.e);
        (*b).widget.state = WIDGET_STATE_HOVER;
        button_set_colors(b, blue, red, red, red);
        assert_eq!((*b).widget.background_color.e, red.e);
        assert_eq!((*b).normal_color.e, blue.e);
        button_set_text_colors(b, red, blue, red, blue);
        assert_eq!((*b).hover_text_color.e, blue.e);
        assert_eq!((*b).disabled_text_color.e, blue.e);

        render_impl(&raw mut (*b).widget);
        ((*b).widget.destroy.unwrap())(&raw mut (*b).widget);
        assert!((*b).label.is_null());
        destroy(b);
    }
}

#[test]
fn null_arguments_are_ignored() {
    unsafe {
        button_set_label(ptr::null_mut(), c"x".as_ptr());
        button_set_on_click(ptr::null_mut(), Some(record), ptr::null_mut());
        let v = Vec4::new(0.0, 0.0, 0.0, 0.0);
        button_set_colors(ptr::null_mut(), v, v, v, v);
        button_set_text_colors(ptr::null_mut(), v, v, v, v);
        render_impl(ptr::null_mut());
        destroy_impl(ptr::null_mut());
    }
}
