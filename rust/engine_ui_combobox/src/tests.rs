//! Unit tests. The C functions the crate calls are stood in for by the
//! `stubs` module: a copy of the `widget.c` behaviour the combo box relies on
//! (creation, destruction with children and handlers, the child list, the
//! setters and handler registration) and a malloc-backed allocator that
//! counts live blocks.

use super::*;
use core::ffi::CStr;
use std::cell::RefCell;

mod stubs {
    use super::super::types::{UIEventCallback, UIEventHandler, Vec2, Vec4, Widget};
    use core::ffi::{c_char, c_int, c_void};
    use std::cell::Cell;

    unsafe extern "C" {
        fn malloc(size: usize) -> *mut c_void;
        fn realloc(ptr: *mut c_void, size: usize) -> *mut c_void;
    }
    use super::super::c::{free, strdup};

    thread_local! {
        pub(super) static LIVE: Cell<i64> = const { Cell::new(0) };
        /// Fail the n-th next allocation (1 = the next one); 0 = never.
        pub(super) static FAIL_IN: Cell<u32> = const { Cell::new(0) };
        static NEXT_ID: Cell<u32> = const { Cell::new(1) };
    }

    fn should_fail() -> bool {
        let n = FAIL_IN.get();
        if n == 0 {
            return false;
        }
        FAIL_IN.set(n - 1);
        n == 1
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
        if should_fail() {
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
    extern "C" fn unified_memory_realloc(
        ptr: *mut c_void,
        size: usize,
        _flags: c_int,
        _file: *const c_char,
        _line: c_int,
        _function: *const c_char,
    ) -> *mut c_void {
        if should_fail() {
            return core::ptr::null_mut();
        }
        if ptr.is_null() {
            LIVE.set(LIVE.get() + 1);
        }
        // SAFETY: `ptr` is NULL or from malloc above.
        unsafe { realloc(ptr, size) }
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

    fn alloc(size: usize) -> *mut c_void {
        unified_memory_alloc(size, 4, 8, core::ptr::null(), 0, core::ptr::null())
    }
    fn dealloc(p: *mut c_void) {
        unified_memory_free(p, core::ptr::null(), 0, core::ptr::null());
    }

    #[unsafe(no_mangle)]
    unsafe extern "C" fn widget_create(name: *const c_char) -> *mut Widget {
        let w = alloc(size_of::<Widget>()).cast::<Widget>();
        if w.is_null() {
            return w;
        }
        // SAFETY: zeroed memory is a valid Widget; `name` is NULL or a C string.
        unsafe {
            core::ptr::write_bytes(w.cast::<u8>(), 0, size_of::<Widget>());
            (*w).id = NEXT_ID.get();
            NEXT_ID.set(NEXT_ID.get() + 1);
            (*w).name = strdup(if name.is_null() {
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
        }
        w
    }

    #[unsafe(no_mangle)]
    unsafe extern "C" fn widget_destroy(w: *mut Widget) {
        if w.is_null() {
            return;
        }
        // SAFETY: `w` is a live widget from `widget_create`.
        unsafe {
            if let Some(d) = (*w).destroy {
                d(w);
            }
            for i in 0..(*w).child_count as usize {
                widget_destroy(*(*w).children.add(i));
            }
            let mut h = (*w).event_handlers;
            while !h.is_null() {
                let next = (*h).next;
                dealloc(h.cast());
                h = next;
            }
            if !(*w).children.is_null() {
                dealloc((*w).children.cast());
            }
            free((*w).name.cast());
            if !(*w).text.is_null() {
                free((*w).text.cast());
            }
            dealloc(w.cast());
        }
    }

    #[unsafe(no_mangle)]
    unsafe extern "C" fn widget_add_child(parent: *mut Widget, child: *mut Widget) {
        if parent.is_null() || child.is_null() {
            return;
        }
        // SAFETY: both are live widgets.
        unsafe {
            if (*parent).child_count >= (*parent).child_capacity {
                let cap = if (*parent).child_capacity == 0 {
                    8
                } else {
                    (*parent).child_capacity * 2
                };
                let p = unified_memory_realloc(
                    (*parent).children.cast(),
                    cap as usize * size_of::<*mut Widget>(),
                    8,
                    core::ptr::null(),
                    0,
                    core::ptr::null(),
                );
                if p.is_null() {
                    return;
                }
                (*parent).children = p.cast();
                (*parent).child_capacity = cap;
            }
            (*child).parent = parent;
            *(*parent).children.add((*parent).child_count as usize) = child;
            (*parent).child_count += 1;
        }
    }

    #[unsafe(no_mangle)]
    unsafe extern "C" fn widget_remove_child(parent: *mut Widget, child: *mut Widget) {
        if parent.is_null() || child.is_null() {
            return;
        }
        // SAFETY: both are live widgets.
        unsafe {
            let n = (*parent).child_count as usize;
            let Some(at) = (0..n).find(|&i| *(*parent).children.add(i) == child) else {
                return;
            };
            (*child).parent = core::ptr::null_mut();
            for i in at..n - 1 {
                *(*parent).children.add(i) = *(*parent).children.add(i + 1);
            }
            (*parent).child_count -= 1;
        }
    }

    #[unsafe(no_mangle)]
    unsafe extern "C" fn widget_set_position(w: *mut Widget, p: Vec2) {
        if !w.is_null() {
            // SAFETY: live widget.
            unsafe { (*w).position = p };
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
            (*w).size = Vec2::new(x, y);
        }
    }

    #[unsafe(no_mangle)]
    unsafe extern "C" fn widget_set_text(w: *mut Widget, text: *const c_char) {
        if w.is_null() {
            return;
        }
        // SAFETY: live widget; `text` is NULL or a C string.
        unsafe {
            if !(*w).text.is_null() {
                free((*w).text.cast());
                (*w).text = core::ptr::null_mut();
            }
            if !text.is_null() {
                (*w).text = strdup(text);
            }
        }
    }

    #[unsafe(no_mangle)]
    unsafe extern "C" fn widget_set_visible(w: *mut Widget, visible: bool) {
        if !w.is_null() {
            // SAFETY: live widget.
            unsafe { (*w).visible = visible };
        }
    }

    #[unsafe(no_mangle)]
    unsafe extern "C" fn widget_add_event_handler(
        w: *mut Widget,
        event_type: u32,
        callback: UIEventCallback,
        user_data: *mut c_void,
    ) {
        if w.is_null() || callback.is_none() {
            return;
        }
        let h = alloc(size_of::<UIEventHandler>()).cast::<UIEventHandler>();
        if h.is_null() {
            return;
        }
        // SAFETY: `h` is a fresh block; `w` is live. Appended at the tail.
        unsafe {
            h.write(UIEventHandler {
                event_type,
                callback,
                user_data,
                active: true,
                next: core::ptr::null_mut(),
            });
            let mut link = &raw mut (*w).event_handlers;
            while !(*link).is_null() {
                link = &raw mut (**link).next;
            }
            *link = h;
            (*w).handler_count += 1;
        }
    }
}

use stubs::{FAIL_IN, LIVE};

thread_local! {
    static CALLS: RefCell<Vec<(usize, c_int, String, usize)>> = const { RefCell::new(Vec::new()) };
}

unsafe extern "C" fn record(
    combo: *mut Widget,
    index: c_int,
    text: *const c_char,
    ud: *mut c_void,
) {
    // SAFETY: the combo box passes one of its item strings.
    let text = unsafe { CStr::from_ptr(text) }
        .to_string_lossy()
        .into_owned();
    CALLS.with(|c| {
        c.borrow_mut()
            .push((combo as usize, index, text, ud as usize))
    });
}

fn calls() -> Vec<(usize, c_int, String, usize)> {
    CALLS.with(|c| core::mem::take(&mut *c.borrow_mut()))
}

fn s(p: *const c_char) -> Option<String> {
    // SAFETY: test strings are live C strings.
    (!p.is_null()).then(|| unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned())
}

unsafe fn data(w: *mut Widget) -> &'static mut ComboBoxData {
    // SAFETY: the caller passes a live combo box.
    unsafe { &mut *(*w).user_data.cast::<ComboBoxData>() }
}

unsafe fn child(w: *mut Widget, i: usize) -> *mut Widget {
    // SAFETY: the caller passes a live widget with more than `i` children.
    unsafe { *(*w).children.add(i) }
}

fn click() -> UIEvent {
    // SAFETY: all-zero is a valid UIEvent.
    let mut e: UIEvent = unsafe { core::mem::zeroed() };
    e.r#type = UI_EVENT_MOUSE_CLICK;
    e
}

/// Calls the first handler on `w` with `e`, as the widget dispatcher would.
unsafe fn dispatch(w: *mut Widget, e: &mut UIEvent) -> bool {
    // SAFETY: `w` is live and has at least one handler.
    unsafe {
        let h = (*w).event_handlers;
        assert!(!h.is_null());
        ((*h).callback.unwrap())(w, e, (*h).user_data)
    }
}

#[test]
fn create_builds_the_widget_tree() {
    // SAFETY: the stubs back every call.
    unsafe {
        let w = combobox_create(c"combo".as_ptr());
        assert!(!w.is_null());
        assert_eq!(s((*w).name), Some("combo".into()));
        assert_eq!(((*w).size.x(), (*w).size.y()), (150.0, 30.0));
        assert_eq!((*w).background_color.e, [0.2, 0.2, 0.2, 1.0]);
        assert_eq!((*w).border_color.e, [0.5, 0.5, 0.5, 1.0]);
        assert_eq!((*w).border_width, 1.0);
        assert_eq!((*w).handler_count, 1);
        let d = data(w);
        assert_eq!(d.item_count, 0);
        assert_eq!(d.item_capacity, 8);
        assert_eq!(d.selected_index, -1);
        assert!(!d.is_open);
        assert_eq!(d.max_dropdown_height, 200.0);
        assert!(d.on_select.is_none() && d.callback_user_data.is_null());
        assert_eq!((*w).child_count, 3);
        assert_eq!(child(w, 0), d.label_widget);
        assert_eq!(child(w, 1), d.button_widget);
        assert_eq!(child(w, 2), d.list_container);
        assert_eq!(s((*d.label_widget).text), Some("Select...".into()));
        assert_eq!((*d.button_widget).handler_count, 1);
        assert_eq!((*d.button_widget).background_color.e, [0.4, 0.4, 0.4, 1.0]);
        let list = d.list_container;
        assert!(!(*list).visible);
        assert_eq!((*list).z_index, 100);
        assert_eq!(((*list).position.x(), (*list).position.y()), (0.0, 30.0));
        assert_eq!(((*list).size.x(), (*list).size.y()), (150.0, 0.0));
        stubs_destroy(w);
    }
}

unsafe fn stubs_destroy(w: *mut Widget) {
    unsafe extern "C" {
        fn widget_destroy(w: *mut Widget);
    }
    // SAFETY: `w` is a live combo box.
    unsafe { widget_destroy(w) };
    assert_eq!(LIVE.get(), 0, "leaked allocations");
}

#[test]
fn create_failures_return_null_and_free() {
    // SAFETY: the stubs back every call.
    unsafe {
        FAIL_IN.set(1); // the widget
        assert!(combobox_create(c"x".as_ptr()).is_null());
        FAIL_IN.set(2); // the data
        assert!(combobox_create(c"x".as_ptr()).is_null());
        assert_eq!(LIVE.get(), 0);
        FAIL_IN.set(4); // the label widget: no label, everything else works
        let w = combobox_create(c"x".as_ptr());
        assert!(data(w).label_widget.is_null());
        assert_eq!((*w).child_count, 2);
        combobox_add_item(w, c"a".as_ptr());
        assert_eq!(combobox_get_selected_index(w), 0);
        stubs_destroy(w);
        FAIL_IN.set(3); // the item array
        let w = combobox_create(c"x".as_ptr());
        assert!(data(w).items.is_null());
        combobox_add_item(w, c"a".as_ptr());
        assert_eq!(data(w).item_count, 0);
        stubs_destroy(w);
    }
}

#[test]
fn items_selection_and_callbacks() {
    // SAFETY: the stubs back every call.
    unsafe {
        let w = combobox_create(c"c".as_ptr());
        combobox_set_on_select(w, Some(record), 7 as *mut c_void);
        combobox_add_item(w, c"a".as_ptr());
        assert_eq!(calls(), vec![(w as usize, 0, "a".into(), 7)]);
        combobox_add_item(w, ptr::null());
        for t in [c"b", c"c", c"d", c"e", c"f", c"g", c"h", c"i"] {
            combobox_add_item(w, t.as_ptr());
        }
        assert!(calls().is_empty());
        let d = data(w);
        assert_eq!((d.item_count, d.item_capacity), (9, 16));
        assert_eq!(s(combobox_get_selected_text(w)), Some("a".into()));
        assert_eq!(s((*d.label_widget).text), Some("a".into()));

        combobox_select_index(w, 3);
        assert_eq!(calls(), vec![(w as usize, 3, "d".into(), 7)]);
        assert_eq!(s((*d.label_widget).text), Some("d".into()));
        // Removing an earlier item keeps the same item selected.
        combobox_remove_item(w, 1);
        assert_eq!(combobox_get_selected_index(w), 2);
        assert_eq!(s(combobox_get_selected_text(w)), Some("d".into()));
        // Removing the selected item selects item 0.
        combobox_remove_item(w, 2);
        assert_eq!(calls(), vec![(w as usize, 0, "a".into(), 7)]);
        assert_eq!(d.item_count, 7);
        combobox_remove_item(w, 7);
        combobox_remove_item(w, -1);
        assert_eq!(d.item_count, 7);
        // Out of range clears the selection, no callback, label kept.
        combobox_select_index(w, 7);
        assert_eq!(combobox_get_selected_index(w), -1);
        assert!(combobox_get_selected_text(w).is_null());
        assert!(calls().is_empty());
        assert_eq!(s((*d.label_widget).text), Some("a".into()));

        combobox_clear_items(w);
        assert_eq!(
            (d.item_count, d.item_capacity, d.selected_index),
            (0, 16, -1)
        );
        combobox_set_max_height(w, 12.5);
        assert_eq!(d.max_dropdown_height, 12.5);
        stubs_destroy(w);
    }
}

#[test]
fn toggle_builds_rows_and_clicks_select() {
    // SAFETY: the stubs back every call.
    unsafe {
        let w = combobox_create(c"c".as_ptr());
        for t in [c"zero", c"one", c"two"] {
            combobox_add_item(w, t.as_ptr());
        }
        combobox_set_on_select(w, Some(record), ptr::null_mut());
        let mut e = click();
        assert!(dispatch(w, &mut e));
        let d = data(w);
        let list = d.list_container;
        assert!(d.is_open && (*list).visible);
        assert_eq!((*list).child_count, 3);
        assert_eq!((*list).size.y(), 75.0);
        for i in 0..3 {
            let row = child(list, i);
            assert_eq!(s((*row).name), Some(format!("item_{i}")));
            assert_eq!(((*row).size.x(), (*row).size.y()), (150.0, 25.0));
            assert_eq!((*row).position.y(), 25.0 * i as f32);
            assert_eq!((*row).background_color.e, [0.3, 0.3, 0.3, 1.0]);
            assert_eq!((*(*row).event_handlers).user_data as usize, i);
        }
        // Adding while open rebuilds the rows.
        combobox_add_item(w, c"three".as_ptr());
        assert_eq!((*list).child_count, 4);

        let row = child(list, 2);
        let mut e = click();
        assert!(dispatch(row, &mut e));
        assert!(e.handled && e.stop_propagation);
        assert_eq!(calls(), vec![(w as usize, 2, "two".into(), 0)]);
        assert!(!d.is_open && !(*list).visible);
        // A non-click event does nothing.
        let mut e = click();
        e.r#type = 3;
        assert!(!dispatch(row, &mut e));
        assert!(!dispatch(d.button_widget, &mut e));
        // Like C, the arrow's handler toggles the arrow widget itself, which
        // is not a combo box: it claims the click and changes nothing.
        let mut e = click();
        assert!(dispatch(d.button_widget, &mut e));
        assert!(!d.is_open);
        // The height cap applies on the next refresh.
        combobox_set_max_height(w, 60.0);
        let mut e = click();
        assert!(dispatch(w, &mut e));
        assert_eq!((*list).size.y(), 60.0);
        combobox_set_max_height(w, -1.0);
        combobox_toggle(w);
        combobox_toggle(w);
        assert_eq!((*list).size.y(), 100.0);
        stubs_destroy(w);
    }
}

#[test]
fn null_and_foreign_widgets_are_ignored() {
    // SAFETY: the stubs back every call.
    unsafe {
        combobox_add_item(ptr::null_mut(), c"a".as_ptr());
        combobox_remove_item(ptr::null_mut(), 0);
        combobox_clear_items(ptr::null_mut());
        combobox_select_index(ptr::null_mut(), 0);
        assert_eq!(combobox_get_selected_index(ptr::null()), -1);
        assert!(combobox_get_selected_text(ptr::null()).is_null());
        combobox_set_on_select(ptr::null_mut(), Some(record), ptr::null_mut());
        combobox_set_max_height(ptr::null_mut(), 1.0);
        combobox_toggle(ptr::null_mut());
        // After the destroy hook ran, the widget is no longer a combo box.
        let w = combobox_create(c"c".as_ptr());
        ((*w).destroy.unwrap())(w);
        assert!((*w).user_data.is_null());
        combobox_add_item(w, c"a".as_ptr());
        combobox_toggle(w);
        assert_eq!(combobox_get_selected_index(w), -1);
        // Deliberate: NULL events are refused instead of dereferenced.
        let h = (*w).event_handlers;
        assert!(!((*h).callback.unwrap())(
            w,
            ptr::null_mut(),
            ptr::null_mut()
        ));
        assert!(!on_item_event_proxy(
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut()
        ));
        let mut e = click();
        assert!(on_item_event_proxy(
            ptr::null_mut(),
            &mut e,
            ptr::null_mut()
        ));
        assert!(!e.handled);
        stubs_destroy(w);
    }
}

#[test]
fn item_names() {
    let mut buf = [0u8; 32];
    for (i, want) in [
        (0u32, "item_0"),
        (7, "item_7"),
        (42, "item_42"),
        (u32::MAX, "item_4294967295"),
    ] {
        let p = item_name(&mut buf, i);
        assert_eq!(s(p), Some(want.into()));
    }
}
