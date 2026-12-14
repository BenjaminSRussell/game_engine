//! Unit tests. The C functions the crate calls are stood in for by the
//! `stubs` module: a copy of the `widget.c` behaviour the radio button relies on,
//! a malloc-backed allocator that counts live blocks, and a logger that keeps
//! the formatted messages' format strings.

use super::*;
use core::ffi::{CStr, c_int};
use std::cell::{Cell, RefCell};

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

unsafe extern "C" fn record(radio: *mut UIRadioButton, selected: bool, ud: *mut c_void) {
    CALLS.with(|c| c.borrow_mut().push((radio as usize, selected, ud as usize)));
}

fn calls() -> Vec<(usize, bool, usize)> {
    CALLS.with(|c| core::mem::take(&mut *c.borrow_mut()))
}

fn logs() -> Vec<(c_int, String)> {
    LOG.with(|l| core::mem::take(&mut *l.borrow_mut()))
}

fn label(radio: *const UIRadioButton) -> Option<String> {
    // SAFETY: test radio buttons are live.
    unsafe {
        let l = (*radio).label;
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

unsafe fn send(radio: *mut UIRadioButton, e: &mut UIEvent) -> bool {
    unsafe { ((*radio).base.handle_event.unwrap())(&raw mut (*radio).base, e) }
}

/// A parent widget whose children array lists `kids`.
struct Parent {
    widget: Box<Widget>,
    kids: Vec<*mut Widget>,
}

impl Parent {
    fn new(kids: &[*mut Widget]) -> Self {
        // SAFETY: all-zero is a valid Widget.
        let mut p = Parent {
            widget: Box::new(unsafe { core::mem::zeroed() }),
            kids: kids.to_vec(),
        };
        p.widget.children = p.kids.as_mut_ptr();
        p.widget.child_count = p.kids.len() as u32;
        p
    }

    fn adopt(&mut self, radios: &[*mut UIRadioButton]) {
        for &r in radios {
            // SAFETY: test radio buttons are live.
            unsafe { (*r).base.parent = &raw mut *self.widget };
        }
    }
}

#[test]
fn create_sets_defaults_and_sizes_to_fit() {
    let _ = logs();
    unsafe {
        let r = ui_radio_button_create(c"opt".as_ptr(), c"Medium".as_ptr(), 7);
        assert!(!r.is_null());
        assert!(!ui_radio_button_is_selected(r));
        assert_eq!((*r).group_id, 7);
        assert_eq!(label(r).as_deref(), Some("Medium"));
        assert_eq!(CStr::from_ptr((*r).base.name).to_str().unwrap(), "opt");
        assert_eq!((*r).circle_size, 16.0);
        assert_eq!((*r).text_padding, 8.0);
        assert_eq!((*r).circle_color.e, [0.2, 0.2, 0.2, 1.0]);
        assert_eq!((*r).selected_color.e, [0.2, 0.6, 1.0, 1.0]);
        assert_eq!((*r).text_color.e, [1.0, 1.0, 1.0, 1.0]);
        assert_eq!((*r).hover_color.e, [0.3, 0.3, 0.3, 1.0]);
        assert!((*r).on_selected.is_none());
        assert!((*r).user_data.is_null());
        assert!((*r).base.focusable && (*r).base.hoverable);
        assert!(!(*r).base.needs_layout);
        // 16 + 6 * 8 + 8 wide, max(16, 20) tall.
        assert_eq!((*r).base.size.x(), 72.0);
        assert_eq!((*r).base.size.y(), 20.0);
        let m = ((*r).base.measure.unwrap())(&raw mut (*r).base, 0.0, 0.0);
        assert_eq!((m.x(), m.y()), (72.0, 20.0));
        assert_eq!(ui_radio_button_get_widget(r), r.cast::<Widget>());
        assert!(is_radio_button(&raw const (*r).base));
        let log = logs();
        assert_eq!(
            log.last().unwrap(),
            &(2, "Created UI radio button: %s (%s, group=%d)".to_string())
        );
        ui_radio_button_destroy(r);
    }
    assert_eq!(LIVE.get(), 0);
}

#[test]
fn null_name_and_label() {
    unsafe {
        let r = ui_radio_button_create(ptr::null(), ptr::null(), -1);
        assert_eq!(
            CStr::from_ptr((*r).base.name).to_str().unwrap(),
            "RadioButton"
        );
        assert_eq!(label(r), None);
        assert_eq!((*r).base.size.x(), 24.0);
        ui_radio_button_destroy(r);
    }
    assert_eq!(LIVE.get(), 0);
}

#[test]
fn allocation_failures_return_null_without_leaks() {
    FAIL_ALLOC.set(true);
    let _ = logs();
    unsafe { assert!(ui_radio_button_create(c"a".as_ptr(), ptr::null(), 0).is_null()) };
    FAIL_ALLOC.set(false);
    assert_eq!(
        logs(),
        vec![(4, "Failed to allocate UI radio button".to_string())]
    );
    FAIL_WIDGET.set(true);
    unsafe { assert!(ui_radio_button_create(c"a".as_ptr(), ptr::null(), 0).is_null()) };
    FAIL_WIDGET.set(false);
    assert_eq!(LIVE.get(), 0);
}

#[test]
fn set_selected_calls_back_only_on_change_and_allows_deselect() {
    unsafe {
        let r = ui_radio_button_create(ptr::null(), ptr::null(), 0);
        ui_radio_button_set_on_selected(r, Some(record), 7usize as *mut c_void);
        let _ = calls();
        ui_radio_button_set_selected(r, false);
        assert!(calls().is_empty());
        ui_radio_button_set_selected(r, true);
        assert_eq!(calls(), vec![(r as usize, true, 7)]);
        ui_radio_button_set_selected(r, true);
        assert!(calls().is_empty());
        ui_radio_button_set_selected(r, false);
        assert_eq!(calls(), vec![(r as usize, false, 7)]);
        assert!(!ui_radio_button_is_selected(r));
        ui_radio_button_set_on_selected(r, None, ptr::null_mut());
        ui_radio_button_set_selected(r, true);
        assert!(calls().is_empty());
        assert!(ui_radio_button_is_selected(r));
        ui_radio_button_destroy(r);
    }
}

#[test]
fn selecting_deselects_same_group_siblings_only() {
    unsafe {
        let a = ui_radio_button_create(c"a".as_ptr(), ptr::null(), 1);
        let b = ui_radio_button_create(c"b".as_ptr(), ptr::null(), 1);
        let c = ui_radio_button_create(c"c".as_ptr(), ptr::null(), 2);
        let d = ui_radio_button_create(c"d".as_ptr(), ptr::null(), 1);
        // A plain widget that happens to share nothing with a radio button.
        let mut plain: Widget = core::mem::zeroed();
        let mut parent = Parent::new(&[
            &raw mut (*a).base,
            ptr::null_mut(),
            &raw mut plain,
            &raw mut (*b).base,
            &raw mut (*c).base,
        ]);
        parent.adopt(&[a, b, c]);
        for (r, ud) in [(a, 1usize), (b, 2), (c, 3), (d, 4)] {
            ui_radio_button_set_on_selected(r, Some(record), ud as *mut c_void);
        }
        // d is in group 1 but under no parent: never touched by a's group.
        ui_radio_button_set_selected(d, true);
        ui_radio_button_set_selected(b, true);
        ui_radio_button_set_selected(c, true);
        let _ = calls();
        (*b).base.needs_redraw = false;
        ui_radio_button_set_selected(a, true);
        // Sibling b is deselected first (its callback, false), then a's own.
        assert_eq!(calls(), vec![(b as usize, false, 2), (a as usize, true, 1)]);
        assert!(!ui_radio_button_is_selected(b));
        assert!((*b).base.needs_redraw);
        assert!(ui_radio_button_is_selected(c));
        assert!(ui_radio_button_is_selected(d));
        // Moving c into group 1 and selecting it deselects a.
        ui_radio_button_set_group(c, 1);
        ui_radio_button_set_selected(c, false);
        let _ = calls();
        ui_radio_button_set_selected(c, true);
        assert_eq!(calls(), vec![(a as usize, false, 1), (c as usize, true, 3)]);
        // Deselecting does not touch siblings.
        ui_radio_button_set_selected(c, false);
        assert_eq!(calls(), vec![(c as usize, false, 3)]);
        for r in [a, b, c, d] {
            ui_radio_button_destroy(r);
        }
    }
    assert_eq!(LIVE.get(), 0);
}

thread_local! {
    static SHRINK: Cell<*mut Widget> = const { Cell::new(ptr::null_mut()) };
}

unsafe extern "C" fn shrink_parent(radio: *mut UIRadioButton, selected: bool, ud: *mut c_void) {
    unsafe {
        record(radio, selected, ud);
        let p = SHRINK.get();
        if !p.is_null() {
            (*p).child_count = 0;
        }
    }
}

#[test]
fn sibling_loop_rereads_child_count() {
    unsafe {
        let a = ui_radio_button_create(ptr::null(), ptr::null(), 0);
        let b = ui_radio_button_create(ptr::null(), ptr::null(), 0);
        let c = ui_radio_button_create(ptr::null(), ptr::null(), 0);
        let mut parent = Parent::new(&[&raw mut (*a).base, &raw mut (*b).base, &raw mut (*c).base]);
        parent.adopt(&[a, b, c]);
        (*b).selected = true;
        (*c).selected = true;
        ui_radio_button_set_on_selected(b, Some(shrink_parent), ptr::null_mut());
        ui_radio_button_set_on_selected(c, Some(record), ptr::null_mut());
        SHRINK.set(&raw mut *parent.widget);
        let _ = calls();
        ui_radio_button_set_selected(a, true);
        SHRINK.set(ptr::null_mut());
        // b's callback emptied the parent, so c was never reached.
        assert_eq!(calls(), vec![(b as usize, false, 0)]);
        assert!(ui_radio_button_is_selected(c));
        for r in [a, b, c] {
            ui_radio_button_destroy(r);
        }
    }
}

#[test]
fn first_click_only_focuses_second_click_selects() {
    unsafe {
        let r = ui_radio_button_create(ptr::null(), c"x".as_ptr(), 0);
        let mut e = mouse(UI_EVENT_MOUSE_ENTER, 0, 0.0, 0.0);
        assert!(!send(r, &mut e));
        assert_eq!((*r).base.state, WIDGET_STATE_HOVER);

        // First press: PRESSED, then focusing moves it to FOCUSED (3).
        let mut e = mouse(UI_EVENT_MOUSE_DOWN, UI_MOUSE_BUTTON_LEFT, 1.0, 1.0);
        assert!(send(r, &mut e) && e.handled);
        assert_eq!((*r).base.state, 3);
        let mut e = mouse(UI_EVENT_MOUSE_UP, UI_MOUSE_BUTTON_LEFT, 1.0, 1.0);
        assert!(!send(r, &mut e));
        assert!(!ui_radio_button_is_selected(r));

        // Already focused: the second press stays PRESSED and the release selects.
        let mut e = mouse(UI_EVENT_MOUSE_DOWN, UI_MOUSE_BUTTON_LEFT, 1.0, 1.0);
        assert!(send(r, &mut e));
        let mut e = mouse(UI_EVENT_MOUSE_UP, UI_MOUSE_BUTTON_LEFT, 1.0, 1.0);
        assert!(send(r, &mut e) && e.handled);
        assert!(ui_radio_button_is_selected(r));
        assert_eq!((*r).base.state, WIDGET_STATE_HOVER);

        // A second click never deselects.
        let mut e = mouse(UI_EVENT_MOUSE_DOWN, UI_MOUSE_BUTTON_LEFT, 1.0, 1.0);
        send(r, &mut e);
        let mut e = mouse(UI_EVENT_MOUSE_UP, UI_MOUSE_BUTTON_LEFT, 1.0, 1.0);
        assert!(send(r, &mut e));
        assert!(ui_radio_button_is_selected(r));

        // Release outside: back to NORMAL.
        let mut e = mouse(UI_EVENT_MOUSE_DOWN, UI_MOUSE_BUTTON_LEFT, 1.0, 1.0);
        send(r, &mut e);
        let mut e = mouse(UI_EVENT_MOUSE_UP, UI_MOUSE_BUTTON_LEFT, -1.0, 1.0);
        assert!(send(r, &mut e));
        assert_eq!((*r).base.state, WIDGET_STATE_NORMAL);

        // Right button is ignored.
        let mut e = mouse(UI_EVENT_MOUSE_DOWN, 2, 1.0, 1.0);
        assert!(!send(r, &mut e) && !e.handled);
        ui_radio_button_destroy(r);
    }
}

#[test]
fn keys_select_when_focused_and_disabled_ignores_events() {
    unsafe {
        let r = ui_radio_button_create(ptr::null(), ptr::null(), 0);
        let mut e = key(32);
        assert!(!send(r, &mut e));
        assert!(!ui_radio_button_is_selected(r));
        (*r).base.focused = true;
        let mut e = key(65);
        assert!(!send(r, &mut e));
        let mut e = key(13);
        assert!(send(r, &mut e));
        assert!(ui_radio_button_is_selected(r));
        let mut e = key(32);
        assert!(send(r, &mut e));
        assert!(ui_radio_button_is_selected(r));
        (*r).base.enabled = false;
        let mut e = key(32);
        assert!(!send(r, &mut e));
        assert!(!((*r).base.handle_event.unwrap())(
            &raw mut (*r).base,
            ptr::null_mut()
        ));
        assert!(!((*r).base.handle_event.unwrap())(ptr::null_mut(), &mut e));
        ui_radio_button_destroy(r);
    }
}

#[test]
fn label_circle_size_colors_and_render() {
    unsafe {
        let r = ui_radio_button_create(ptr::null(), c"abc".as_ptr(), 0);
        ui_radio_button_set_label(r, (*r).label); // own label: safe here
        assert_eq!(label(r).as_deref(), Some("abc"));
        ui_radio_button_set_label(r, ptr::null());
        assert_eq!(label(r), None);
        assert!((*r).base.needs_layout);
        ui_radio_button_set_circle_size(r, f32::NAN);
        let m = ((*r).base.measure.unwrap())(&raw mut (*r).base, 0.0, 0.0);
        assert!(m.x().is_nan());
        assert_eq!(m.y(), 20.0);
        let red = Vec4::new(1.0, 0.0, 0.0, 1.0);
        let blue = Vec4::new(0.0, 0.0, 1.0, 1.0);
        ui_radio_button_set_colors(r, red, blue, red);
        assert_eq!((*r).selected_color.e, [0.0, 0.0, 1.0, 1.0]);
        assert_eq!((*r).text_color.e, [1.0, 0.0, 0.0, 1.0]);
        let _ = logs();
        ((*r).base.render.unwrap())(&raw mut (*r).base);
        assert_eq!(
            logs(),
            vec![(1, "RadioButton render: %s group=%d (%s)".to_string())]
        );
        (*r).base.visible = false;
        ((*r).base.render.unwrap())(&raw mut (*r).base);
        assert!(logs().is_empty());
        // Layout leaves a positive size alone.
        (*r).base.size = Vec2::new(5.0, 5.0);
        ((*r).base.layout.unwrap())(&raw mut (*r).base, 0.0, 0.0);
        assert_eq!((*r).base.size.x(), 5.0);
        ((*r).base.destroy.unwrap())(&raw mut (*r).base);
        ui_radio_button_destroy(r);
    }
}

#[test]
fn null_arguments_are_ignored() {
    unsafe {
        ui_radio_button_destroy(ptr::null_mut());
        ui_radio_button_set_selected(ptr::null_mut(), true);
        assert!(!ui_radio_button_is_selected(ptr::null()));
        ui_radio_button_set_group(ptr::null_mut(), 3);
        ui_radio_button_set_label(ptr::null_mut(), c"x".as_ptr());
        let v = Vec4::new(0.0, 0.0, 0.0, 0.0);
        ui_radio_button_set_colors(ptr::null_mut(), v, v, v);
        ui_radio_button_set_circle_size(ptr::null_mut(), 1.0);
        ui_radio_button_set_on_selected(ptr::null_mut(), Some(record), ptr::null_mut());
        assert!(ui_radio_button_get_widget(ptr::null_mut()).is_null());
        assert!(!is_radio_button(ptr::null()));
        deselect_siblings(ptr::null_mut());
        render_impl(ptr::null_mut());
        layout_impl(ptr::null_mut(), 0.0, 0.0);
        destroy_impl(ptr::null_mut());
        let m = measure_impl(ptr::null_mut(), 0.0, 0.0);
        assert_eq!((m.x(), m.y()), (0.0, 0.0));
    }
}
