//! Unit tests. The tracker is process-global, so every test holds `LOCK`
//! and starts from `fresh()` (shutdown, then init: the C reset).

use core::ffi::c_char;
use core::sync::atomic::Ordering;
use std::sync::{Mutex, MutexGuard};

use super::inspect;
use super::test_stubs::{CLOCK, LOGS, READS, STEP};
use super::*;

static LOCK: Mutex<()> = Mutex::new(());

fn lock() -> MutexGuard<'static, ()> {
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

fn set_clock(start: i64, step: i64) {
    CLOCK.store(start, Ordering::SeqCst);
    STEP.store(step, Ordering::SeqCst);
}

fn reads() -> u64 {
    READS.load(Ordering::SeqCst)
}

fn logs() -> Vec<(String, String)> {
    LOGS.lock()
        .unwrap()
        .iter()
        .map(|(level, cat, f, fmt)| {
            assert_eq!((*level, *cat), (2, 0));
            (f.clone(), fmt.clone())
        })
        .collect()
}

fn fresh() {
    // SAFETY: plain calls; NULL endpoint is allowed.
    unsafe {
        analytics_shutdown();
        analytics_init(core::ptr::null());
    }
    LOGS.lock().unwrap().clear();
    set_clock(1000, 0);
    READS.store(0, Ordering::SeqCst);
}

fn last_event() -> (String, String, i64) {
    let (n, p, t) = inspect::events().pop().expect("an event");
    (
        String::from_utf8(n).unwrap(),
        String::from_utf8(p).unwrap(),
        t,
    )
}

fn cs(s: &str) -> std::ffi::CString {
    std::ffi::CString::new(s).unwrap()
}

#[test]
fn init_defaults_and_reinit_is_noop() {
    let _g = lock();
    fresh();
    // SAFETY: plain calls.
    unsafe {
        let p = analytics_get_performance_metrics();
        assert_eq!((p.current_fps, p.min_fps, p.max_fps), (60.0, 60.0, 60.0));
        assert_eq!(
            (p.memory_usage, p.peak_memory, p.session_start_time),
            (0, 0, 0)
        );
        let e = analytics_get_engagement_metrics();
        assert_eq!(e.current_level, 1);
        assert_eq!(analytics_get_event_count(), 0);
        // A second init keeps the endpoint and logs nothing.
        let ep = cs("https://x");
        assert!(analytics_init(ep.as_ptr()));
    }
    assert_eq!(inspect::endpoint(), b"");
    assert!(logs().is_empty());
}

#[test]
fn endpoint_is_truncated_to_255_bytes() {
    let _g = lock();
    // SAFETY: plain calls.
    unsafe { analytics_shutdown() };
    let long = cs(&"e".repeat(400));
    // SAFETY: valid string.
    unsafe { analytics_init(long.as_ptr()) };
    assert_eq!(inspect::endpoint().len(), 255);
}

#[test]
fn event_buffer_caps_and_truncates() {
    let _g = lock();
    fresh();
    set_clock(5, 1);
    let long_name = cs(&"n".repeat(200));
    let long_params = cs(&"p".repeat(300));
    // SAFETY: valid strings.
    unsafe {
        analytics_track_event(long_name.as_ptr(), long_params.as_ptr());
        let (n, p, t) = last_event();
        assert_eq!((n.len(), p.len(), t), (127, 255, 5));
        analytics_track_event(cs("x").as_ptr(), core::ptr::null());
        assert_eq!(last_event().1, "");
        for i in 0..2000 {
            analytics_track_event(cs(&format!("e{i}")).as_ptr(), core::ptr::null());
        }
        assert_eq!(analytics_get_event_count(), 1024);
        assert_eq!(inspect::events()[0].0, b"e976");
        assert_eq!(reads(), 2002);
        assert!(analytics_upload_events());
        assert_eq!(analytics_get_event_count(), 0);
    }
    assert_eq!(
        logs(),
        vec![(
            "analytics_upload_events".into(),
            "Uploading %u analytics events to %s".into()
        )]
    );
}

#[test]
fn gates_on_enabled_and_initialized() {
    let _g = lock();
    fresh();
    // SAFETY: plain calls.
    unsafe {
        analytics_set_enabled(false);
        analytics_track_quest_completion(cs("q").as_ptr());
        analytics_add_heatmap_point(cs("h").as_ptr(), 1.0, 2.0, 3.0);
        // FPS still updates while disabled, but the low-FPS event is gated.
        analytics_update_fps(10.0);
        assert_eq!(analytics_get_performance_metrics().min_fps, 10.0);
        assert_eq!(analytics_get_event_count(), 0);
        assert_eq!(reads(), 0);
        analytics_set_enabled(true);
        analytics_set_offline_mode(true);
        assert!(!analytics_upload_events());
        analytics_shutdown();
        analytics_update_fps(1.0);
        assert_eq!(analytics_get_performance_metrics().current_fps, 10.0);
        assert!(!analytics_upload_events());
        analytics_process_offline_cache();
    }
    let l = logs();
    assert_eq!(l[0].1, "Analytics %s");
    assert_eq!(l[2].0, "analytics_set_offline_mode");
    assert_eq!(l.last().unwrap().1, "Analytics system shutdown");
    assert_eq!(l.len(), 4);
}

#[test]
fn telemetry_thresholds_and_formatting() {
    let _g = lock();
    fresh();
    // SAFETY: plain calls.
    unsafe {
        analytics_update_fps(29.5);
        assert_eq!(last_event().1, "metric=low_fps,value=29.500000");
        analytics_update_fps(30.0);
        analytics_update_fps(f64::NAN);
        assert_eq!(analytics_get_event_count(), 1);
        let p = analytics_get_performance_metrics();
        assert!(p.current_fps.is_nan());
        assert_eq!((p.min_fps, p.max_fps), (29.5, 60.0));
        analytics_update_memory_usage(1 << 30);
        assert_eq!(analytics_get_event_count(), 1);
        analytics_update_memory_usage((1 << 30) + 1);
        assert_eq!(last_event().1, "metric=high_memory,value=1073741825.000000");
        analytics_update_memory_usage(5);
        let p = analytics_get_performance_metrics();
        assert_eq!((p.memory_usage, p.peak_memory), (5, (1 << 30) + 1));
        analytics_update_gpu_usage(90.0);
        analytics_update_gpu_usage(f64::INFINITY);
        assert_eq!(last_event().1, "metric=high_gpu,value=inf");
        analytics_track_performance_metric(core::ptr::null(), -0.0);
        assert_eq!(last_event().1, "metric=(null),value=-0.000000");
        analytics_track_performance_metric(cs("m").as_ptr(), -f64::NAN);
        assert_eq!(last_event().1, "metric=m,value=-nan");
        analytics_track_performance_metric(cs("m").as_ptr(), 0.0000005);
        assert_eq!(last_event().1, "metric=m,value=0.000000");
    }
}

#[test]
fn engagement_events_and_death_heatmap() {
    let _g = lock();
    fresh();
    set_clock(70, 2);
    // SAFETY: valid strings.
    unsafe {
        analytics_track_quest_completion(cs("q7").as_ptr());
        assert_eq!(last_event().1, "quest_id=q7,total_completed=1");
        analytics_track_item_usage(cs("sword").as_ptr(), u32::MAX);
        analytics_track_item_usage(cs("sword").as_ptr(), 3);
        assert_eq!(last_event().1, "item_id=sword,count=3,total_used=2");
        analytics_track_death(cs("fall").as_ptr(), 1.005, -2.5, 1e10);
        assert_eq!(
            last_event().1,
            "type=fall,position=1.00,-2.50,10000000000.00,total_deaths=1"
        );
        analytics_track_level_up(9);
        assert_eq!(last_event().0, "level_up");
        let e = analytics_get_engagement_metrics();
        assert_eq!(
            (e.quests_completed, e.items_used, e.deaths, e.current_level),
            (1, 2, 1, 9)
        );
        analytics_track_player_action(cs("jump").as_ptr(), core::ptr::null());
        assert_eq!(last_event().1, "action=jump,details=");
        analytics_track_error(cs("io").as_ptr(), cs("bad").as_ptr());
        assert_eq!(last_event().1, "type=io,message=bad");
        analytics_ab_test_init(cs("t").as_ptr(), cs("b").as_ptr());
        assert_eq!(
            last_event(),
            ("ab_test_init".into(), "test=t,variant=b".into(), 86)
        );
        analytics_ab_track_conversion(cs("t").as_ptr(), core::ptr::null());
        assert_eq!(last_event().1, "test=t,variant=(null)");
    }
    let h = inspect::heatmaps();
    assert_eq!(h.len(), 1);
    assert_eq!(h[0].0, b"death_locations");
    assert_eq!(h[0].1, vec![(1.005, -2.5, 1e10, 78)]);
}

#[test]
fn heatmap_caps_and_long_names() {
    let _g = lock();
    fresh();
    let long = cs(&"h".repeat(70));
    // SAFETY: valid strings.
    unsafe {
        analytics_add_heatmap_point(long.as_ptr(), 0.0, 0.0, 0.0);
        analytics_add_heatmap_point(long.as_ptr(), 0.0, 0.0, 0.0);
        assert_eq!(inspect::heatmaps().len(), 2);
        assert_eq!(inspect::heatmaps()[0].0.len(), 63);
        for i in 0..20 {
            analytics_add_heatmap_point(cs(&format!("m{i}")).as_ptr(), 1.0, 1.0, 1.0);
        }
        assert_eq!(inspect::heatmaps().len(), 16);
        // Full: unknown names add nothing and read no clock.
        assert_eq!(reads(), 2 + 14);
        analytics_add_heatmap_point(core::ptr::null(), 0.0, 0.0, 0.0);
        for i in 0..10_005 {
            analytics_add_heatmap_point(cs("m0").as_ptr(), i as f32, 0.0, 0.0);
        }
    }
    let h = inspect::heatmaps();
    let m0 = &h[2].1;
    assert_eq!(m0.len(), 10_000);
    assert_eq!(m0[0].0, 5.0);
}

#[test]
fn sessions() {
    let _g = lock();
    fresh();
    set_clock(100, 10);
    // SAFETY: plain calls.
    unsafe {
        analytics_track_session_end();
        assert_eq!(reads(), 0);
        analytics_track_session_start();
        assert_eq!(last_event(), ("session_start".into(), "".into(), 110));
        let e = analytics_get_engagement_metrics();
        assert_eq!((e.session_start_time, e.session_duration), (100, 20));
        analytics_track_session_end();
        assert_eq!(
            last_event(),
            ("session_end".into(), "duration=30".into(), 140)
        );
        assert_eq!(analytics_get_engagement_metrics().session_duration, 30);
        // Disabled at shutdown: the session is not ended and stays active.
        analytics_track_session_start();
        analytics_set_enabled(false);
        analytics_shutdown();
        let before = reads();
        analytics_update_session_duration();
        assert_eq!(reads(), before + 1);
        // Enabled at shutdown: shutdown ends it.
        analytics_init(core::ptr::null());
        LOGS.lock().unwrap().clear();
        analytics_track_session_start();
        analytics_shutdown();
    }
    let l = logs();
    assert_eq!(
        l,
        vec![
            (
                "analytics_track_session_start".into(),
                "Analytics session started".into()
            ),
            (
                "analytics_track_session_end".into(),
                "Analytics session ended (duration: %ld seconds)".into()
            ),
            (
                "analytics_shutdown".into(),
                "Analytics system shutdown".into()
            ),
        ]
    );
}

#[test]
fn ab_get_variant_copies_like_strncpy() {
    let _g = lock();
    for size in [1usize, 2, 7, 8, 9, 12] {
        let mut buf = [b'#' as c_char; 16];
        // SAFETY: `size <= 16`.
        assert!(unsafe { analytics_ab_get_variant(core::ptr::null(), buf.as_mut_ptr(), size) });
        let got: Vec<u8> = buf.iter().map(|&b| b as u8).collect();
        let mut want = [b'#'; 16];
        for (i, w) in want.iter_mut().enumerate().take(size - 1) {
            *w = b"control".get(i).copied().unwrap_or(0);
        }
        assert_eq!(got, want, "size {size}");
    }
    // SAFETY: NULL and 0 are handled without writing.
    unsafe {
        assert!(analytics_ab_get_variant(
            core::ptr::null(),
            core::ptr::null_mut(),
            8
        ));
        let mut b = [1 as c_char; 1];
        assert!(analytics_ab_get_variant(
            core::ptr::null(),
            b.as_mut_ptr(),
            0
        ));
        assert_eq!(b[0], 1);
    }
}
