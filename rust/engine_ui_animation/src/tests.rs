//! Unit tests. The C functions the crate calls are stood in for by the
//! `stubs` module: widget setters/getters that write the widget fields, a
//! malloc-backed allocator that counts live blocks, and a logger that keeps
//! the format strings. The active list is global, so every test holds
//! `LOCK` and starts from `reset()`.

use super::*;
use std::sync::Mutex;
use std::sync::atomic::AtomicU32;

static LOCK: Mutex<()> = Mutex::new(());

mod stubs {
    use super::super::types::{Vec2, Vec4, Widget};
    use core::ffi::{CStr, c_char, c_int, c_void};
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};

    unsafe extern "C" {
        fn malloc(size: usize) -> *mut c_void;
        fn realloc(ptr: *mut c_void, size: usize) -> *mut c_void;
        fn free(ptr: *mut c_void);
    }

    pub(super) static LIVE: AtomicI64 = AtomicI64::new(0);
    pub(super) static FAIL_ALLOC: AtomicBool = AtomicBool::new(false);
    pub(super) static LOG: Mutex<Vec<String>> = Mutex::new(Vec::new());

    #[unsafe(no_mangle)]
    extern "C" fn unified_memory_alloc(
        size: usize,
        _strategy: c_int,
        _flags: c_int,
        _file: *const c_char,
        _line: c_int,
        _function: *const c_char,
    ) -> *mut c_void {
        if FAIL_ALLOC.load(Ordering::Relaxed) {
            return core::ptr::null_mut();
        }
        LIVE.fetch_add(1, Ordering::Relaxed);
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
        if FAIL_ALLOC.load(Ordering::Relaxed) {
            return core::ptr::null_mut();
        }
        if ptr.is_null() {
            LIVE.fetch_add(1, Ordering::Relaxed);
        }
        // SAFETY: from malloc/realloc above.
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
            LIVE.fetch_sub(1, Ordering::Relaxed);
            // SAFETY: from malloc/realloc above.
            unsafe { free(ptr) };
        }
    }

    /// Non-variadic stand-in: the crate's messages have no conversions.
    #[unsafe(no_mangle)]
    unsafe extern "C" fn unified_logger_log(
        _level: c_int,
        _category: c_int,
        _file: *const c_char,
        _line: c_int,
        _function: *const c_char,
        format: *const c_char,
    ) {
        // SAFETY: the crate passes a NUL-terminated format.
        let s = unsafe { CStr::from_ptr(format) };
        LOG.lock().unwrap().push(s.to_string_lossy().into_owned());
    }

    #[unsafe(no_mangle)]
    unsafe extern "C" fn widget_set_opacity(w: *mut Widget, opacity: f32) {
        // SAFETY: tests pass live widgets or NULL.
        if let Some(w) = unsafe { w.as_mut() } {
            w.opacity = opacity;
        }
    }
    #[unsafe(no_mangle)]
    unsafe extern "C" fn widget_get_position(w: *const Widget) -> Vec2 {
        // SAFETY: as above.
        unsafe { w.as_ref() }.map_or(Vec2::new(0.0, 0.0), |w| w.position)
    }
    #[unsafe(no_mangle)]
    unsafe extern "C" fn widget_set_position(w: *mut Widget, p: Vec2) {
        // SAFETY: as above.
        if let Some(w) = unsafe { w.as_mut() } {
            w.position = Vec2::new(p.x(), p.y());
        }
    }
    #[unsafe(no_mangle)]
    unsafe extern "C" fn widget_get_size(w: *const Widget) -> Vec2 {
        // SAFETY: as above.
        unsafe { w.as_ref() }.map_or(Vec2::new(0.0, 0.0), |w| w.size)
    }
    #[unsafe(no_mangle)]
    unsafe extern "C" fn widget_set_size(w: *mut Widget, s: Vec2) {
        // SAFETY: as above.
        if let Some(w) = unsafe { w.as_mut() } {
            w.size = Vec2::new(s.x(), s.y());
        }
    }
    #[unsafe(no_mangle)]
    unsafe extern "C" fn widget_set_background_color(w: *mut Widget, c: Vec4) {
        // SAFETY: as above.
        if let Some(w) = unsafe { w.as_mut() } {
            w.background_color = c;
        }
    }
    #[unsafe(no_mangle)]
    unsafe extern "C" fn widget_set_text_color(w: *mut Widget, c: Vec4) {
        // SAFETY: as above.
        if let Some(w) = unsafe { w.as_mut() } {
            w.text_color = c;
        }
    }
    #[unsafe(no_mangle)]
    unsafe extern "C" fn widget_set_border_color(w: *mut Widget, c: Vec4) {
        // SAFETY: as above.
        if let Some(w) = unsafe { w.as_mut() } {
            w.border_color = c;
        }
    }
    #[unsafe(no_mangle)]
    unsafe extern "C" fn widget_set_visible(w: *mut Widget, v: bool) {
        // SAFETY: as above.
        if let Some(w) = unsafe { w.as_mut() } {
            w.visible = v;
        }
    }
}

use std::sync::atomic::Ordering;

fn reset() -> std::sync::MutexGuard<'static, ()> {
    let guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    ui_animation_destroy_all();
    ui_animation_init();
    stubs::FAIL_ALLOC.store(false, Ordering::Relaxed);
    stubs::LOG.lock().unwrap().clear();
    guard
}

fn live() -> i64 {
    stubs::LIVE.load(Ordering::Relaxed)
}

fn widget() -> Box<Widget> {
    // SAFETY: Widget is plain data; all-zero is valid (NULL pointers, None).
    let mut w: Box<Widget> = Box::new(unsafe { core::mem::zeroed() });
    w.opacity = 1.0;
    w.visible = true;
    w.size = Vec2::new(100.0, 50.0);
    w
}

#[test]
fn create_defaults_and_destroy_frees() {
    let _g = reset();
    let before = live();
    // SAFETY: the crate's own API on its own animations.
    unsafe {
        let a = ui_animation_create(ptr::null_mut(), UI_ANIM_OPACITY, 2.0);
        assert!(!a.is_null());
        assert_eq!((*a).duration, 2.0);
        assert_eq!((*a).easing, UI_EASE_LINEAR);
        assert!(!(*a).is_playing && !(*a).is_finished && !(*a).auto_destroy);
        assert!((*a).keyframes.is_null() && (*a).next.is_null());
        assert_eq!((*a).values, TweenValues::default());
        ui_animation_add_keyframe_float(a, 0.5, 1.0, 0);
        assert_eq!(live(), before + 2);
        ui_animation_destroy(a);
        assert_eq!(live(), before);
    }
}

#[test]
fn create_failure_logs() {
    let _g = reset();
    stubs::FAIL_ALLOC.store(true, Ordering::Relaxed);
    // SAFETY: as above.
    let a = unsafe { ui_animation_create(ptr::null_mut(), 0, 1.0) };
    stubs::FAIL_ALLOC.store(false, Ordering::Relaxed);
    assert!(a.is_null());
    assert_eq!(
        *stubs::LOG.lock().unwrap(),
        vec!["Failed to allocate UIAnimation".to_string()]
    );
}

#[test]
fn float_tween_with_custom_target_and_callback() {
    let _g = reset();
    static HITS: AtomicU32 = AtomicU32::new(0);
    unsafe extern "C" fn done(_a: *mut UIAnimation, ud: *mut c_void) {
        // SAFETY: `ud` points at the test's `inc`.
        HITS.fetch_add(unsafe { *ud.cast::<u32>() }, Ordering::Relaxed);
    }
    let mut value = 0.0f32;
    let mut inc = 1u32;
    // SAFETY: as above; `value` and `inc` outlive the animation.
    unsafe {
        let a = ui_animation_create(ptr::null_mut(), UI_ANIM_OPACITY, 1.0);
        ui_animation_bind_float(a, &mut value);
        ui_animation_set_float(a, 10.0, 20.0);
        ui_animation_set_callback(a, Some(done), (&raw mut inc).cast());
        ui_animation_play(a);
        ui_animation_update(0.25);
        assert_eq!(value, 12.5);
        ui_animation_update(1.0);
        assert_eq!(value, 20.0);
        assert!((*a).is_finished && !(*a).is_playing);
        assert_eq!(HITS.load(Ordering::Relaxed), 1);
        ui_animation_update(1.0);
        assert_eq!(HITS.load(Ordering::Relaxed), 1);
        ui_animation_destroy(a);
    }
}

#[test]
fn delay_swallows_frame() {
    let _g = reset();
    let mut value = -1.0f32;
    // SAFETY: as above.
    unsafe {
        let a = ui_animation_create(ptr::null_mut(), 0, 1.0);
        ui_animation_bind_float(a, &mut value);
        ui_animation_set_float(a, 0.0, 1.0);
        ui_animation_set_delay(a, 0.1);
        ui_animation_play(a);
        ui_animation_update(0.5);
        assert_eq!(value, -1.0);
        ui_animation_update(0.5);
        assert_eq!(value, 0.5);
        ui_animation_destroy(a);
    }
}

#[test]
fn ping_pong_loop_reverses() {
    let _g = reset();
    let mut value = 0.0f32;
    // SAFETY: as above.
    unsafe {
        let a = ui_animation_create(ptr::null_mut(), 0, 1.0);
        ui_animation_bind_float(a, &mut value);
        ui_animation_set_float(a, 0.0, 4.0);
        ui_animation_set_loop(a, true, true);
        ui_animation_play(a);
        ui_animation_update(1.0);
        assert!((*a).reverse);
        assert_eq!(value, 0.0); // t = 1, reversed → 0
        ui_animation_update(0.25);
        assert_eq!(value, 3.0);
        ui_animation_destroy(a);
    }
}

#[test]
fn keyframes_sorted_and_sampled() {
    let _g = reset();
    let mut v = Vec2::new(0.0, 0.0);
    // SAFETY: as above.
    unsafe {
        let a = ui_animation_create(ptr::null_mut(), 0, 1.0);
        ui_animation_bind_vec2(a, &mut v);
        for (t, x) in [
            (1.0, 10.0),
            (0.0, 0.0),
            (0.5, 4.0),
            (0.75, 6.0),
            (0.25, 2.0),
        ] {
            ui_animation_add_keyframe_vec2(a, t, Vec2::new(x, -x), 0);
        }
        assert_eq!((*a).keyframe_count, 5);
        assert_eq!((*a).keyframe_capacity, 8);
        let times: Vec<f32> = (0..5).map(|i| (*(*a).keyframes.add(i)).time).collect();
        assert_eq!(times, [0.0, 0.25, 0.5, 0.75, 1.0]);
        ui_animation_play(a);
        ui_animation_update(0.625);
        assert_eq!((v.x(), v.y()), (5.0, -5.0));
        ui_animation_destroy(a);
    }
}

#[test]
fn chain_starts_next_and_destroy_frees_sequence() {
    let _g = reset();
    let before = live();
    // SAFETY: as above.
    unsafe {
        let a = ui_animation_create(ptr::null_mut(), 0, 1.0);
        let b = ui_animation_create(ptr::null_mut(), 0, 1.0);
        ui_animation_chain(a, b);
        assert_eq!(head(), a);
        ui_animation_play(a);
        ui_animation_update(2.0);
        assert!((*b).is_playing);
        assert!((*a).next_in_sequence.is_null());
        assert_eq!(head(), b);

        // A cycle is freed once.
        let c = ui_animation_create(ptr::null_mut(), 0, 1.0);
        let d = ui_animation_create(ptr::null_mut(), 0, 1.0);
        ui_animation_chain(c, d);
        ui_animation_chain(d, c);
        ui_animation_destroy(c);
        ui_animation_destroy_all();
    }
    assert_eq!(live(), before);
}

#[test]
fn auto_destroy_and_widget_properties() {
    let _g = reset();
    let before = live();
    let mut w = widget();
    let wp: *mut Widget = &mut *w;
    // SAFETY: as above; `w` outlives the animations.
    unsafe {
        let a = ui_animate_move(wp, Vec2::new(10.0, 20.0), 1.0, UI_EASE_LINEAR);
        (*a).auto_destroy = true;
        let c = ui_animation_create(wp, UI_ANIM_TEXT_COLOR, 1.0);
        ui_animation_set_vec4(
            c,
            Vec4::new(0.0, 0.0, 0.0, 0.0),
            Vec4::new(1.0, 2.0, 3.0, 4.0),
        );
        ui_animation_play(c);
        ui_animation_update(0.5);
        assert_eq!((w.position.x(), w.position.y()), (5.0, 10.0));
        assert_eq!(w.text_color.lanes(), [0.5, 1.0, 1.5, 2.0]);
        ui_animation_update(0.5);
        assert_eq!(live(), before + 1); // the move animation destroyed itself
        ui_animation_destroy(c);
    }
    assert_eq!(live(), before);
}

#[test]
fn transitions_free_their_data() {
    let _g = reset();
    let before = live();
    let mut cur = widget();
    let mut nxt = widget();
    let (cp, np): (*mut Widget, *mut Widget) = (&mut *cur, &mut *nxt);
    for kind in 0..8 {
        cur.visible = true;
        cur.opacity = 1.0;
        cur.position = Vec2::new(0.0, 0.0);
        // SAFETY: as above.
        unsafe {
            ui_transition_screen(cp, np, kind, 0.5);
            ui_transition_screen(ptr::null_mut(), np, kind, 0.5);
            ui_transition_screen(cp, ptr::null_mut(), kind, 0.5);
            for _ in 0..4 {
                ui_animation_update(0.25);
            }
        }
        assert_eq!(live(), before, "kind {kind}");
        assert_eq!(
            (nxt.position.x(), nxt.position.y()),
            (0.0, 0.0),
            "kind {kind}"
        );
        if kind != 5 {
            assert!(!cur.visible, "kind {kind}");
        }
    }
    assert_eq!(nxt.opacity, 1.0);
    assert_eq!((nxt.size.x(), nxt.size.y()), (100.0, 50.0));
}

#[test]
fn null_arguments_are_ignored() {
    let _g = reset();
    let n = ptr::null_mut();
    // SAFETY: every function accepts NULL.
    unsafe {
        ui_animation_destroy(n);
        ui_animation_chain(n, n);
        ui_animation_set_float(n, 1.0, 2.0);
        ui_animation_set_vec2(n, Vec2::new(1.0, 1.0), Vec2::new(1.0, 1.0));
        ui_animation_set_vec4(
            n,
            Vec4::new(1.0, 1.0, 1.0, 1.0),
            Vec4::new(1.0, 1.0, 1.0, 1.0),
        );
        ui_animation_set_easing(n, 1);
        ui_animation_set_bezier_curve(n, 0.0, 0.0, 1.0, 1.0);
        ui_animation_bind_float(n, ptr::null_mut());
        ui_animation_add_keyframe_float(n, 0.0, 0.0, 0);
        ui_animation_set_delay(n, 1.0);
        ui_animation_set_loop(n, true, true);
        ui_animation_set_callback(n, None, ptr::null_mut());
        ui_animation_play(n);
        ui_animation_stop(n);
        ui_animation_pause(n);
        ui_animation_resume(n);
        ui_animation_cancel(n);
        assert!(ui_animate_fade(n.cast(), 0.0, 1.0, 0).is_null());
        ui_transition_screen(n.cast(), n.cast(), 0, 1.0);
    }
}
