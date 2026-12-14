//! Unit tests. The C functions the crate calls are stood in for by the
//! `stubs` module: a copy of the `widget.c` behaviour the scroll view relies
//! on (children arrays with a fixed capacity), a malloc-backed allocator that
//! counts live blocks, and a logger that keeps each message's format string.
//! `fmaxf` / `fminf` are the real C library ones.

use super::*;
use std::cell::Cell;

mod stubs {
    use super::super::types::{Vec2, Widget};
    use core::ffi::{c_char, c_int, c_void};
    use std::cell::{Cell, RefCell};

    unsafe extern "C" {
        fn malloc(size: usize) -> *mut c_void;
        fn calloc(n: usize, size: usize) -> *mut c_void;
        fn free(ptr: *mut c_void);
    }

    /// Children per widget in these stubs (`widget.c` grows the array).
    const CHILD_CAP: u32 = 8;

    thread_local! {
        pub(super) static LIVE: Cell<i64> = const { Cell::new(0) };
        pub(super) static FAIL_ALLOC: Cell<bool> = const { Cell::new(false) };
        pub(super) static FAIL_WIDGET: Cell<bool> = const { Cell::new(false) };
        pub(super) static INVALIDATIONS: Cell<u32> = const { Cell::new(0) };
        pub(super) static LOG: RefCell<Vec<(c_int, String)>> = const { RefCell::new(Vec::new()) };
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
        // SAFETY: plain malloc, filled with a pattern so a field the port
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
            unsafe { free(ptr) };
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
    unsafe extern "C" fn widget_create(_name: *const c_char) -> *mut Widget {
        if FAIL_WIDGET.get() {
            return core::ptr::null_mut();
        }
        LIVE.set(LIVE.get() + 1);
        // SAFETY: zeroed memory is a valid Widget (all pointers NULL, all
        // function slots None).
        unsafe {
            let w = calloc(1, size_of::<Widget>()).cast::<Widget>();
            (*w).visible = true;
            (*w).enabled = true;
            (*w).max_size = Vec2::new(f32::MAX, f32::MAX);
            (*w).dirty = true;
            (*w).needs_layout = true;
            w
        }
    }

    #[unsafe(no_mangle)]
    unsafe extern "C" fn widget_destroy(w: *mut Widget) {
        if w.is_null() {
            return;
        }
        // SAFETY: `w` is a live stub widget; children are live stub widgets.
        unsafe {
            if let Some(destroy) = (*w).destroy {
                destroy(w);
            }
            for i in 0..(*w).child_count as usize {
                widget_destroy(*(*w).children.add(i));
            }
            free((*w).children.cast());
            free(w.cast());
        }
        LIVE.set(LIVE.get() - 1);
    }

    #[unsafe(no_mangle)]
    unsafe extern "C" fn widget_add_child(parent: *mut Widget, child: *mut Widget) {
        // SAFETY: live stub widgets.
        unsafe {
            if !(*child).parent.is_null() {
                widget_remove_child((*child).parent, child);
            }
            if (*parent).children.is_null() {
                (*parent).children = calloc(CHILD_CAP as usize, size_of::<*mut Widget>()).cast();
                (*parent).child_capacity = CHILD_CAP;
            }
            assert!((*parent).child_count < CHILD_CAP);
            *(*parent).children.add((*parent).child_count as usize) = child;
            (*parent).child_count += 1;
            (*child).parent = parent;
            widget_invalidate_layout(parent);
        }
    }

    #[unsafe(no_mangle)]
    unsafe extern "C" fn widget_remove_child(parent: *mut Widget, child: *mut Widget) {
        // SAFETY: live stub widgets.
        unsafe {
            let n = (*parent).child_count as usize;
            let Some(i) = (0..n).find(|&i| *(*parent).children.add(i) == child) else {
                return;
            };
            (*child).parent = core::ptr::null_mut();
            for k in i..n - 1 {
                *(*parent).children.add(k) = *(*parent).children.add(k + 1);
            }
            (*parent).child_count -= 1;
            widget_invalidate_layout(parent);
        }
    }

    #[unsafe(no_mangle)]
    unsafe extern "C" fn widget_set_position(w: *mut Widget, p: Vec2) {
        // SAFETY: a live stub widget.
        unsafe {
            if (*w).position.x() != p.x() || (*w).position.y() != p.y() {
                (*w).position = p;
                (*w).dirty = true;
            }
        }
    }

    #[unsafe(no_mangle)]
    unsafe extern "C" fn widget_set_size(w: *mut Widget, size: Vec2) {
        // SAFETY: a live stub widget.
        unsafe {
            let x = (*w).min_size.x().max((*w).max_size.x().min(size.x()));
            let y = (*w).min_size.y().max((*w).max_size.y().min(size.y()));
            (*w).size = Vec2::new(x, y);
        }
    }

    #[unsafe(no_mangle)]
    unsafe extern "C" fn widget_invalidate_layout(w: *mut Widget) {
        INVALIDATIONS.set(INVALIDATIONS.get() + 1);
        // SAFETY: a live stub widget.
        unsafe {
            (*w).needs_layout = true;
            (*w).dirty = true;
        }
    }
}

use stubs::{FAIL_ALLOC, FAIL_WIDGET, INVALIDATIONS, LIVE, LOG};

unsafe extern "C" {
    fn widget_create(name: *const c_char) -> *mut Widget;
    fn widget_destroy(w: *mut Widget);
}

thread_local! {
    static LAID_OUT: Cell<(f32, f32)> = const { Cell::new((f32::NAN, f32::NAN)) };
}

/// A content layout hook that records its room and sizes the content 400x300.
unsafe extern "C" fn content_layout(w: *mut Widget, aw: f32, ah: f32) {
    LAID_OUT.set((aw, ah));
    // SAFETY: a live stub widget.
    unsafe { (*w).size = Vec2::new(400.0, 300.0) };
}

fn v(x: f32, y: f32) -> Vec2 {
    Vec2::new(x, y)
}

fn invalidations() -> u32 {
    INVALIDATIONS.replace(0)
}

unsafe fn data(w: *mut Widget) -> &'static mut ScrollViewData {
    // SAFETY: the caller passes a live scroll view.
    unsafe { &mut *(*w).user_data.cast::<ScrollViewData>() }
}

unsafe fn wheel(w: *mut Widget, delta: f32, modifiers: u32) -> bool {
    // SAFETY: zeroed bytes are a valid UIEvent.
    let mut e: UIEvent = unsafe { core::mem::zeroed() };
    e.r#type = UI_EVENT_MOUSE_WHEEL;
    e.modifiers = modifiers;
    e.data.mouse.wheel_delta = delta;
    // SAFETY: `w` is a live scroll view.
    unsafe { ((*w).handle_event.unwrap())(w, &raw mut e) }
}

unsafe fn layout(w: *mut Widget) {
    // SAFETY: `w` is a live scroll view.
    unsafe { ((*w).layout.unwrap())(w, 0.0, 0.0) }
}

fn bits(v: Vec2) -> (u32, u32) {
    (v.x().to_bits(), v.y().to_bits())
}

#[test]
fn create_sets_defaults_over_garbage() {
    unsafe {
        let w = scroll_view_create(c"sv".as_ptr(), v(200.0, 150.0));
        assert!(!w.is_null());
        assert_eq!(bits((*w).size), bits(v(200.0, 150.0)));
        let d = data(w);
        assert!(d.content.is_null());
        assert_eq!(bits(d.scroll_offset), (0, 0));
        assert!(d.show_h_scrollbar && d.show_v_scrollbar);
        assert_eq!(d.scrollbar_width, 12.0);
        assert!((*w).layout.is_some() && (*w).destroy.is_some());
        assert!((*w).handle_event.is_some() && (*w).render.is_none());
        widget_destroy(w);
        assert_eq!(LIVE.get(), 0);
    }
}

#[test]
fn create_failures_clean_up() {
    unsafe {
        FAIL_WIDGET.set(true);
        assert!(scroll_view_create(c"sv".as_ptr(), v(1.0, 1.0)).is_null());
        FAIL_WIDGET.set(false);
        assert!(LOG.with(|l| l.borrow().is_empty()));

        // The data allocation fails: the widget is destroyed again.
        FAIL_ALLOC.set(true);
        assert!(scroll_view_create(c"sv".as_ptr(), v(1.0, 1.0)).is_null());
        FAIL_ALLOC.set(false);
        assert_eq!(LIVE.get(), 0);
        let log = LOG.with(|l| l.take());
        assert_eq!(
            log,
            vec![(4, "Failed to allocate scroll view data".to_string())]
        );
    }
}

#[test]
fn content_is_a_child_and_is_replaced() {
    unsafe {
        let w = scroll_view_create(c"sv".as_ptr(), v(100.0, 100.0));
        let a = widget_create(c"a".as_ptr());
        let b = widget_create(c"b".as_ptr());
        scroll_view_set_content(w, a);
        assert_eq!(scroll_view_get_content(w), a);
        assert_eq!((*a).parent, w);
        assert_eq!((*w).child_count, 1);
        scroll_view_set_content(w, b);
        assert_eq!(scroll_view_get_content(w), b);
        assert!((*a).parent.is_null());
        assert_eq!((*w).child_count, 1);
        scroll_view_set_content(w, ptr::null_mut());
        assert!(scroll_view_get_content(w).is_null());
        assert_eq!((*w).child_count, 0);
        scroll_view_set_content(w, a);
        widget_destroy(b);
        // Destroying the scroll view destroys its content.
        widget_destroy(w);
        assert_eq!(LIVE.get(), 0);
    }
}

#[test]
fn layout_clamps_and_positions_the_content() {
    unsafe {
        let w = scroll_view_create(c"sv".as_ptr(), v(200.0, 100.0));
        let a = widget_create(c"a".as_ptr());
        (*a).layout = Some(content_layout);
        scroll_view_set_content(w, a);

        scroll_view_set_scroll_offset(w, v(1000.0, -5.0));
        layout(w);
        // Both scrollbars shown: unbounded room both ways.
        assert_eq!(LAID_OUT.get(), (1e9, 1e9));
        // 400 - (200 - 12) = 212; y clamps up to 0.
        assert_eq!(bits(scroll_view_get_scroll_offset(w)), bits(v(212.0, 0.0)));
        assert_eq!((*a).position.x(), -212.0);
        assert_eq!((*a).position.y().to_bits(), (-0.0f32).to_bits());

        scroll_view_set_show_scrollbars(w, false, true);
        layout(w);
        // No horizontal bar: the width is bounded by the viewport less the
        // vertical bar; the height is the full viewport.
        assert_eq!(LAID_OUT.get(), (188.0, 1e9));
        assert_eq!(scroll_view_get_scroll_offset(w).y(), 0.0);

        scroll_view_set_scroll_offset(w, v(10.0, 250.0));
        layout(w);
        assert_eq!(bits(scroll_view_get_scroll_offset(w)), bits(v(10.0, 200.0)));
        widget_destroy(w);
        assert_eq!(LIVE.get(), 0);
    }
}

#[test]
fn layout_without_content_or_null_does_nothing() {
    unsafe {
        let w = scroll_view_create(c"sv".as_ptr(), v(10.0, 10.0));
        scroll_view_set_scroll_offset(w, v(-3.0, 7.0));
        layout(w);
        assert_eq!(bits(scroll_view_get_scroll_offset(w)), bits(v(-3.0, 7.0)));
        // Deliberate: C crashes here.
        ((*w).layout.unwrap())(ptr::null_mut(), 0.0, 0.0);
        widget_destroy(w);
    }
}

#[test]
fn wheel_scrolls_vertically_or_with_shift_horizontally() {
    unsafe {
        let w = scroll_view_create(c"sv".as_ptr(), v(10.0, 10.0));
        invalidations();
        assert!(wheel(w, -1.0, 0));
        assert_eq!(bits(scroll_view_get_scroll_offset(w)), bits(v(0.0, 20.0)));
        assert!(wheel(w, 0.5, UI_MODIFIER_SHIFT | 2));
        assert_eq!(bits(scroll_view_get_scroll_offset(w)), bits(v(-10.0, 20.0)));
        assert_eq!(invalidations(), 2);
        // No change: not consumed.
        assert!(!wheel(w, 0.0, 0));
        assert_eq!(invalidations(), 0);
        // A NaN offset always counts as a change.
        scroll_view_set_scroll_offset(w, v(f32::NAN, 0.0));
        invalidations();
        assert!(wheel(w, 0.0, 0));
        // Other events are ignored; NULL arguments are refused (C crashes).
        let mut e: UIEvent = core::mem::zeroed();
        e.r#type = UI_EVENT_MOUSE_WHEEL - 1;
        e.data.mouse.wheel_delta = 1.0;
        assert!(!((*w).handle_event.unwrap())(w, &raw mut e));
        assert!(!((*w).handle_event.unwrap())(w, ptr::null_mut()));
        assert!(!((*w).handle_event.unwrap())(ptr::null_mut(), &raw mut e));
        widget_destroy(w);
    }
}

#[test]
fn setters_invalidate_only_on_change() {
    unsafe {
        let w = scroll_view_create(c"sv".as_ptr(), v(10.0, 10.0));
        invalidations();
        scroll_view_set_scroll_offset(w, v(0.0, 0.0));
        scroll_view_set_show_scrollbars(w, true, true);
        assert_eq!(invalidations(), 0);
        scroll_view_scroll_to(w, v(1.0, 2.0));
        scroll_view_scroll_by(w, v(0.5, -4.0));
        assert_eq!(bits(scroll_view_get_scroll_offset(w)), bits(v(1.5, -2.0)));
        scroll_view_set_show_scrollbars(w, true, false);
        assert_eq!(invalidations(), 3);
        let (mut h, mut vv) = (false, true);
        scroll_view_get_show_scrollbars(w, &raw mut h, &raw mut vv);
        assert!(h && !vv);
        scroll_view_get_show_scrollbars(w, ptr::null_mut(), ptr::null_mut());
        widget_destroy(w);
    }
}

#[test]
fn null_and_dataless_widgets_are_ignored() {
    unsafe {
        let plain = widget_create(c"p".as_ptr());
        for w in [ptr::null_mut(), plain] {
            scroll_view_set_content(w, plain);
            assert!(scroll_view_get_content(w).is_null());
            scroll_view_set_scroll_offset(w, v(1.0, 1.0));
            scroll_view_scroll_by(w, v(1.0, 1.0));
            scroll_view_scroll_to(w, v(1.0, 1.0));
            assert_eq!(bits(scroll_view_get_scroll_offset(w)), (0, 0));
            scroll_view_set_show_scrollbars(w, false, false);
            let (mut h, mut vv) = (true, true);
            scroll_view_get_show_scrollbars(w, &raw mut h, &raw mut vv);
            assert!(h && vv);
        }
        assert_eq!((*plain).child_count, 0);
        widget_destroy(plain);
        assert_eq!(LIVE.get(), 0);
    }
}
