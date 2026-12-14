//! Unit tests. The C functions the crate calls are stood in for by the
//! `stubs` module: a copy of the `widget.c` behaviour the tab widget relies
//! on, a minimal button, a malloc-backed allocator that counts live blocks and
//! a logger that keeps the messages.

use super::*;
use core::ffi::c_int;

mod stubs {
    use super::super::types::{Button, UIEventCallback, Vec2, Vec4, Widget};
    use core::ffi::{c_char, c_int, c_void};
    use core::ptr;
    use std::cell::{Cell, RefCell};

    unsafe extern "C" {
        fn malloc(size: usize) -> *mut c_void;
        fn free(ptr: *mut c_void);
    }

    /// The stub button: a widget followed by the click callback.
    #[repr(C)]
    pub(super) struct TestButton {
        pub(super) widget: Widget,
        pub(super) on_click: UIEventCallback,
        pub(super) user_data: *mut c_void,
    }

    thread_local! {
        pub(super) static LIVE: Cell<i64> = const { Cell::new(0) };
        /// Fail the n-th next allocation (1 = next); 0 never.
        pub(super) static FAIL_IN: Cell<u32> = const { Cell::new(0) };
        pub(super) static LOG: RefCell<Vec<(c_int, c_int, String)>> =
            const { RefCell::new(Vec::new()) };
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
        let n = FAIL_IN.get();
        if n > 0 {
            FAIL_IN.set(n - 1);
            if n == 1 {
                return ptr::null_mut();
            }
        }
        LIVE.set(LIVE.get() + 1);
        // SAFETY: plain malloc, filled with a pattern so a field the port
        // forgets to set shows up.
        unsafe {
            let p = malloc(size);
            ptr::write_bytes(p.cast::<u8>(), 0xA5, size);
            p
        }
    }

    #[unsafe(no_mangle)]
    extern "C" fn unified_memory_free(
        p: *mut c_void,
        _file: *const c_char,
        _line: c_int,
        _function: *const c_char,
    ) {
        if !p.is_null() {
            LIVE.set(LIVE.get() - 1);
            // SAFETY: from malloc above.
            unsafe { free(p) };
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

    fn inv_layout(w: *mut Widget) {
        // SAFETY: live widgets only.
        unsafe {
            (*w).needs_layout = true;
            (*w).dirty = true;
            for i in 0..(*w).child_count {
                inv_layout(*(*w).children.add(i as usize));
            }
        }
    }

    #[unsafe(no_mangle)]
    unsafe extern "C" fn widget_init(w: *mut Widget, _name: *const c_char) -> bool {
        if w.is_null() {
            return false;
        }
        // SAFETY: zeroed memory is a valid Widget.
        unsafe {
            ptr::write_bytes(w.cast::<u8>(), 0, size_of::<Widget>());
            (*w).id = NEXT_ID.get();
            NEXT_ID.set(NEXT_ID.get() + 1);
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
        }
        true
    }

    #[unsafe(no_mangle)]
    unsafe extern "C" fn widget_create(name: *const c_char) -> *mut Widget {
        let w = unified_memory_alloc(size_of::<Widget>(), 4, 8, ptr::null(), 0, ptr::null())
            .cast::<Widget>();
        if !w.is_null() {
            // SAFETY: fresh allocation of a Widget's size.
            unsafe { widget_init(w, name) };
        }
        w
    }

    #[unsafe(no_mangle)]
    unsafe extern "C" fn widget_destroy(w: *mut Widget) {
        if w.is_null() {
            return;
        }
        // SAFETY: `w` is a live widget tree.
        unsafe {
            if let Some(d) = (*w).destroy {
                d(w);
            }
            for i in 0..(*w).child_count {
                widget_destroy(*(*w).children.add(i as usize));
            }
            unified_memory_free((*w).children.cast(), ptr::null(), 0, ptr::null());
            unified_memory_free(w.cast(), ptr::null(), 0, ptr::null());
        }
    }

    #[unsafe(no_mangle)]
    unsafe extern "C" fn widget_add_child(parent: *mut Widget, child: *mut Widget) {
        if parent.is_null() || child.is_null() {
            return;
        }
        // SAFETY: live widgets; the children array is ours.
        unsafe {
            let old = (*child).parent;
            if !old.is_null() {
                let n = (*old).child_count as usize;
                if let Some(at) = (0..n).find(|&i| *(*old).children.add(i) == child) {
                    for i in at..n - 1 {
                        *(*old).children.add(i) = *(*old).children.add(i + 1);
                    }
                    (*old).child_count -= 1;
                }
                (*child).parent = ptr::null_mut();
            }
            if (*parent).child_count >= (*parent).child_capacity {
                let cap = if (*parent).child_capacity == 0 {
                    8
                } else {
                    (*parent).child_capacity * 2
                };
                let arr = unified_memory_alloc(
                    cap as usize * size_of::<*mut Widget>(),
                    4,
                    8,
                    ptr::null(),
                    0,
                    ptr::null(),
                )
                .cast::<*mut Widget>();
                if arr.is_null() {
                    return;
                }
                ptr::write_bytes(arr, 0, cap as usize);
                if !(*parent).children.is_null() {
                    ptr::copy_nonoverlapping(
                        (*parent).children,
                        arr,
                        (*parent).child_count as usize,
                    );
                    unified_memory_free((*parent).children.cast(), ptr::null(), 0, ptr::null());
                }
                (*parent).children = arr;
                (*parent).child_capacity = cap;
            }
            (*child).parent = parent;
            *(*parent).children.add((*parent).child_count as usize) = child;
            (*parent).child_count += 1;
            inv_layout(parent);
            (*child).dirty = true;
        }
    }

    #[unsafe(no_mangle)]
    unsafe extern "C" fn widget_set_position(w: *mut Widget, p: Vec2) {
        if w.is_null() {
            return;
        }
        // SAFETY: live widget.
        unsafe {
            if (*w).position.x() != p.x() || (*w).position.y() != p.y() {
                (*w).position = p;
                inv_layout(w);
            }
        }
    }

    #[unsafe(no_mangle)]
    unsafe extern "C" fn widget_set_size(w: *mut Widget, size: Vec2) {
        if w.is_null() {
            return;
        }
        // SAFETY: live widget.
        unsafe {
            let x = (*w).min_size.x().max((*w).max_size.x().min(size.x()));
            let y = (*w).min_size.y().max((*w).max_size.y().min(size.y()));
            if (*w).size.x() != x || (*w).size.y() != y {
                (*w).size = Vec2::new(x, y);
                inv_layout(w);
            }
        }
    }

    #[unsafe(no_mangle)]
    unsafe extern "C" fn widget_set_background_color(w: *mut Widget, color: Vec4) {
        if !w.is_null() {
            // SAFETY: live widget.
            unsafe { (*w).background_color = color };
        }
    }

    #[unsafe(no_mangle)]
    unsafe extern "C" fn widget_set_visible(w: *mut Widget, visible: bool) {
        if !w.is_null() {
            // SAFETY: live widget.
            unsafe {
                if (*w).visible != visible {
                    (*w).visible = visible;
                    inv_layout(w);
                }
            }
        }
    }

    #[unsafe(no_mangle)]
    unsafe extern "C" fn widget_invalidate_layout(w: *mut Widget) {
        if !w.is_null() {
            inv_layout(w);
        }
    }

    #[unsafe(no_mangle)]
    unsafe extern "C" fn button_create(name: *const c_char, _label: *const c_char) -> *mut Button {
        let b = unified_memory_alloc(size_of::<TestButton>(), 4, 8, ptr::null(), 0, ptr::null())
            .cast::<TestButton>();
        if b.is_null() {
            return ptr::null_mut();
        }
        // SAFETY: fresh allocation of a TestButton's size.
        unsafe {
            widget_init(&raw mut (*b).widget, name);
            (*b).on_click = None;
            (*b).user_data = ptr::null_mut();
        }
        b.cast()
    }

    #[unsafe(no_mangle)]
    unsafe extern "C" fn button_set_on_click(
        b: *mut Button,
        callback: UIEventCallback,
        user_data: *mut c_void,
    ) {
        if b.is_null() {
            return;
        }
        let b = b.cast::<TestButton>();
        // SAFETY: every Button here is a TestButton.
        unsafe {
            (*b).on_click = callback;
            (*b).user_data = user_data;
        }
    }
}

use stubs::{FAIL_IN, LIVE, LOG, TestButton};

fn logs() -> Vec<(c_int, c_int, String)> {
    LOG.with(|l| core::mem::take(&mut *l.borrow_mut()))
}

fn bits(v: Vec4) -> [u32; 4] {
    // SAFETY: plain floats.
    unsafe { v.e.map(f32::to_bits) }
}

fn xy(v: Vec2) -> (f32, f32) {
    (v.x(), v.y())
}

unsafe fn child(parent: *mut Widget, i: usize) -> *mut Widget {
    // SAFETY: test-owned live widgets.
    unsafe { *(*parent).children.add(i) }
}

unsafe fn page() -> *mut Widget {
    // SAFETY: the stub in `stubs`.
    unsafe { c::widget_create(c"Page".as_ptr()) }
}

unsafe fn destroy(w: *mut Widget) {
    // SAFETY: the stub in `stubs`; `w` is a live widget tree.
    unsafe { c::widget_destroy(w) }
}

const ACTIVE: [u32; 4] = [
    0.3f32.to_bits(),
    0.3f32.to_bits(),
    0.3f32.to_bits(),
    1.0f32.to_bits(),
];
const INACTIVE: [u32; 4] = [
    0.2f32.to_bits(),
    0.2f32.to_bits(),
    0.2f32.to_bits(),
    1.0f32.to_bits(),
];

#[test]
fn create_sets_defaults_and_containers() {
    LIVE.set(0);
    // SAFETY: stubbed C functions.
    unsafe {
        let t = tab_widget_create(c"Tabs".as_ptr());
        assert!(!t.is_null());
        assert_eq!(tab_widget_get_active_tab(t), -1);
        assert_eq!((*t).header_height, 30.0);
        assert_eq!(bits((*t).active_tab_color), ACTIVE);
        assert_eq!(bits((*t).inactive_tab_color), INACTIVE);
        // Never written, so still the allocator's fill pattern.
        assert_eq!(bits((*t).header_background_color), [0xA5A5_A5A5; 4]);
        assert_eq!((*t).widget.child_count, 2);
        assert_eq!(child(&raw mut (*t).widget, 0), (*t).header_container);
        assert_eq!(child(&raw mut (*t).widget, 1), (*t).content_container);
        assert_eq!(xy((*(*t).header_container).size), (100.0, 30.0));
        assert!((*t).widget.layout.is_some() && (*t).widget.destroy.is_some());
        assert!(logs().is_empty());
        destroy(t.cast());
    }
    assert_eq!(LIVE.get(), 0);
}

#[test]
fn create_failures_free_everything_and_log() {
    for fail in 1..=3 {
        LIVE.set(0);
        FAIL_IN.set(fail);
        // SAFETY: stubbed C functions.
        let t = unsafe { tab_widget_create(ptr::null()) };
        FAIL_IN.set(0);
        assert!(t.is_null(), "fail {fail}");
        assert_eq!(LIVE.get(), 0, "fail {fail}");
        let expected = if fail == 1 {
            "Failed to allocate TabWidget"
        } else {
            "Failed to create tab containers"
        };
        assert_eq!(logs(), vec![(4, 16, expected.to_owned())]);
    }
}

#[test]
fn tabs_switch_colour_and_visibility() {
    LIVE.set(0);
    // SAFETY: stubbed C functions.
    unsafe {
        let t = tab_widget_create(c"Tabs".as_ptr());
        let (a, b) = (page(), page());
        tab_widget_add_tab(t, c"A".as_ptr(), a);
        assert_eq!(tab_widget_get_active_tab(t), 0);
        tab_widget_add_tab(t, c"B".as_ptr(), b);
        assert_eq!(tab_widget_get_active_tab(t), 0);
        let h = (*t).header_container;
        let (ba, bb) = (child(h, 0), child(h, 1));
        assert!((*a).visible && !(*b).visible);
        assert_eq!(bits((*ba).background_color), ACTIVE);
        assert_eq!(bits((*bb).background_color), INACTIVE);

        tab_widget_set_active_tab(t, 1);
        assert_eq!(tab_widget_get_active_tab(t), 1);
        assert!(!(*a).visible && (*b).visible);
        assert_eq!(bits((*ba).background_color), INACTIVE);
        assert_eq!(bits((*bb).background_color), ACTIVE);

        for bad in [-1, 2, i32::MIN, i32::MAX] {
            tab_widget_set_active_tab(t, bad);
            assert_eq!(tab_widget_get_active_tab(t), 1);
        }

        // Clicking the first button activates tab 0; a foreign widget is not
        // a tab button.
        let tb = ba.cast::<TestButton>();
        let click = (*tb).on_click.unwrap();
        assert_eq!((*tb).user_data, t.cast());
        assert!(click(ba, ptr::null_mut(), (*tb).user_data));
        assert_eq!(tab_widget_get_active_tab(t), 0);
        assert!(!click(a, ptr::null_mut(), (*tb).user_data));
        assert!(!click(ba, ptr::null_mut(), ptr::null_mut()));

        destroy(t.cast());
    }
    assert_eq!(LIVE.get(), 0);
}

thread_local! {
    static LAYOUTS: std::cell::RefCell<Vec<(usize, f32, f32)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

unsafe extern "C" fn record_layout(w: *mut Widget, aw: f32, ah: f32) {
    LAYOUTS.with(|l| l.borrow_mut().push((w as usize, aw, ah)));
}

#[test]
fn layout_places_buttons_and_active_page() {
    LIVE.set(0);
    // SAFETY: stubbed C functions.
    unsafe {
        let t = tab_widget_create(ptr::null());
        let (a, b) = (page(), page());
        (*b).layout = Some(record_layout);
        tab_widget_add_tab(t, ptr::null(), a);
        tab_widget_add_tab(t, ptr::null(), b);
        tab_widget_set_active_tab(t, 1);
        let h = (*t).header_container;
        (*child(h, 1)).layout = Some(record_layout);
        (*t).widget.layout.unwrap()(t.cast(), 500.0, 400.0);

        assert_eq!(xy((*h).position), (0.0, 0.0));
        assert_eq!(xy((*h).size), (500.0, 30.0));
        assert_eq!(xy((*child(h, 0)).position), (0.0, 0.0));
        assert_eq!(xy((*child(h, 1)).position), (102.0, 0.0));
        assert_eq!(xy((*child(h, 1)).size), (100.0, 30.0));
        let cc = (*t).content_container;
        assert_eq!(xy((*cc).position), (0.0, 30.0));
        assert_eq!(xy((*cc).size), (500.0, 370.0));
        assert_eq!(xy((*b).size), (500.0, 370.0));
        // The inactive page is not laid out.
        assert_eq!(xy((*a).size), (0.0, 0.0));
        let calls = LAYOUTS.with(|l| core::mem::take(&mut *l.borrow_mut()));
        assert_eq!(
            calls,
            vec![
                (child(h, 1) as usize, 100.0, 30.0),
                (b as usize, 500.0, 370.0)
            ]
        );
        // NULL widget: deliberate early return.
        (*t).widget.layout.unwrap()(ptr::null_mut(), 1.0, 1.0);
        destroy(t.cast());
    }
    assert_eq!(LIVE.get(), 0);
}

#[test]
fn failed_button_still_adds_page() {
    LIVE.set(0);
    // SAFETY: stubbed C functions.
    unsafe {
        let t = tab_widget_create(ptr::null());
        tab_widget_add_tab(t, ptr::null(), page());
        let p = page();
        FAIL_IN.set(1); // the button allocation
        tab_widget_add_tab(t, ptr::null(), p);
        FAIL_IN.set(0);
        assert_eq!((*(*t).header_container).child_count, 1);
        assert_eq!((*(*t).content_container).child_count, 2);
        // Tab 1 has no button: C reads the unused (zeroed) slot, the port
        // reads it the same way, so nothing is coloured.
        tab_widget_set_active_tab(t, 1);
        assert_eq!(tab_widget_get_active_tab(t), 1);
        assert!((*p).visible);
        destroy(t.cast());
    }
    assert_eq!(LIVE.get(), 0);
}

#[test]
fn null_arguments_are_ignored() {
    LIVE.set(0);
    // SAFETY: stubbed C functions.
    unsafe {
        tab_widget_add_tab(ptr::null_mut(), c"x".as_ptr(), ptr::null_mut());
        let p = page();
        tab_widget_add_tab(ptr::null_mut(), c"x".as_ptr(), p);
        assert!((*p).visible);
        destroy(p);
        let t = tab_widget_create(ptr::null());
        tab_widget_add_tab(t, c"x".as_ptr(), ptr::null_mut());
        assert_eq!((*(*t).header_container).child_count, 0);
        tab_widget_set_active_tab(ptr::null_mut(), 0);
        tab_widget_set_active_tab(t, 0);
        assert_eq!(tab_widget_get_active_tab(t), -1);
        assert_eq!(tab_widget_get_active_tab(ptr::null()), -1);
        destroy(t.cast());
    }
    assert_eq!(LIVE.get(), 0);
}
