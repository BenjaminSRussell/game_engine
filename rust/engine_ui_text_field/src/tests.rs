//! Unit tests. The C functions the crate calls are stood in for by the
//! `stubs` module: a copy of the `widget.c` behaviour the text field relies
//! on and a malloc-backed allocator that counts live blocks and can be told
//! to fail.

use super::*;
use core::ffi::CStr;

mod stubs {
    use super::super::types::{BoxEdges, Vec2, Vec4, Widget};
    use core::ffi::{c_char, c_int, c_void};
    use std::cell::{Cell, RefCell};

    unsafe extern "C" {
        fn malloc(size: usize) -> *mut c_void;
        fn calloc(n: usize, size: usize) -> *mut c_void;
    }

    thread_local! {
        /// Live `unified_memory_alloc` blocks (widgets included).
        pub(super) static LIVE: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) };
        /// Pointers passed to `unified_memory_free` that it did not hand out
        /// (the placeholder, a libc `strdup` copy).
        pub(super) static FOREIGN_FREES: Cell<u32> = const { Cell::new(0) };
        /// Fail the n-th next `unified_memory_alloc` (1 = the next one).
        pub(super) static FAIL_ALLOC_IN: Cell<u32> = const { Cell::new(0) };
        pub(super) static FAIL_WIDGET: Cell<bool> = const { Cell::new(false) };
        pub(super) static FOCUS_REQUESTS: Cell<u32> = const { Cell::new(0) };
        pub(super) static DESTROYED: Cell<u32> = const { Cell::new(0) };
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
        let n = FAIL_ALLOC_IN.get();
        if n > 0 {
            FAIL_ALLOC_IN.set(n - 1);
            if n == 1 {
                return core::ptr::null_mut();
            }
        }
        // SAFETY: plain malloc. Filled with a pattern so a byte the port
        // forgets to set shows up.
        let p = unsafe {
            let p = malloc(size);
            core::ptr::write_bytes(p.cast::<u8>(), 0xA5, size);
            p
        };
        LIVE.with(|l| l.borrow_mut().push(p as usize));
        p
    }

    #[unsafe(no_mangle)]
    extern "C" fn unified_memory_free(
        ptr: *mut c_void,
        _file: *const c_char,
        _line: c_int,
        _function: *const c_char,
    ) {
        if ptr.is_null() {
            return;
        }
        let ours = LIVE.with(|l| {
            let mut l = l.borrow_mut();
            match l.iter().position(|&p| p == ptr as usize) {
                Some(i) => {
                    l.swap_remove(i);
                    true
                }
                None => false,
            }
        });
        if !ours {
            FOREIGN_FREES.set(FOREIGN_FREES.get() + 1);
        }
        // SAFETY: malloc'd here or by libc strdup.
        unsafe { super::super::c::free(ptr) };
    }

    #[unsafe(no_mangle)]
    unsafe extern "C" fn widget_create(name: *const c_char) -> *mut Widget {
        if FAIL_WIDGET.get() {
            return core::ptr::null_mut();
        }
        // SAFETY: zeroed memory is a valid Widget (all pointers NULL, all
        // function slots None); `name` is NULL or a C string.
        unsafe {
            let w = calloc(1, size_of::<Widget>()).cast::<Widget>();
            LIVE.with(|l| l.borrow_mut().push(w as usize));
            (*w).name = if name.is_null() {
                core::ptr::null_mut()
            } else {
                super::super::c::strdup(name)
            };
            (*w).visible = true;
            (*w).enabled = true;
            (*w).hoverable = true;
            (*w).max_size = Vec2::new(f32::MAX, f32::MAX);
            w
        }
    }

    #[unsafe(no_mangle)]
    unsafe extern "C" fn widget_destroy(w: *mut Widget) {
        if w.is_null() {
            return;
        }
        // SAFETY: a widget from widget_create above.
        unsafe {
            if let Some(d) = (*w).destroy {
                d(w);
            }
            super::super::c::free((*w).name.cast());
            DESTROYED.set(DESTROYED.get() + 1);
            unified_memory_free(w.cast(), core::ptr::null(), 0, core::ptr::null());
        }
    }

    #[unsafe(no_mangle)]
    unsafe extern "C" fn widget_set_size(w: *mut Widget, size: Vec2) {
        unsafe { (*w).size = size }
    }
    #[unsafe(no_mangle)]
    unsafe extern "C" fn widget_set_background_color(w: *mut Widget, c: Vec4) {
        unsafe { (*w).background_color = c }
    }
    #[unsafe(no_mangle)]
    unsafe extern "C" fn widget_set_border_color(w: *mut Widget, c: Vec4) {
        unsafe { (*w).border_color = c }
    }
    #[unsafe(no_mangle)]
    unsafe extern "C" fn widget_set_border_width(w: *mut Widget, width: f32) {
        unsafe { (*w).border_width = width }
    }
    #[unsafe(no_mangle)]
    unsafe extern "C" fn widget_set_padding(w: *mut Widget, p: BoxEdges) {
        unsafe { (*w).padding = p }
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
    unsafe extern "C" fn widget_request_focus(w: *mut Widget) -> bool {
        FOCUS_REQUESTS.set(FOCUS_REQUESTS.get() + 1);
        unsafe {
            if !(*w).visible || !(*w).enabled || !(*w).focusable {
                return false;
            }
            (*w).focused = true;
            true
        }
    }
}

use stubs::{DESTROYED, FAIL_ALLOC_IN, FAIL_WIDGET, FOCUS_REQUESTS, FOREIGN_FREES, LIVE};

fn live() -> usize {
    LIVE.with(|l| l.borrow().len())
}

fn data(w: *mut Widget) -> *mut TextFieldData {
    // SAFETY: test widgets are live text fields.
    unsafe { (*w).user_data.cast() }
}

fn text(w: *mut Widget) -> String {
    // SAFETY: test widgets are live text fields with a buffer.
    unsafe {
        CStr::from_ptr(text_field_get_text(w))
            .to_string_lossy()
            .into_owned()
    }
}

fn cursor(w: *mut Widget) -> u32 {
    // SAFETY: as in `text`.
    unsafe { text_field_get_cursor_position(w) }
}

fn ev(kind: u32) -> UIEvent {
    // SAFETY: all-zero is a valid UIEvent.
    let mut e: UIEvent = unsafe { core::mem::zeroed() };
    e.r#type = kind;
    e
}

fn key_down(code: u32) -> UIEvent {
    let mut e = ev(UI_EVENT_KEY_DOWN);
    e.data.keyboard = UIKeyboardEvent {
        key_code: code,
        scan_code: 0,
        repeat: false,
        character: 0,
    };
    e
}

fn key_press(ch: u8) -> UIEvent {
    let mut e = ev(UI_EVENT_KEY_PRESS);
    e.data.keyboard = UIKeyboardEvent {
        key_code: 0,
        scan_code: 0,
        repeat: false,
        character: ch as c_char,
    };
    e
}

fn mouse_down(x: f32, y: f32) -> UIEvent {
    let mut e = ev(UI_EVENT_MOUSE_DOWN);
    e.data.mouse = UIMouseEvent {
        position: Vec2::new(x, y),
        global_position: Vec2::new(x, y),
        button: 1,
        wheel_delta: 0.0,
        click_count: 1,
    };
    e
}

fn send(w: *mut Widget, mut e: UIEvent) -> bool {
    // SAFETY: test widgets are live text fields.
    unsafe { ((*w).handle_event.unwrap())(w, &mut e) }
}

fn destroy(w: *mut Widget) {
    // SAFETY: `widget_destroy` is the stub above.
    unsafe { c::widget_destroy(w) }
}

#[test]
fn create_sets_defaults() {
    unsafe {
        let w = text_field_create(c"tf".as_ptr(), c"hello".as_ptr());
        assert!(!w.is_null());
        assert_eq!(text(w), "hello");
        assert_eq!(cursor(w), 5);
        let d = data(w);
        assert_eq!((*d).buffer_capacity, 64);
        assert_eq!((*d).length, 5);
        assert_eq!((*d).selection_start, 0);
        assert_eq!((*d).selection_end, 0);
        assert!((*d).placeholder.is_null());
        assert!((*w).focusable && (*w).hoverable);
        assert_eq!(((*w).size.x(), (*w).size.y()), (200.0, 30.0));
        assert_eq!((*w).background_color.e, [0.2, 0.2, 0.2, 1.0]);
        assert_eq!((*w).border_color.e, [0.5, 0.5, 0.5, 1.0]);
        assert_eq!((*w).border_width, 1.0);
        assert_eq!(
            (*w).padding,
            BoxEdges {
                top: 5.0,
                right: 5.0,
                bottom: 5.0,
                left: 5.0
            }
        );
        assert!((*w).render.is_some() && (*w).destroy.is_some());
        assert!((*w).layout.is_none() && (*w).measure.is_none());
        destroy(w);
        assert_eq!(live(), 0);

        let w = text_field_create(c"tf".as_ptr(), ptr::null());
        assert_eq!(text(w), "");
        assert_eq!(cursor(w), 0);
        destroy(w);
        assert_eq!(live(), 0);
    }
}

#[test]
fn create_releases_everything_when_an_allocation_fails() {
    unsafe {
        FAIL_WIDGET.set(true);
        assert!(text_field_create(c"a".as_ptr(), c"x".as_ptr()).is_null());
        FAIL_WIDGET.set(false);
        assert_eq!(live(), 0);

        for n in 1..=2 {
            let before = DESTROYED.get();
            FAIL_ALLOC_IN.set(n);
            assert!(text_field_create(c"a".as_ptr(), c"x".as_ptr()).is_null());
            assert_eq!(FAIL_ALLOC_IN.get(), 0);
            assert_eq!(DESTROYED.get(), before + 1);
            assert_eq!(live(), 0);
        }
    }
}

#[test]
fn long_initial_text_grows_to_exactly_what_is_needed() {
    let long = "x".repeat(200);
    let cs = std::ffi::CString::new(long.clone()).unwrap();
    unsafe {
        let w = text_field_create(ptr::null(), cs.as_ptr());
        assert_eq!(text(w), long);
        // max(64 * 2, 201)
        assert_eq!((*data(w)).buffer_capacity, 201);
        assert_eq!(cursor(w), 200);
        destroy(w);
        assert_eq!(live(), 0);
    }
}

#[test]
fn typing_moving_and_deleting() {
    unsafe {
        let w = text_field_create(c"t".as_ptr(), c"ac".as_ptr());
        // Not focused: keys are not consumed.
        assert!(!send(w, key_press(b'b')));
        assert!(!send(w, key_down(KEY_LEFT)));
        (*w).focused = true;

        assert!(send(w, key_down(KEY_LEFT)));
        assert_eq!(cursor(w), 1);
        assert!(send(w, key_press(b'b')));
        assert_eq!(text(w), "abc");
        assert_eq!(cursor(w), 2);
        // Not printable: not consumed.
        assert!(!send(w, key_press(b'\n')));
        assert!(!send(w, key_press(0x7F)));
        assert!(!send(w, key_press(0xE9)));
        assert_eq!(text(w), "abc");

        assert!(send(w, key_down(KEY_HOME)));
        assert_eq!(cursor(w), 0);
        assert!(send(w, key_down(KEY_LEFT)));
        assert_eq!(cursor(w), 0);
        assert!(send(w, key_down(KEY_BACKSPACE)));
        assert_eq!(text(w), "abc");
        assert!(send(w, key_down(KEY_DELETE)));
        assert_eq!(text(w), "bc");
        assert_eq!(cursor(w), 0);
        assert!(send(w, key_down(KEY_END)));
        assert_eq!(cursor(w), 2);
        assert!(send(w, key_down(KEY_RIGHT)));
        assert_eq!(cursor(w), 2);
        assert!(send(w, key_down(KEY_DELETE)));
        assert_eq!(text(w), "bc");
        assert!(send(w, key_down(KEY_BACKSPACE)));
        assert_eq!(text(w), "b");
        assert_eq!(cursor(w), 1);
        assert!(send(w, key_down(KEY_ENTER)));
        assert!(!send(w, key_down(65)));
        assert!(!send(w, ev(UI_EVENT_KEY_DOWN + 1)));

        // The dirty flags are set even when Backspace deletes nothing.
        (*w).dirty = false;
        (*w).needs_redraw = false;
        assert!(send(w, key_down(KEY_HOME)));
        (*w).dirty = false;
        (*w).needs_redraw = false;
        assert!(send(w, key_down(KEY_BACKSPACE)));
        assert!((*w).dirty && (*w).needs_redraw);
        destroy(w);
        assert_eq!(live(), 0);
    }
}

#[test]
fn typing_past_the_capacity_grows_the_buffer() {
    unsafe {
        let w = text_field_create(c"t".as_ptr(), ptr::null());
        (*w).focused = true;
        for i in 0..130u32 {
            assert!(send(w, key_press(b'a' + (i % 26) as u8)));
        }
        assert_eq!((*data(w)).length, 130);
        // 64 -> 128 at 63 chars, 128 -> 256 at 127.
        assert_eq!((*data(w)).buffer_capacity, 256);
        let expect: String = (0..130u8).map(|i| (b'a' + i % 26) as char).collect();
        assert_eq!(text(w), expect);
        destroy(w);
        assert_eq!(live(), 0);
    }
}

#[test]
fn failed_growth_drops_the_edit() {
    unsafe {
        let w = text_field_create(c"t".as_ptr(), ptr::null());
        (*w).focused = true;
        for _ in 0..63 {
            send(w, key_press(b'q'));
        }
        FAIL_ALLOC_IN.set(1);
        assert!(send(w, key_press(b'z')));
        let d = data(w);
        assert!((*d).text.is_null());
        assert_eq!((*d).buffer_capacity, 128);
        assert_eq!((*d).length, 63);
        assert!(text_field_get_text(w).is_null());
        text_field_set_text(w, ptr::null());
        assert_eq!((*d).length, 63);
        // Backspace and Delete with no buffer do nothing.
        assert!(send(w, key_down(KEY_BACKSPACE)));
        assert!(send(w, key_down(KEY_HOME)));
        assert!(send(w, key_down(KEY_DELETE)));
        assert_eq!((*d).length, 63);
        destroy(w);
        assert_eq!(live(), 0);
    }
}

#[test]
fn set_text_clamps_the_cursor_only() {
    unsafe {
        let w = text_field_create(c"t".as_ptr(), c"abcdef".as_ptr());
        text_field_select_range(w, 2, 6);
        text_field_set_text(w, c"xy".as_ptr());
        assert_eq!(text(w), "xy");
        assert_eq!(cursor(w), 2);
        assert_eq!((*data(w)).selection_end, 6);
        text_field_set_cursor_position(w, 1);
        text_field_set_text(w, c"longer".as_ptr());
        assert_eq!(cursor(w), 1);

        let long = std::ffi::CString::new("y".repeat(100)).unwrap();
        text_field_set_text(w, long.as_ptr());
        assert_eq!((*data(w)).buffer_capacity, 128);
        assert_eq!(text(w).len(), 100);

        // Overlapping source: a suffix of the field's own buffer.
        text_field_set_text(w, c"0123456789".as_ptr());
        text_field_set_text(w, text_field_get_text(w).add(4));
        assert_eq!(text(w), "456789");
        text_field_set_text(w, text_field_get_text(w));
        assert_eq!(text(w), "456789");

        text_field_set_text(w, ptr::null());
        assert_eq!(text(w), "");
        assert_eq!(cursor(w), 0);
        destroy(w);
        assert_eq!(live(), 0);
    }
}

#[test]
fn cursor_and_selection_bounds() {
    unsafe {
        let w = text_field_create(c"t".as_ptr(), c"abc".as_ptr());
        (*w).dirty = false;
        text_field_set_cursor_position(w, 4);
        assert_eq!(cursor(w), 3);
        assert!(!(*w).dirty);
        text_field_set_cursor_position(w, 0);
        assert_eq!(cursor(w), 0);
        assert!((*w).dirty);
        text_field_select_range(w, 3, 1);
        assert_eq!(
            ((*data(w)).selection_start, (*data(w)).selection_end),
            (3, 1)
        );
        text_field_select_range(w, 0, 4);
        assert_eq!(
            ((*data(w)).selection_start, (*data(w)).selection_end),
            (3, 1)
        );
        destroy(w);
    }
}

#[test]
fn placeholder_is_strdup_freed_with_free_macro() {
    unsafe {
        let w = text_field_create(c"t".as_ptr(), ptr::null());
        let before = FOREIGN_FREES.get();
        text_field_set_placeholder(w, c"Enter value...".as_ptr());
        let p = (*data(w)).placeholder;
        assert_eq!(CStr::from_ptr(p).to_str().unwrap(), "Enter value...");
        // Its own placeholder back in: copied before the old one is freed.
        text_field_set_placeholder(w, p);
        assert_eq!(
            CStr::from_ptr((*data(w)).placeholder).to_str().unwrap(),
            "Enter value..."
        );
        assert_eq!(FOREIGN_FREES.get(), before + 1);
        text_field_set_placeholder(w, ptr::null());
        assert!((*data(w)).placeholder.is_null());
        assert_eq!(FOREIGN_FREES.get(), before + 2);
        text_field_set_placeholder(w, c"p".as_ptr());
        destroy(w);
        assert_eq!(FOREIGN_FREES.get(), before + 3);
        assert_eq!(live(), 0);
    }
}

#[test]
fn mouse_press_requests_focus_inside_only() {
    unsafe {
        let w = text_field_create(c"t".as_ptr(), ptr::null());
        let before = FOCUS_REQUESTS.get();
        assert!(!send(w, mouse_down(250.0, 10.0)));
        assert_eq!(FOCUS_REQUESTS.get(), before);
        assert!(send(w, mouse_down(10.0, 10.0)));
        assert_eq!(FOCUS_REQUESTS.get(), before + 1);
        assert!((*w).focused);
        // Consumed even when focus is refused.
        (*w).focused = false;
        (*w).enabled = false;
        assert!(send(w, mouse_down(200.0, 30.0)));
        assert!(!(*w).focused);
        assert!(!send(w, ev(UI_EVENT_MOUSE_DOWN + 1)));
        destroy(w);
    }
}

#[test]
fn null_arguments_are_ignored() {
    unsafe {
        let w = text_field_create(c"t".as_ptr(), c"ab".as_ptr());
        assert!(!handle_event_impl(
            ptr::null_mut(),
            &mut ev(UI_EVENT_KEY_PRESS)
        ));
        assert!(!handle_event_impl(w, ptr::null_mut()));
        destroy_impl(ptr::null_mut());
        render_impl(w);
        text_field_set_text(ptr::null_mut(), c"x".as_ptr());
        assert!(text_field_get_text(ptr::null()).is_null());
        text_field_set_placeholder(ptr::null_mut(), c"x".as_ptr());
        text_field_set_cursor_position(ptr::null_mut(), 0);
        assert_eq!(text_field_get_cursor_position(ptr::null()), 0);
        text_field_select_range(ptr::null_mut(), 0, 0);

        // A widget without text field data.
        let d = (*w).user_data;
        (*w).user_data = ptr::null_mut();
        assert!(!send(w, key_down(KEY_HOME)));
        assert!(text_field_get_text(w).is_null());
        text_field_set_text(w, c"x".as_ptr());
        (*w).user_data = d;
        assert_eq!(text(w), "ab");
        destroy(w);
        assert_eq!(live(), 0);
    }
}

#[test]
fn is_print_is_the_c_locale_table() {
    for b in 0..=255u8 {
        assert_eq!(
            is_print(b as c_char),
            (0x20..=0x7E).contains(&b),
            "byte {b:#x}"
        );
    }
}
