//! Unit tests. The C functions the crate calls are stood in for by the
//! `stubs` module: a malloc-backed allocator (filled with a pattern, with
//! failure injection) and a logger that keeps each level and format string.

use super::*;
use core::ffi::c_int;

mod stubs {
    use core::ffi::{c_char, c_int, c_void};
    use std::cell::{Cell, RefCell};

    unsafe extern "C" {
        fn malloc(size: usize) -> *mut c_void;
    }

    thread_local! {
        pub(super) static FAIL_ALLOC: Cell<bool> = const { Cell::new(false) };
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
        // SAFETY: plain malloc. Filled with a pattern so a field the port
        // forgets to set shows up.
        unsafe {
            let p = malloc(size);
            core::ptr::write_bytes(p.cast::<u8>(), 0xA5, size);
            p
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
}

fn take_log() -> Vec<(c_int, String)> {
    stubs::LOG.with(|l| core::mem::take(&mut *l.borrow_mut()))
}

fn dialog(n: usize) -> *mut UIDialog {
    (0x1000 + n * 0x10) as *mut UIDialog
}

#[test]
fn create_sets_c_defaults_and_zeroes_padding() {
    unsafe {
        let m = modal_manager_create();
        assert!(!m.is_null());
        let r = &*m;
        assert_eq!(r.backdrop.color.lanes(), [0.0, 0.0, 0.0, 0.8]);
        assert_eq!(r.backdrop.opacity, 0.8);
        assert!(r.backdrop.intercept_events);
        assert_eq!(r.backdrop.fade, 0.0);
        assert_eq!(
            (r.base_z_index, r.z_index_step, r.next_z_index),
            (1000, 10, 1000)
        );
        assert!(r.intercept_events && r.backdrop_visible);
        assert_eq!(r.animation_speed, 2.0);
        assert!(r.dialogs.is_null());
        assert_eq!((r.count, r.capacity), (0, 0));
        // Padding after `fade` and after the two flags is zero, as after memset.
        let bytes = core::slice::from_raw_parts(m.cast::<u8>(), size_of::<ModalManager>());
        assert!(bytes[44..48].iter().all(|&b| b == 0));
        assert!(bytes[62..64].iter().all(|&b| b == 0));
        assert!(bytes[68..80].iter().all(|&b| b == 0));
        modal_manager_destroy(m);
        let log = take_log();
        assert_eq!(log[0], (c::INFO, "Created modal manager instance".into()));
        assert_eq!(log.last().unwrap().1, "Destroyed modal manager");
    }
}

#[test]
fn create_failure_logs_error() {
    stubs::FAIL_ALLOC.set(true);
    let m = unsafe { modal_manager_create() };
    stubs::FAIL_ALLOC.set(false);
    assert!(m.is_null());
    assert_eq!(
        take_log(),
        vec![(c::ERROR, "Failed to allocate modal manager".into())]
    );
}

#[test]
fn push_pop_grow_and_z_indices() {
    unsafe {
        let m = modal_manager_create();
        take_log();
        for i in 0..9 {
            modal_manager_push(m, dialog(i));
        }
        assert_eq!((*m).count, 9);
        assert_eq!((*m).capacity, 16); // 4, 8, 16
        assert_eq!((*m).next_z_index, 1090);
        assert_eq!(modal_manager_get_top_z_index(m), 1080);
        assert_eq!(modal_manager_get_top(m), dialog(8));
        let log = take_log();
        assert_eq!(log.len(), 9);
        assert_eq!(
            log[0].1,
            "Pushed modal dialog (Z-index: %u), total modals: %u"
        );
        modal_manager_push(m, ptr::null_mut());
        modal_manager_push(ptr::null_mut(), dialog(0));
        assert_eq!((*m).count, 9);
        assert!(take_log().is_empty());

        assert_eq!(modal_manager_pop(m), dialog(8));
        assert!((*(*m).dialogs.add(8)).is_null());
        // pop does not give back the Z-index.
        assert_eq!((*m).next_z_index, 1090);
        assert!(modal_manager_remove(m, dialog(3)));
        assert!(!modal_manager_remove(m, dialog(3)));
        assert!(!modal_manager_remove(m, ptr::null_mut()));
        assert_eq!((*m).count, 7);
        let order: Vec<_> = (0..7).map(|i| *(*m).dialogs.add(i)).collect();
        assert_eq!(order, [0, 1, 2, 4, 5, 6, 7].map(dialog).to_vec());
        assert!((*(*m).dialogs.add(7)).is_null());

        modal_manager_clear(m);
        assert_eq!((*m).count, 0);
        assert_eq!((*m).next_z_index, 1000);
        assert!(modal_manager_pop(m).is_null());
        assert!(modal_manager_get_top(m).is_null());
        assert_eq!(modal_manager_get_top_z_index(m), 0);
        modal_manager_destroy(m);
        take_log();
    }
}

#[test]
fn push_keeps_state_when_growth_fails() {
    unsafe {
        let m = modal_manager_create();
        for i in 0..4 {
            modal_manager_push(m, dialog(i));
        }
        take_log();
        let old = (*m).dialogs;
        stubs::FAIL_ALLOC.set(true);
        modal_manager_push(m, dialog(4));
        stubs::FAIL_ALLOC.set(false);
        assert_eq!(((*m).count, (*m).capacity, (*m).next_z_index), (4, 4, 1040));
        assert_eq!((*m).dialogs, old);
        assert!(take_log().is_empty());
        modal_manager_destroy(m);
        take_log();
    }
}

#[test]
fn backdrop_settings_clamp_like_c() {
    unsafe {
        let m = modal_manager_create();
        modal_manager_set_backdrop_opacity(m, 2.0);
        assert_eq!((*m).backdrop.opacity, 1.0);
        assert_eq!((*m).backdrop.color.lanes()[3], 1.0);
        modal_manager_set_backdrop_opacity(m, -3.0);
        assert_eq!((*m).backdrop.opacity.to_bits(), 0.0f32.to_bits());
        modal_manager_set_backdrop_opacity(m, f32::NAN);
        assert_eq!((*m).backdrop.opacity, 1.0);
        // fmaxf(0, -0) keeps the first argument: +0.
        modal_manager_set_backdrop_opacity(m, -0.0);
        assert_eq!((*m).backdrop.opacity.to_bits(), 0.0f32.to_bits());

        modal_manager_set_backdrop_color(m, Vec4::new(0.1, 0.2, 0.3, 0.4));
        assert_eq!((*m).backdrop.color.lanes(), [0.1, 0.2, 0.3, 0.4]);
        // Setting the colour does not touch opacity.
        assert_eq!((*m).backdrop.opacity.to_bits(), 0.0f32.to_bits());

        modal_manager_set_animation_speed(m, 0.0);
        assert_eq!((*m).animation_speed, 0.1);
        modal_manager_set_animation_speed(m, f32::NAN);
        assert_eq!((*m).animation_speed, 0.1);
        modal_manager_set_animation_speed(m, 5.0);
        assert_eq!((*m).animation_speed, 5.0);

        modal_manager_set_backdrop_visible(m, false);
        modal_manager_set_backdrop_intercept_events(m, false);
        assert!(!(*m).backdrop_visible && !(*m).backdrop.intercept_events);
        assert!((*m).intercept_events);

        modal_manager_set_z_index_step(m, 0);
        assert_eq!((*m).z_index_step, 1);
        modal_manager_set_base_z_index(m, u32::MAX);
        assert_eq!(modal_manager_allocate_z_index(m), u32::MAX);
        assert_eq!((*m).next_z_index, 0); // wraps like C
        assert_eq!(modal_manager_allocate_z_index(ptr::null_mut()), 0);
        modal_manager_destroy(m);
        take_log();
    }
}

#[test]
fn update_fades_and_ignores_non_positive_dt() {
    unsafe {
        let m = modal_manager_create();
        modal_manager_update(m, 0.25);
        assert_eq!((*m).backdrop.fade, 0.0);
        modal_manager_push(m, dialog(0));
        modal_manager_update(m, 0.25);
        assert_eq!(modal_manager_get_backdrop_fade(m), 0.5);
        modal_manager_update(m, 0.0);
        modal_manager_update(m, -1.0);
        assert_eq!((*m).backdrop.fade, 0.5);
        modal_manager_update(m, 10.0);
        assert_eq!((*m).backdrop.fade, 1.0);
        // A NaN dt is not <= 0: fminf(1, NaN) gives 1.
        modal_manager_update(m, f32::NAN);
        assert_eq!((*m).backdrop.fade, 1.0);
        modal_manager_pop(m);
        modal_manager_update(m, 0.125);
        assert_eq!((*m).backdrop.fade, 0.75);
        assert_eq!(modal_manager_get_backdrop_fade(ptr::null()), 0.0);
        modal_manager_destroy(m);
        take_log();
    }
}

#[test]
fn queries_events_and_render_logging() {
    unsafe {
        let m = modal_manager_create();
        let mut ev = UIEvent { event_type: 3 };
        assert!(!modal_manager_is_blocking_input(m));
        assert!(!modal_manager_has_active_modal(m));
        take_log();
        assert!(!modal_manager_handle_event(m, &mut ev));
        modal_manager_render_backdrop(m, 7);
        assert!(take_log().is_empty());

        modal_manager_push(m, dialog(0));
        modal_manager_push(m, dialog(1));
        take_log();
        assert!(modal_manager_is_blocking_input(m));
        assert!(modal_manager_has_active_modal(m));
        assert_eq!(modal_manager_get_count(m), 2);
        assert!(!modal_manager_handle_event(m, &mut ev));
        assert!(!modal_manager_handle_event(m, ptr::null_mut()));
        modal_manager_render_backdrop(m, 7);
        modal_manager_render_dialogs(m);
        let log = take_log();
        assert_eq!(
            log.iter().map(|l| l.1.as_str()).collect::<Vec<_>>(),
            [
                "Modal manager handling event type: %u",
                "Render backdrop at layer %u with opacity %.2f",
                "Render modal dialog %u",
                "Render modal dialog %u",
            ]
        );
        assert!(log.iter().all(|l| l.0 == c::DEBUG));
        modal_manager_set_backdrop_visible(m, false);
        modal_manager_render_backdrop(m, 7);
        assert!(take_log().is_empty());

        (*m).intercept_events = false;
        assert!(!modal_manager_is_blocking_input(m));
        assert_eq!(modal_manager_get_count(ptr::null()), 0);
        assert!(!modal_manager_is_blocking_input(ptr::null()));
        modal_manager_destroy(m);
        modal_manager_destroy(ptr::null_mut());
        take_log();
    }
}

#[test]
fn global_singleton_lifecycle() {
    unsafe {
        take_log();
        modal_manager_shutdown_global();
        let g = modal_manager_get_global();
        assert!(!g.is_null());
        assert_eq!(modal_manager_get_global(), g);
        let log = take_log();
        assert_eq!(
            log.iter().map(|l| l.1.as_str()).collect::<Vec<_>>(),
            [
                "Created modal manager instance",
                "Created global modal manager"
            ]
        );
        modal_manager_init_global();
        assert_eq!(modal_manager_get_global(), g);
        modal_manager_shutdown_global();
        modal_manager_shutdown_global();
        take_log();
        modal_manager_init_global();
        let g2 = modal_manager_get_global();
        assert!(!g2.is_null());
        assert_eq!(take_log().len(), 1); // init creates silently
        modal_manager_shutdown_global();
        take_log();

        // A failed creation still logs the global line and stays NULL.
        stubs::FAIL_ALLOC.set(true);
        assert!(modal_manager_get_global().is_null());
        stubs::FAIL_ALLOC.set(false);
        assert_eq!(take_log().last().unwrap().1, "Created global modal manager");
    }
}
