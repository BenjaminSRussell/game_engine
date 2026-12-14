//! Unit tests. The C functions the crate calls are stood in for by the
//! `stubs` module: a copy of the `widget.c` and `ui_button.c` behaviour the
//! menu relies on, a malloc-backed allocator that counts live blocks, and a
//! logger that keeps the format strings.

use super::*;
use core::ffi::{CStr, c_int};
use std::cell::RefCell;

mod stubs {
    use super::super::types::{ButtonCallback, UIButton, Vec2, Vec4, Widget};
    use core::ffi::{c_char, c_int, c_void};
    use std::cell::{Cell, RefCell};

    unsafe extern "C" {
        fn malloc(size: usize) -> *mut c_void;
        #[cfg_attr(target_env = "msvc", link_name = "_strdup")]
        pub(super) fn strdup(s: *const c_char) -> *mut c_char;
    }

    thread_local! {
        pub(super) static LIVE: Cell<i64> = const { Cell::new(0) };
        /// Fail the n-th next `unified_memory_alloc` (1 = next; 0 = never).
        pub(super) static FAIL_ALLOC_IN: Cell<u32> = const { Cell::new(0) };
        pub(super) static FAIL_WIDGET: Cell<bool> = const { Cell::new(false) };
        pub(super) static FAIL_BUTTON: Cell<bool> = const { Cell::new(false) };
        pub(super) static LOG: RefCell<Vec<(c_int, String)>> = const { RefCell::new(Vec::new()) };
        pub(super) static STYLES: RefCell<Vec<u32>> = const { RefCell::new(Vec::new()) };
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
        let n = FAIL_ALLOC_IN.get();
        if n > 0 {
            FAIL_ALLOC_IN.set(n - 1);
            if n == 1 {
                return core::ptr::null_mut();
            }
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

    /// Fills a zeroed widget the way `widget_create` does.
    unsafe fn init_widget(w: *mut Widget, name: *const c_char) {
        // SAFETY: `w` is a writable Widget; `name` is a C string.
        unsafe {
            core::ptr::write_bytes(w.cast::<u8>(), 0, size_of::<Widget>());
            (*w).id = NEXT_ID.get();
            NEXT_ID.set(NEXT_ID.get() + 1);
            (*w).name = strdup(name);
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
    }

    #[unsafe(no_mangle)]
    unsafe extern "C" fn widget_create(name: *const c_char) -> *mut Widget {
        if FAIL_WIDGET.get() {
            return core::ptr::null_mut();
        }
        let w = unified_memory_alloc(
            size_of::<Widget>(),
            0,
            0,
            core::ptr::null(),
            0,
            core::ptr::null(),
        )
        .cast::<Widget>();
        if !w.is_null() {
            // SAFETY: fresh allocation of a Widget.
            unsafe { init_widget(w, name) };
        }
        w
    }

    #[unsafe(no_mangle)]
    unsafe extern "C" fn widget_add_child(parent: *mut Widget, child: *mut Widget) {
        // SAFETY: both are live widgets.
        unsafe {
            if (*parent).child_count >= (*parent).child_capacity {
                let cap = if (*parent).child_capacity == 0 {
                    8
                } else {
                    (*parent).child_capacity * 2
                };
                let new = unified_memory_alloc(
                    cap as usize * size_of::<*mut Widget>(),
                    0,
                    0,
                    core::ptr::null(),
                    0,
                    core::ptr::null(),
                )
                .cast::<*mut Widget>();
                if !(*parent).children.is_null() {
                    core::ptr::copy_nonoverlapping(
                        (*parent).children,
                        new,
                        (*parent).child_count as usize,
                    );
                    unified_memory_free(
                        (*parent).children.cast(),
                        core::ptr::null(),
                        0,
                        core::ptr::null(),
                    );
                }
                (*parent).children = new;
                (*parent).child_capacity = cap;
            }
            (*child).parent = parent;
            *(*parent).children.add((*parent).child_count as usize) = child;
            (*parent).child_count += 1;
            (*parent).needs_layout = true;
        }
    }

    #[unsafe(no_mangle)]
    unsafe extern "C" fn widget_set_position(w: *mut Widget, p: Vec2) {
        // SAFETY: `w` is a live widget.
        unsafe { (*w).position = p };
    }
    #[unsafe(no_mangle)]
    unsafe extern "C" fn widget_set_size(w: *mut Widget, size: Vec2) {
        // SAFETY: `w` is a live widget.
        unsafe {
            let x = (*w).min_size.x().max((*w).max_size.x().min(size.x()));
            let y = (*w).min_size.y().max((*w).max_size.y().min(size.y()));
            (*w).size = Vec2::new(x, y);
        }
    }
    #[unsafe(no_mangle)]
    unsafe extern "C" fn widget_set_visible(w: *mut Widget, visible: bool) {
        // SAFETY: `w` is a live widget.
        unsafe { (*w).visible = visible };
    }
    #[unsafe(no_mangle)]
    unsafe extern "C" fn widget_is_visible(w: *const Widget) -> bool {
        // SAFETY: `w` is NULL or a live widget.
        !w.is_null() && unsafe { (*w).visible }
    }

    #[unsafe(no_mangle)]
    unsafe extern "C" fn ui_button_create(
        name: *const c_char,
        text: *const c_char,
    ) -> *mut UIButton {
        if FAIL_BUTTON.get() {
            return core::ptr::null_mut();
        }
        let b = unified_memory_alloc(
            size_of::<UIButton>(),
            0,
            0,
            core::ptr::null(),
            0,
            core::ptr::null(),
        )
        .cast::<UIButton>();
        // SAFETY: fresh allocation of a UIButton; zero bytes are valid.
        unsafe {
            core::ptr::write_bytes(b.cast::<u8>(), 0, size_of::<UIButton>());
            init_widget(
                b.cast(),
                if name.is_null() {
                    c"Button".as_ptr()
                } else {
                    name
                },
            );
            (*b).text = strdup(if text.is_null() { c"".as_ptr() } else { text });
        }
        b
    }
    #[unsafe(no_mangle)]
    unsafe extern "C" fn ui_button_set_style(b: *mut UIButton, style: u32) {
        STYLES.with(|s| s.borrow_mut().push(style));
        // SAFETY: `b` is a live button.
        unsafe { (*b).style = style };
    }
    #[unsafe(no_mangle)]
    unsafe extern "C" fn ui_button_set_text_color(b: *mut UIButton, color: Vec4) {
        // SAFETY: `b` is a live button.
        unsafe { (*b).text_color = color };
    }
    #[unsafe(no_mangle)]
    unsafe extern "C" fn ui_button_set_on_click(
        b: *mut UIButton,
        callback: ButtonCallback,
        user_data: *mut c_void,
    ) {
        // SAFETY: `b` is a live button.
        unsafe {
            (*b).on_click = callback;
            (*b).user_data = user_data;
        }
    }
}

use stubs::{FAIL_ALLOC_IN, FAIL_BUTTON, FAIL_WIDGET, LIVE, LOG, STYLES};

thread_local! {
    static CALLS: RefCell<Vec<(usize, i32, usize)>> = const { RefCell::new(Vec::new()) };
}

unsafe extern "C" fn record(menu: *mut UIContextMenu, id: i32, ud: *mut c_void) {
    CALLS.with(|c| c.borrow_mut().push((menu as usize, id, ud as usize)));
}

fn calls() -> Vec<(usize, i32, usize)> {
    CALLS.with(|c| core::mem::take(&mut *c.borrow_mut()))
}

fn logs() -> Vec<(c_int, String)> {
    LOG.with(|l| core::mem::take(&mut *l.borrow_mut()))
}

fn child(menu: *mut UIContextMenu, i: usize) -> *mut Widget {
    // SAFETY: the tests only ask for existing children.
    unsafe { *(*menu).base.children.add(i) }
}

/// Destroys the menu, then the child widgets it leaves behind (C leaves
/// them too), and checks nothing is left allocated.
unsafe fn destroy_all(menu: *mut UIContextMenu) {
    // SAFETY: `menu` is a live menu whose children came from the stubs.
    unsafe {
        let kids: Vec<*mut Widget> = (0..(*menu).base.child_count as usize)
            .map(|i| child(menu, i))
            .collect();
        ui_context_menu_destroy(menu);
        for w in kids {
            assert!((*w).user_data.is_null(), "destroy clears item data");
            c::free((*w).name.cast());
            c::memory_free(w.cast());
        }
    }
    assert_eq!(LIVE.get(), 0, "leak");
}

/// Frees a button's text too (the stub `ui_button_create` allocates it).
unsafe fn free_button_text(w: *mut Widget) {
    // SAFETY: `w` is a stub button.
    unsafe { c::free((*w.cast::<UIButton>()).text.cast()) };
}

#[test]
fn create_sets_defaults_and_destroy_frees_everything() {
    // SAFETY: the stubs provide every C function.
    unsafe {
        let menu = ui_context_menu_create(ptr::null());
        assert!(!menu.is_null());
        assert_eq!(
            CStr::from_ptr((*menu).base.name).to_str(),
            Ok("ContextMenu")
        );
        assert!(!(*menu).active);
        assert_eq!((*menu).width, 150.0);
        assert_eq!((*menu).item_height, 24.0);
        assert_eq!((*menu).bg_color.e, [0.15, 0.15, 0.15, 1.0]);
        assert_eq!((*menu).border_color.e, [0.3, 0.3, 0.3, 1.0]);
        assert_eq!((*menu).text_color.e, [1.0, 1.0, 1.0, 1.0]);
        assert!((*menu).on_select.is_none());
        assert!((*menu).user_data.is_null());
        assert!(!(*menu).base.visible);
        assert_eq!((*menu).base.z_index, 2000);
        assert!((*menu).base.render.is_some());
        assert!((*menu).base.layout.is_some());
        assert!((*menu).base.measure.is_some());
        assert!((*menu).base.destroy.is_some());
        assert!((*menu).base.handle_event.is_none());
        assert!(!ui_context_menu_is_visible(menu));
        // The base shell is freed: only the menu and its name remain.
        assert_eq!(LIVE.get(), 1);
        destroy_all(menu);
        assert!(logs().is_empty());
    }
}

#[test]
fn create_handles_allocation_failures() {
    // SAFETY: the stubs provide every C function.
    unsafe {
        FAIL_ALLOC_IN.set(1);
        assert!(ui_context_menu_create(c"m".as_ptr()).is_null());
        assert_eq!(
            logs(),
            vec![(c::ERROR, "Failed to allocate UI context menu".into())]
        );
        FAIL_WIDGET.set(true);
        assert!(ui_context_menu_create(c"m".as_ptr()).is_null());
        FAIL_WIDGET.set(false);
        assert_eq!(LIVE.get(), 0);
    }
}

#[test]
fn items_and_separators_lay_out_vertically() {
    // SAFETY: the stubs provide every C function.
    unsafe {
        let menu = ui_context_menu_create(c"Menu".as_ptr());
        ui_context_menu_add_item(menu, 7, c"Cut".as_ptr());
        ui_context_menu_add_separator(menu);
        ui_context_menu_add_item(menu, 9, c"Paste".as_ptr());
        assert_eq!((*menu).base.child_count, 3);
        assert_eq!(STYLES.with(|s| s.borrow().clone()), vec![4, 4]);

        let item = child(menu, 0).cast::<UIButton>();
        assert_eq!(CStr::from_ptr((*item).text).to_str(), Ok("Cut"));
        assert_eq!((*item).base.size.x(), 140.0);
        assert_eq!((*item).base.size.y(), 24.0);
        assert_eq!((*item).base.user_data, (*item).user_data);
        let data = (*item).user_data.cast::<MenuItemData>();
        assert_eq!((*data).menu, menu);
        assert_eq!((*data).id, 7);

        let sep = child(menu, 1);
        assert_eq!(CStr::from_ptr((*sep).name).to_str(), Ok("Separator"));
        assert_eq!((*sep).size.y(), 2.0);
        assert_eq!((*sep).background_color.e, [0.3, 0.3, 0.3, 1.0]);
        assert!((*sep).user_data.is_null());

        (*menu).width = 200.0;
        let m = ((*menu).base.measure.unwrap())(&raw mut (*menu).base, 0.0, 0.0);
        assert_eq!((m.x(), m.y()), (200.0, 10.0 + 26.0 + 4.0 + 26.0));

        ((*menu).base.layout.unwrap())(&raw mut (*menu).base, 0.0, 0.0);
        let ys: Vec<(f32, f32, f32)> = (0..3)
            .map(|i| {
                let w = child(menu, i);
                ((*w).position.y(), (*w).position.x(), (*w).size.x())
            })
            .collect();
        assert_eq!(
            ys,
            vec![(5.0, 5.0, 190.0), (31.0, 5.0, 190.0), (35.0, 5.0, 190.0)]
        );
        assert_eq!((*menu).base.size.x(), 200.0);
        assert_eq!((*menu).base.size.y(), 61.0 + 5.0);
        assert!(!(*menu).base.needs_layout);

        // render does nothing observable.
        ((*menu).base.render.unwrap())(&raw mut (*menu).base);
        ((*menu).base.render.unwrap())(ptr::null_mut());

        free_button_text(child(menu, 0));
        free_button_text(child(menu, 2));
        destroy_all(menu);
        logs();
        STYLES.with(|s| s.borrow_mut().clear());
    }
}

#[test]
fn clicking_an_item_selects_and_hides() {
    // SAFETY: the stubs provide every C function.
    unsafe {
        let menu = ui_context_menu_create(c"Menu".as_ptr());
        ui_context_menu_add_item(menu, 42, c"Copy".as_ptr());
        let item = child(menu, 0).cast::<UIButton>();
        let click = (*item).on_click.unwrap();

        ui_context_menu_show(menu, Vec2::new(3.5, -1.25));
        assert!(ui_context_menu_is_visible(menu));
        assert!((*menu).active);
        assert_eq!(
            ((*menu).base.position.x(), (*menu).base.position.y()),
            (3.5, -1.25)
        );
        assert_eq!(
            logs(),
            vec![(c::INFO, "Show context menu at (%.1f, %.1f)".into())]
        );

        // No callback yet: still hides.
        click(item, (*item).user_data);
        assert!(!ui_context_menu_is_visible(menu));
        assert!(!(*menu).active);
        assert!(calls().is_empty());

        ui_context_menu_set_callback(menu, Some(record), 0x55 as *mut c_void);
        ui_context_menu_show(menu, Vec2::new(0.0, 0.0));
        click(item, (*item).user_data);
        assert_eq!(calls(), vec![(menu as usize, 42, 0x55)]);
        assert!(!ui_context_menu_is_visible(menu));

        // NULL data does nothing.
        ui_context_menu_show(menu, Vec2::new(0.0, 0.0));
        click(item, ptr::null_mut());
        assert!(ui_context_menu_is_visible(menu));

        free_button_text(child(menu, 0));
        destroy_all(menu);
        logs();
        STYLES.with(|s| s.borrow_mut().clear());
    }
}

#[test]
fn add_failures_are_handled() {
    // SAFETY: the stubs provide every C function.
    unsafe {
        let menu = ui_context_menu_create(c"Menu".as_ptr());
        FAIL_BUTTON.set(true);
        ui_context_menu_add_item(menu, 1, c"x".as_ptr());
        FAIL_BUTTON.set(false);
        FAIL_WIDGET.set(true);
        ui_context_menu_add_separator(menu);
        FAIL_WIDGET.set(false);
        assert_eq!((*menu).base.child_count, 0);

        // The button is allocation 1; the item data allocation 2 fails.
        FAIL_ALLOC_IN.set(2);
        ui_context_menu_add_item(menu, 1, c"x".as_ptr());
        assert_eq!((*menu).base.child_count, 1);
        let item = child(menu, 0).cast::<UIButton>();
        assert!((*item).user_data.is_null());
        assert!((*item).base.user_data.is_null());
        ui_context_menu_show(menu, Vec2::new(0.0, 0.0));
        ((*item).on_click.unwrap())(item, (*item).user_data);
        assert!(ui_context_menu_is_visible(menu));

        free_button_text(child(menu, 0));
        destroy_all(menu);
        logs();
        STYLES.with(|s| s.borrow_mut().clear());
    }
}

#[test]
fn null_arguments_are_ignored() {
    // SAFETY: every function accepts NULL.
    unsafe {
        ui_context_menu_destroy(ptr::null_mut());
        ui_context_menu_add_item(ptr::null_mut(), 1, c"x".as_ptr());
        ui_context_menu_add_separator(ptr::null_mut());
        ui_context_menu_set_callback(ptr::null_mut(), Some(record), ptr::null_mut());
        ui_context_menu_show(ptr::null_mut(), Vec2::new(1.0, 1.0));
        ui_context_menu_hide(ptr::null_mut());
        assert!(!ui_context_menu_is_visible(ptr::null()));
        let menu = ui_context_menu_create(ptr::null());
        let m = ((*menu).base.measure.unwrap())(ptr::null_mut(), 1.0, 1.0);
        assert_eq!((m.x(), m.y()), (0.0, 0.0));
        ((*menu).base.layout.unwrap())(ptr::null_mut(), 1.0, 1.0);
        ((*menu).base.destroy.unwrap())(ptr::null_mut());
        destroy_all(menu);
        assert_eq!(LIVE.get(), 0);
        assert!(logs().is_empty());
    }
}
