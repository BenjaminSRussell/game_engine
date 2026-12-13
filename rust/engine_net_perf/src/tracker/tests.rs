//! Ported from `tests/server_performance_tracker_test.c`, plus layout, report
//! and CSV checks.

use super::*;
use crate::test_stubs::{logs, serial, set_now};
use core::ffi::CStr;
use core::mem::MaybeUninit;
use core::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;

static WARNINGS: AtomicU32 = AtomicU32::new(0);
static CRITICALS: AtomicU32 = AtomicU32::new(0);
static RECOVERIES: AtomicU32 = AtomicU32::new(0);
static LAST_RECOVERY: Mutex<String> = Mutex::new(String::new());

unsafe extern "C" fn on_warning(_alert: *const PerformanceAlert) {
    WARNINGS.fetch_add(1, Ordering::Relaxed);
}

unsafe extern "C" fn on_critical(_alert: *const PerformanceAlert) {
    CRITICALS.fetch_add(1, Ordering::Relaxed);
}

unsafe extern "C" fn on_recovery(name: *const c_char) {
    RECOVERIES.fetch_add(1, Ordering::Relaxed);
    // SAFETY: the tracker passes a static C string.
    let name = unsafe { CStr::from_ptr(name) }
        .to_string_lossy()
        .into_owned();
    *LAST_RECOVERY.lock().unwrap() = name;
}

fn reset_callbacks() {
    WARNINGS.store(0, Ordering::Relaxed);
    CRITICALS.store(0, Ordering::Relaxed);
    RECOVERIES.store(0, Ordering::Relaxed);
    LAST_RECOVERY.lock().unwrap().clear();
}

fn sample_with(cpu: f32, memory: f32, latency: f32, tick_ms: f32) -> ServerPerformanceMetrics {
    ServerPerformanceMetrics {
        cpu_usage_percent: cpu,
        memory_usage_percent: memory,
        network_latency_ms: latency,
        tick_time_ms: tick_ms,
        tick_rate: if tick_ms > 0.0 { 1000.0 / tick_ms } else { 0.0 },
        active_connections: 4,
        max_connections: 32,
        ..ServerPerformanceMetrics::default()
    }
}

#[track_caller]
fn expect_float(got: f32, expected: f32) {
    assert!(
        (got - expected).abs() <= 0.02,
        "got {got} expected {expected}"
    );
}

/// A tracker in fresh (uninitialised) memory, initialised.
fn new_tracker(history: u32, alerts: u32) -> Box<ServerPerformanceTracker> {
    let mut slot = Box::new(MaybeUninit::<ServerPerformanceTracker>::uninit());
    // SAFETY: init writes the whole tracker before reading it.
    assert!(unsafe { server_perf_tracker_init(slot.as_mut_ptr(), history, alerts) });
    // SAFETY: initialised above.
    unsafe { Box::from_raw(Box::into_raw(slot).cast()) }
}

#[test]
fn layout_matches_the_c_header() {
    // x86-64 and aarch64 (LP64 and LLP64 alike): the sizes gcc and clang
    // give the header's structs.
    assert_eq!(size_of::<ServerPerformanceMetrics>(), 112);
    assert_eq!(size_of::<PerformanceThresholds>(), 32);
    assert_eq!(size_of::<PerformanceHistory>(), 24);
    assert_eq!(size_of::<PerformanceAlert>(), 288);
    assert_eq!(
        core::mem::offset_of!(ServerPerformanceTracker, history),
        112
    );
    assert_eq!(core::mem::offset_of!(ServerPerformanceTracker, alerts), 168);
    assert_eq!(
        core::mem::offset_of!(ServerPerformanceTracker, on_warning),
        208
    );
    assert_eq!(
        core::mem::offset_of!(ServerPerformanceTracker, submitted_metrics),
        248
    );
    assert_eq!(size_of::<ServerPerformanceTracker>(), 376);
}

#[test]
fn init_and_defaults() {
    let _g = serial();
    let errors = logs(4);
    // SAFETY: NULL is allowed.
    assert!(!unsafe { server_perf_tracker_init(ptr::null_mut(), 4, 4) });
    let mut slot = MaybeUninit::<ServerPerformanceTracker>::uninit();
    // SAFETY: invalid sizes are rejected before the tracker is touched.
    assert!(!unsafe { server_perf_tracker_init(slot.as_mut_ptr(), 0, 4) });
    // SAFETY: as above.
    assert!(!unsafe { server_perf_tracker_init(slot.as_mut_ptr(), 4, 0) });
    assert_eq!(logs(4), errors + 3);

    let mut t = new_tracker(4, 4);
    assert!(!t.is_tracking);
    assert_eq!(t.update_interval_ms, 1000);
    assert!(t.history.is_circular);

    let d = server_perf_get_default_thresholds();
    expect_float(d.cpu_warning_threshold, 70.0);
    expect_float(d.cpu_critical_threshold, 85.0);
    expect_float(d.memory_warning_threshold, 75.0);
    expect_float(d.latency_warning_threshold, 50.0);
    expect_float(d.tick_time_warning_threshold, 25.0);
    expect_float(t.thresholds.tick_time_critical_threshold, 33.34);

    let p: *mut ServerPerformanceTracker = &raw mut *t;
    // SAFETY: a valid tracker; shutdown twice and NULL are allowed.
    unsafe {
        server_perf_tracker_shutdown(p);
        server_perf_tracker_shutdown(p);
        server_perf_tracker_shutdown(ptr::null_mut());
    }
    assert!(t.history.metrics.is_null() && t.alerts.is_null());
}

#[test]
fn submitted_sample_load_alerts_and_recovery() {
    let _g = serial();
    reset_callbacks();
    set_now(1000);
    let mut t = new_tracker(3, 8);
    let p: *mut ServerPerformanceTracker = &raw mut *t;
    // SAFETY: `p` is a valid tracker throughout.
    unsafe {
        server_perf_set_callbacks(p, Some(on_warning), Some(on_critical), Some(on_recovery));
        server_perf_set_update_interval(p, 0);
        assert!(server_perf_tracker_start(p));

        let sample = sample_with(10.0, 20.0, 5.0, 8.335);
        server_perf_submit_metrics(p, &sample);
        server_perf_tracker_update(p);
        let current = &*server_perf_get_current_metrics(p);
        assert!(server_perf_is_healthy(p));
        // 10*0.4 + 20*0.3 + (8.335/16.67*100)*0.3 = 4 + 6 + 15.
        expect_float(current.server_load_percentage, 25.0);
        assert_eq!(current.timestamp_ms, 1000);
        assert_eq!(server_perf_get_active_alert_count(p), 0);
        assert_eq!(t.history.count, 1);

        // Stopped trackers ignore updates.
        server_perf_tracker_stop(p);
        let warning = sample_with(75.0, 20.0, 5.0, 8.0);
        server_perf_submit_metrics(p, &warning);
        server_perf_tracker_update(p);
        assert_eq!(t.history.count, 1);

        assert!(server_perf_tracker_start(p));
        set_now(1100);
        server_perf_tracker_update(p);
        assert!(!server_perf_is_healthy(p));
        assert_eq!(WARNINGS.load(Ordering::Relaxed), 1);
        assert_eq!(t.current_metrics.performance_warnings, 1);
        assert_eq!(server_perf_get_worst_alert_level(p), ALERT_WARNING);

        // Every metric critical.
        let critical = sample_with(90.0, 95.0, 150.0, 40.0);
        server_perf_submit_metrics(p, &critical);
        set_now(1200);
        server_perf_tracker_update(p);
        assert_eq!(CRITICALS.load(Ordering::Relaxed), 4);
        assert_eq!(server_perf_get_active_alert_count(p), 5);
        assert_eq!(server_perf_get_worst_alert_level(p), ALERT_CRITICAL);

        let mut count = 0;
        let alerts = server_perf_get_alerts(p, &mut count);
        assert_eq!(count, 5);
        let last = &*alerts.add(4);
        assert_eq!(CStr::from_ptr(last.metric_name), c"Tick Time");
        assert_eq!(
            CStr::from_ptr(last.message.as_ptr()),
            c"Critical performance threshold exceeded"
        );
        assert_eq!(last.timestamp_ms, 1200);
        expect_float(last.current_value, 40.0);
        expect_float(last.threshold_value, 33.34);
        assert!(server_perf_get_alerts(p, ptr::null_mut()).is_null());

        // Recovery: all four metrics report it once.
        let healthy = sample_with(10.0, 10.0, 1.0, 10.0);
        server_perf_submit_metrics(p, &healthy);
        set_now(1300);
        server_perf_tracker_update(p);
        assert!(server_perf_is_healthy(p));
        assert_eq!(RECOVERIES.load(Ordering::Relaxed), 4);
        assert_eq!(*LAST_RECOVERY.lock().unwrap(), "Tick Time");
        set_now(1400);
        server_perf_tracker_update(p);
        assert_eq!(RECOVERIES.load(Ordering::Relaxed), 4);

        // History: capacity 3, newest first.
        assert_eq!(t.history.count, 3);
        let newest = &*server_perf_get_metrics_at_time(p, 0);
        let older = &*server_perf_get_metrics_at_time(p, 2);
        assert_eq!(newest.timestamp_ms, 1400);
        assert_eq!(older.timestamp_ms, 1200);
        assert!(server_perf_get_metrics_at_time(p, 3).is_null());

        expect_float(server_perf_get_average_cpu_usage(p, 2), 10.0);
        expect_float(server_perf_get_average_memory_usage(p, 2), 10.0);
        expect_float(server_perf_get_average_latency(p, 2), 1.0);
        assert!(server_perf_get_average_metrics(p, 0).is_null());
        let avg = server_perf_get_average_metrics(p, 99);
        expect_float((*avg).cpu_usage_percent, (90.0 + 10.0 + 10.0) / 3.0);
        libc::free(avg.cast_mut().cast());

        server_perf_clear_alerts(p);
        assert_eq!(server_perf_get_active_alert_count(p), 0);
        assert_eq!(server_perf_get_worst_alert_level(p), ALERT_NONE);

        // Tight thresholds make the healthy sample critical.
        let mut tight = server_perf_get_default_thresholds();
        tight.cpu_warning_threshold = 1.0;
        tight.cpu_critical_threshold = 2.0;
        server_perf_set_thresholds(p, &tight);
        set_now(1500);
        server_perf_tracker_update(p);
        assert!(!server_perf_is_healthy(p));
        assert!(CRITICALS.load(Ordering::Relaxed) >= 5);

        server_perf_tracker_shutdown(p);
    }
}

#[test]
fn platform_sample_uses_thresholds_and_load() {
    let _g = serial();
    set_now(1000);
    let mut t = new_tracker(4, 4);
    let p: *mut ServerPerformanceTracker = &raw mut *t;
    // SAFETY: `p` is a valid tracker throughout.
    unsafe {
        server_perf_set_update_interval(p, 1000);
        assert!(server_perf_tracker_start(p));
        server_perf_tracker_update(p);
        assert_eq!(t.history.count, 0, "first update ignored the interval");
        set_now(2000);
        server_perf_tracker_update(p);

        let current = &*server_perf_get_current_metrics(p);
        assert!(current.tick_time_ms >= 1.0);
        assert_eq!(current.active_connections, 10);
        assert_eq!(current.max_connections, 100);
        let tick_percent = (current.tick_time_ms / 16.67) * 100.0;
        let expected = current.cpu_usage_percent * 0.4
            + current.memory_usage_percent * 0.3
            + tick_percent * 0.3;
        assert_eq!(current.server_load_percentage.to_bits(), expected.to_bits());

        let mut th = server_perf_get_default_thresholds();
        th.cpu_warning_threshold = 1000.0;
        th.cpu_critical_threshold = 2000.0;
        th.memory_warning_threshold = 1000.0;
        th.memory_critical_threshold = 2000.0;
        th.latency_warning_threshold = 1000.0;
        th.latency_critical_threshold = 2000.0;
        th.tick_time_warning_threshold = 1.0;
        th.tick_time_critical_threshold = 2.0;
        server_perf_set_thresholds(p, &th);
        set_now(4000);
        server_perf_tracker_update(p);
        assert!(!server_perf_is_healthy(p));

        th.tick_time_warning_threshold = 1000.0;
        th.tick_time_critical_threshold = 2000.0;
        server_perf_set_thresholds(p, &th);
        set_now(6000);
        server_perf_tracker_update(p);
        assert!(server_perf_is_healthy(p));

        server_perf_submit_metrics(p, ptr::null());
        server_perf_tracker_shutdown(p);
    }
}

#[test]
fn platform_functions_reject_null_and_report_per_platform() {
    let _g = serial();
    let (mut u, mut a, mut c) = (1.0_f32, 1_u32, 1_u32);
    // SAFETY: NULL pointers are rejected.
    unsafe {
        assert!(!platform_get_cpu_usage(ptr::null_mut(), &mut a, &mut c));
        assert!(!platform_get_memory_usage(
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut()
        ));
        assert!(!platform_get_network_stats(
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut()
        ));
        assert!(!platform_get_process_time(ptr::null_mut(), ptr::null_mut()));
    }
    let warns = logs(3);
    // SAFETY: valid pointers.
    let ok = unsafe { platform_get_cpu_usage(&mut u, &mut a, &mut c) };
    if cfg!(any(target_vendor = "apple", windows)) {
        assert!(ok);
        assert!(a >= 1 && a == c);
    } else {
        assert!(!ok);
        assert_eq!((u, a, c), (0.0, 0, 0));
        assert_eq!(logs(3), warns + 1);
    }
    let (mut total, mut used, mut avail) = (1_u64, 1_u64, 1_u64);
    // SAFETY: valid pointers.
    let ok = unsafe { platform_get_memory_usage(&mut total, &mut used, &mut avail) };
    assert_eq!(ok, cfg!(target_vendor = "apple"));
    if ok {
        assert!(total > 0 && used <= total && avail == total - used);
    }
    let (mut ut, mut st) = (5.0_f32, 5.0_f32);
    // SAFETY: valid pointers.
    assert!(unsafe { platform_get_process_time(&mut ut, &mut st) });
    assert_eq!((ut, st), (0.0, 0.0));
}

#[test]
fn history_wraps_at_a_capacity_that_is_not_a_power_of_two_and_csv() {
    let _g = serial();
    reset_callbacks();
    set_now(10_000);
    let mut t = new_tracker(5, 2);
    let p: *mut ServerPerformanceTracker = &raw mut *t;
    // SAFETY: `p` is a valid tracker throughout.
    unsafe {
        server_perf_set_update_interval(p, 0);
        server_perf_set_callbacks(p, Some(on_warning), Some(on_critical), None);
        assert!(server_perf_tracker_start(p));

        let hot = sample_with(95.0, 96.0, 1.0, 10.0);
        server_perf_submit_metrics(p, &hot);
        server_perf_tracker_update(p);
        set_now(10_005);
        server_perf_tracker_update(p);
        assert_eq!(
            server_perf_get_active_alert_count(p),
            2,
            "buffer stops at capacity"
        );
        assert_eq!(CRITICALS.load(Ordering::Relaxed), 2);

        server_perf_clear_alerts(p);
        let mut now = 10_005;
        for i in 1..=8_u8 {
            let s = sample_with(f32::from(i), 5.0, 1.0, 10.0);
            server_perf_submit_metrics(p, &s);
            now += 5;
            set_now(now);
            server_perf_tracker_update(p);
        }
        assert_eq!(t.history.count, 5);
        assert_eq!(
            (*server_perf_get_metrics_at_time(p, 0)).cpu_usage_percent,
            8.0
        );
        assert_eq!(
            (*server_perf_get_metrics_at_time(p, 4)).cpu_usage_percent,
            4.0
        );
        expect_float(server_perf_get_average_cpu_usage(p, 5), 6.0);

        let csv = csv_text(&t, "\n");
        let lines: Vec<&str> = csv.lines().collect();
        assert_eq!(lines.len(), 6);
        assert!(lines[0].starts_with("timestamp_ms,cpu_usage_percent,"));
        assert!(lines[0].ends_with(",is_healthy"));
        assert_eq!(lines[1], "10045,8.00,5.00,1.00,10.00,22.70,4,0,0,0,0,true");

        let dir = std::env::temp_dir().join(format!("engine_net_perf_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("perf.csv");
        let c_path = std::ffi::CString::new(path.to_str().unwrap()).unwrap();
        let infos = logs(2);
        server_perf_export_to_csv(p, c_path.as_ptr());
        assert_eq!(logs(2), infos + 1);
        let written = std::fs::read_to_string(&path).unwrap();
        let eol = if cfg!(windows) { "\r\n" } else { "\n" };
        assert_eq!(written, csv_text(&t, eol));
        std::fs::remove_dir_all(&dir).unwrap();

        // An unopenable file logs an error and writes nothing.
        let errors = logs(4);
        server_perf_export_to_csv(p, c"".as_ptr());
        let bad =
            std::ffi::CString::new(dir.join("missing").join("x.csv").to_str().unwrap()).unwrap();
        server_perf_export_to_csv(p, bad.as_ptr());
        assert_eq!(logs(4), errors + 2);
        server_perf_export_to_csv(ptr::null(), c_path.as_ptr());
        server_perf_export_to_csv(p, ptr::null());

        server_perf_tracker_shutdown(p);
    }
}

#[test]
fn reports_match_the_c_printf_text() {
    let _g = serial();
    assert_eq!(metrics_report(None), "Metrics is NULL\n");
    assert_eq!(summary_report(None), "Tracker is NULL\n");

    let mut m = sample_with(12.345, 50.0, 3.0, 16.67);
    m.used_memory_mb = 512;
    m.total_memory_mb = 2048;
    m.cpu_cores_active = 4;
    m.cpu_cores_available = 8;
    m.server_load_percentage = 39.938;
    m.timestamp_ms = 123_456;
    m.entities_processed_per_tick = 100;
    m.network_events_processed_per_tick = 50;
    assert_eq!(
        metrics_report(Some(&m)),
        "=== SERVER PERFORMANCE METRICS ===\n\
         CPU Usage: 12.35% (4/8 cores)\n\
         Memory: 512 MB used / 2048 MB total (50.00%)\n\
         Network: 3.00 ms latency, 0/0 pps, 0/0 Bps\n\
         Server: 60.0 FPS (16.67 ms tick), 100 entities, 50 events\n\
         Connections: 4/32 active\n\
         Server Load: 39.94%\n\
         Health: UNHEALTHY\n\
         Timestamp: 123456 ms\n\
         ===============================\n"
    );
    m.tick_time_ms = 0.0;
    assert!(metrics_report(Some(&m)).contains("Server: inf FPS (0.00 ms tick)"));

    set_now(500);
    let mut t = new_tracker(2, 2);
    assert_eq!(
        summary_report(Some(&t)),
        "=== SERVER PERFORMANCE SUMMARY ===\n\
         Status: STOPPED\n\
         History: 0/2 samples\n\
         Alerts: 0/2 active\n\
         Worst Alert: NONE\n\
         ========================\n"
    );
    let p: *mut ServerPerformanceTracker = &raw mut *t;
    // SAFETY: `p` is a valid tracker.
    unsafe {
        server_perf_set_update_interval(p, 0);
        server_perf_tracker_start(p);
        let s = sample_with(80.0, 10.0, 2.0, 10.0);
        server_perf_submit_metrics(p, &s);
        server_perf_tracker_update(p);
    }
    assert_eq!(
        summary_report(Some(&t)),
        "=== SERVER PERFORMANCE SUMMARY ===\n\
         Status: TRACKING\n\
         History: 1/2 samples\n\
         Alerts: 1/2 active\n\
         Worst Alert: WARNING\n\
         Average CPU: 80.00% (last 1 samples)\n\
         Average Memory: 10.00% (last 1 samples)\n\
         Average Latency: 2.00 ms (last 1 samples)\n\
         ========================\n"
    );
    // SAFETY: `p` is a valid tracker.
    unsafe { server_perf_tracker_shutdown(p) };
}
