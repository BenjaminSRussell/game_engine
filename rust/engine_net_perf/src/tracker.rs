//! `src/engine/network/server_performance_tracker.c`, ported to Rust.
//!
//! The tracker lives in caller-owned memory (`ServerPerformanceTracker` from
//! `network/server_performance_tracker.h`), so every type here is `#[repr(C)]`
//! with the C field order. The history ring, the alert buffer and the
//! averaged sample are allocated with the C allocator, because C callers free
//! the averaged sample with `free()`.
//!
//! The C operation order is kept everywhere (load, health, averages), so every
//! float comes out bit for bit the same.

use core::ffi::{CStr, c_char, c_void};
use core::ptr;
use std::io::Write as _;

use crate::c::{clog, get_current_time_ms};
use crate::cfmt::fixed32;

/// `AlertLevel`: a C enum, so 4 bytes; gcc and clang give an enum without
/// negative values an unsigned underlying type.
pub type AlertLevel = u32;
/// `ALERT_NONE`.
pub const ALERT_NONE: AlertLevel = 0;
/// `ALERT_WARNING`.
pub const ALERT_WARNING: AlertLevel = 1;
/// `ALERT_CRITICAL`.
pub const ALERT_CRITICAL: AlertLevel = 2;

/// `ServerPerformanceMetrics`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[allow(missing_docs, reason = "fields mirror the C header one for one")]
pub struct ServerPerformanceMetrics {
    pub cpu_usage_percent: f32,
    pub cpu_cores_available: u32,
    pub cpu_cores_active: u32,
    pub total_memory_mb: u64,
    pub used_memory_mb: u64,
    pub available_memory_mb: u64,
    pub memory_usage_percent: f32,
    pub network_latency_ms: f32,
    pub packets_sent_per_second: u32,
    pub packets_received_per_second: u32,
    pub bytes_sent_per_second: u32,
    pub bytes_received_per_second: u32,
    pub active_connections: u32,
    pub max_connections: u32,
    pub tick_rate: f32,
    pub tick_time_ms: f32,
    pub entities_processed_per_tick: u32,
    pub network_events_processed_per_tick: u32,
    pub server_load_percentage: f32,
    pub is_performance_healthy: bool,
    pub performance_warnings: u32,
    pub timestamp_ms: u64,
}

/// `PerformanceThresholds`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[allow(missing_docs, reason = "fields mirror the C header one for one")]
pub struct PerformanceThresholds {
    pub cpu_warning_threshold: f32,
    pub cpu_critical_threshold: f32,
    pub memory_warning_threshold: f32,
    pub memory_critical_threshold: f32,
    pub latency_warning_threshold: f32,
    pub latency_critical_threshold: f32,
    pub tick_time_warning_threshold: f32,
    pub tick_time_critical_threshold: f32,
}

/// `PerformanceHistory`: a ring of `capacity` samples.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
#[allow(missing_docs, reason = "fields mirror the C header one for one")]
pub struct PerformanceHistory {
    pub metrics: *mut ServerPerformanceMetrics,
    pub capacity: u32,
    pub count: u32,
    pub current_index: u32,
    pub is_circular: bool,
}

/// `PerformanceAlert`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
#[allow(missing_docs, reason = "fields mirror the C header one for one")]
pub struct PerformanceAlert {
    pub level: AlertLevel,
    pub message: [c_char; 256],
    pub timestamp_ms: u64,
    pub metric_name: *const c_char,
    pub current_value: f32,
    pub threshold_value: f32,
}

/// `void (*)(const PerformanceAlert *)`.
pub type AlertCallback = Option<unsafe extern "C" fn(*const PerformanceAlert)>;
/// `void (*)(const char *)`.
pub type RecoveryCallback = Option<unsafe extern "C" fn(*const c_char)>;

/// `ServerPerformanceTracker`.
#[repr(C)]
#[derive(Debug)]
#[allow(missing_docs, reason = "fields mirror the C header one for one")]
pub struct ServerPerformanceTracker {
    pub current_metrics: ServerPerformanceMetrics,
    pub history: PerformanceHistory,
    pub thresholds: PerformanceThresholds,
    pub alerts: *mut PerformanceAlert,
    pub alert_capacity: u32,
    pub alert_count: u32,
    pub is_tracking: bool,
    pub last_update_time_ms: u64,
    pub update_interval_ms: u32,
    pub on_warning: AlertCallback,
    pub on_critical: AlertCallback,
    pub on_recovery: RecoveryCallback,
    pub user_data: *mut c_void,
    pub use_submitted_metrics: bool,
    pub submitted_metrics: ServerPerformanceMetrics,
    pub last_cpu_level: AlertLevel,
    pub last_memory_level: AlertLevel,
    pub last_latency_level: AlertLevel,
    pub last_tick_level: AlertLevel,
}

/// The tracker with every byte zero, as `memset(tracker, 0, ...)` leaves it.
fn zeroed_tracker() -> ServerPerformanceTracker {
    ServerPerformanceTracker {
        current_metrics: ServerPerformanceMetrics::default(),
        history: PerformanceHistory {
            metrics: ptr::null_mut(),
            capacity: 0,
            count: 0,
            current_index: 0,
            is_circular: false,
        },
        thresholds: PerformanceThresholds::default(),
        alerts: ptr::null_mut(),
        alert_capacity: 0,
        alert_count: 0,
        is_tracking: false,
        last_update_time_ms: 0,
        update_interval_ms: 0,
        on_warning: None,
        on_critical: None,
        on_recovery: None,
        user_data: ptr::null_mut(),
        use_submitted_metrics: false,
        submitted_metrics: ServerPerformanceMetrics::default(),
        last_cpu_level: ALERT_NONE,
        last_memory_level: ALERT_NONE,
        last_latency_level: ALERT_NONE,
        last_tick_level: ALERT_NONE,
    }
}

// MARK: - Platform-specific implementations

#[cfg(target_vendor = "apple")]
#[allow(deprecated, reason = "libc's mach bindings point at the mach2 crate")]
mod apple {
    /// `HOST_VM_INFO64_COUNT` from `<mach/vm_statistics.h>`: the number of
    /// `integer_t`s in `vm_statistics64_data_t`. It differs by architecture:
    /// 38 on x86_64 (checked on the 2017 iMac) and 62 on arm64 (CI macOS runner,
    /// where the C side passes 62).
    #[cfg(target_arch = "aarch64")]
    const HOST_VM_INFO64_COUNT: libc::mach_msg_type_number_t = 62;
    #[cfg(not(target_arch = "aarch64"))]
    const HOST_VM_INFO64_COUNT: libc::mach_msg_type_number_t = 38;

    use core::ffi::c_void;
    use core::ptr;

    unsafe extern "C" {
        /// `<mach/mach_host.h>`; not in libc.
        fn host_page_size(
            host: libc::host_t,
            out_page_size: *mut libc::vm_size_t,
        ) -> libc::kern_return_t;
    }

    /// `hw.ncpu`, then `host_processor_info` succeeding: the C code then
    /// reports a fixed 50% load.
    pub(super) fn cpu(usage: &mut f32, available: &mut u32, active: &mut u32) {
        let mut num_cpus: libc::natural_t = 0;
        let mut len = size_of::<libc::natural_t>();
        // SAFETY: valid name, output buffer and length.
        let rc = unsafe {
            libc::sysctlbyname(
                c"hw.ncpu".as_ptr(),
                ptr::from_mut(&mut num_cpus).cast::<c_void>(),
                &mut len,
                ptr::null_mut(),
                0,
            )
        };
        if rc == 0 {
            *available = num_cpus;
            *active = num_cpus;
        }

        let mut cpu_info: libc::processor_info_array_t = ptr::null_mut();
        let mut msg_count: libc::mach_msg_type_number_t = 0;
        let mut processor_count: libc::natural_t = 0;
        // SAFETY: valid output pointers; the returned array is released
        // below.
        let rc = unsafe {
            libc::host_processor_info(
                libc::mach_host_self(),
                libc::PROCESSOR_CPU_LOAD_INFO,
                &mut processor_count,
                &mut cpu_info,
                &mut msg_count,
            )
        };
        if rc == libc::KERN_SUCCESS {
            // SAFETY: the kernel allocated `msg_count` integers at
            // `cpu_info` in this task.
            unsafe {
                libc::vm_deallocate(
                    libc::mach_task_self(),
                    cpu_info as libc::vm_address_t,
                    msg_count as libc::vm_size_t * size_of::<libc::integer_t>(),
                );
            }
            *usage = 50.0; // the C code's "Mock for now"
        }
    }

    /// `host_statistics64(HOST_VM_INFO64)`: total = free + active + inactive
    /// + wired pages, used = active + wired.
    pub(super) fn memory(total_mb: &mut u64, used_mb: &mut u64, available_mb: &mut u64) {
        // SAFETY: all-zero is a valid `vm_statistics64`.
        let mut stats: libc::vm_statistics64 = unsafe { core::mem::zeroed() };
        // The C code passes the SDK macro. libc computes its own, larger value from
        // its struct layout (104), so the count is fixed per architecture here.
        let mut count: libc::mach_msg_type_number_t = HOST_VM_INFO64_COUNT;
        // SAFETY: `stats` holds `count` integers.
        let rc = unsafe {
            libc::host_statistics64(
                libc::mach_host_self(),
                libc::HOST_VM_INFO64,
                ptr::from_mut(&mut stats).cast(),
                &mut count,
            )
        };
        if rc != libc::KERN_SUCCESS {
            return;
        }
        let free_count = u64::from(stats.free_count);
        let active_count = u64::from(stats.active_count);
        let inactive_count = u64::from(stats.inactive_count);
        let wire_count = u64::from(stats.wire_count);

        // The C code starts from 16 KiB and overwrites it with the host's
        // page size.
        let mut v_page_size: libc::vm_size_t = 16384;
        // SAFETY: valid output pointer.
        unsafe { host_page_size(libc::mach_host_self(), &mut v_page_size) };
        let page_size = v_page_size as u64;

        let total_pages = free_count + active_count + inactive_count + wire_count;
        *total_mb = (total_pages * page_size) / (1024 * 1024);
        *used_mb = ((active_count + wire_count) * page_size) / (1024 * 1024);
        *available_mb = total_mb.wrapping_sub(*used_mb);
    }
}

/// `platform_get_cpu_usage`: macOS reads the core count (and reports 50%
/// load), Windows the processor count; elsewhere it logs a warning and fails.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn platform_get_cpu_usage(
    usage_percent: *mut f32,
    cores_available: *mut u32,
    cores_active: *mut u32,
) -> bool {
    // SAFETY: the caller passes valid pointers or NULL.
    let (Some(usage), Some(available), Some(active)) = (
        unsafe { usage_percent.as_mut() },
        unsafe { cores_available.as_mut() },
        unsafe { cores_active.as_mut() },
    ) else {
        return false;
    };
    *usage = 0.0;
    *available = 0;
    *active = 0;

    #[cfg(target_vendor = "apple")]
    {
        apple::cpu(usage, available, active);
    }
    #[cfg(windows)]
    {
        // std reads `GetSystemInfo().dwNumberOfProcessors` on Windows, which
        // is what the C code reports.
        let n = std::thread::available_parallelism().map_or(1, core::num::NonZero::get);
        *available = u32::try_from(n).unwrap_or(u32::MAX);
        *active = *available;
        *usage = 0.0; // the C code's "Placeholder"
    }
    #[cfg(not(any(target_vendor = "apple", windows)))]
    {
        clog!(
            WARN,
            c"CPU usage monitoring not implemented for this platform"
        );
        return false;
    }

    #[allow(unreachable_code, reason = "the fallback branch returns early")]
    true
}

/// `platform_get_memory_usage`: implemented on macOS only; elsewhere it logs
/// a warning and fails.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn platform_get_memory_usage(
    total_mb: *mut u64,
    used_mb: *mut u64,
    available_mb: *mut u64,
) -> bool {
    // SAFETY: the caller passes valid pointers or NULL.
    let (Some(total), Some(used), Some(available)) = (
        unsafe { total_mb.as_mut() },
        unsafe { used_mb.as_mut() },
        unsafe { available_mb.as_mut() },
    ) else {
        return false;
    };
    *total = 0;
    *used = 0;
    *available = 0;

    #[cfg(target_vendor = "apple")]
    {
        apple::memory(total, used, available);
    }
    #[cfg(not(target_vendor = "apple"))]
    {
        clog!(
            WARN,
            c"Memory usage monitoring not implemented for this platform"
        );
        return false;
    }

    #[allow(unreachable_code, reason = "the fallback branch returns early")]
    true
}

/// `platform_get_network_stats`: a stub that reports zeros.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn platform_get_network_stats(
    packets_sent: *mut u32,
    packets_received: *mut u32,
    bytes_sent: *mut u32,
    bytes_received: *mut u32,
    latency_ms: *mut f32,
) -> bool {
    if packets_sent.is_null()
        || packets_received.is_null()
        || bytes_sent.is_null()
        || bytes_received.is_null()
        || latency_ms.is_null()
    {
        return false;
    }
    // SAFETY: checked non-NULL; the caller passes valid pointers.
    unsafe {
        *packets_sent = 0;
        *packets_received = 0;
        *bytes_sent = 0;
        *bytes_received = 0;
        *latency_ms = 0.0;
    }
    true
}

/// `platform_get_process_time`: a stub that reports zeros.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn platform_get_process_time(
    user_time_ms: *mut f32,
    system_time_ms: *mut f32,
) -> bool {
    if user_time_ms.is_null() || system_time_ms.is_null() {
        return false;
    }
    // SAFETY: checked non-NULL; the caller passes valid pointers.
    unsafe {
        *user_time_ms = 0.0;
        *system_time_ms = 0.0;
    }
    true
}

// MARK: - Helper Functions

/// `create_alert`: appends an alert if there is room, then calls the
/// warning or critical callback with it.
///
/// # Safety
/// `tracker` points to a valid tracker.
unsafe fn create_alert(
    tracker: *mut ServerPerformanceTracker,
    level: AlertLevel,
    message: &CStr,
    metric_name: &'static CStr,
    current_value: f32,
    threshold_value: f32,
) {
    let (alert, callback) = {
        // SAFETY: the caller passes a valid tracker.
        let t = unsafe { &mut *tracker };
        if t.alert_count >= t.alert_capacity {
            return; // Alert buffer full
        }
        // SAFETY: `alerts` holds `alert_capacity` alerts.
        let alert = unsafe { t.alerts.add(t.alert_count as usize) };
        t.alert_count += 1;

        // strncpy(message, 255) pads with NULs; byte 255 is always NUL.
        let mut text = [0 as c_char; 256];
        for (dst, &src) in text.iter_mut().take(255).zip(message.to_bytes()) {
            *dst = src as c_char;
        }
        // SAFETY: `alert` is in bounds (checked above).
        unsafe {
            alert.write(PerformanceAlert {
                level,
                message: text,
                // SAFETY: the engine clock takes no arguments.
                timestamp_ms: get_current_time_ms(),
                metric_name: metric_name.as_ptr(),
                current_value,
                threshold_value,
            });
        }
        let callback = match level {
            ALERT_WARNING => t.on_warning,
            ALERT_CRITICAL => t.on_critical,
            _ => None,
        };
        (alert.cast_const(), callback)
    };
    if let Some(cb) = callback {
        // SAFETY: a callback the caller registered, given an alert inside
        // the tracker's buffer.
        unsafe { cb(alert) };
    }
}

/// Which `last_*_level` a check updates, and where its value and thresholds
/// live. The C code reads them through the tracker at each check, so a
/// callback that changes them affects the later checks.
#[derive(Clone, Copy)]
enum Metric {
    Cpu,
    Memory,
    Latency,
    Tick,
}

impl Metric {
    const fn name(self) -> &'static CStr {
        match self {
            Self::Cpu => c"CPU Usage",
            Self::Memory => c"Memory Usage",
            Self::Latency => c"Network Latency",
            Self::Tick => c"Tick Time",
        }
    }

    /// (current value, warning threshold, critical threshold).
    const fn read(self, t: &ServerPerformanceTracker) -> (f32, f32, f32) {
        let m = &t.current_metrics;
        let th = &t.thresholds;
        match self {
            Self::Cpu => (
                m.cpu_usage_percent,
                th.cpu_warning_threshold,
                th.cpu_critical_threshold,
            ),
            Self::Memory => (
                m.memory_usage_percent,
                th.memory_warning_threshold,
                th.memory_critical_threshold,
            ),
            Self::Latency => (
                m.network_latency_ms,
                th.latency_warning_threshold,
                th.latency_critical_threshold,
            ),
            Self::Tick => (
                m.tick_time_ms,
                th.tick_time_warning_threshold,
                th.tick_time_critical_threshold,
            ),
        }
    }

    const fn previous(self, t: &mut ServerPerformanceTracker) -> &mut AlertLevel {
        match self {
            Self::Cpu => &mut t.last_cpu_level,
            Self::Memory => &mut t.last_memory_level,
            Self::Latency => &mut t.last_latency_level,
            Self::Tick => &mut t.last_tick_level,
        }
    }
}

/// `check_threshold`.
///
/// # Safety
/// `tracker` points to a valid tracker.
unsafe fn check_threshold(tracker: *mut ServerPerformanceTracker, metric: Metric) {
    // SAFETY: the caller passes a valid tracker.
    let (current_value, warning_threshold, critical_threshold) = metric.read(unsafe { &*tracker });

    let mut level = ALERT_NONE;
    let mut message = c"";
    let mut threshold_value = 0.0_f32;
    if current_value >= critical_threshold {
        level = ALERT_CRITICAL;
        message = c"Critical performance threshold exceeded";
        threshold_value = critical_threshold;
    } else if current_value >= warning_threshold {
        level = ALERT_WARNING;
        message = c"Performance threshold exceeded";
        threshold_value = warning_threshold;
    }

    if level == ALERT_NONE {
        // SAFETY: the caller passes a valid tracker.
        let (previous, on_recovery) = {
            let t = unsafe { &mut *tracker };
            (*metric.previous(t), t.on_recovery)
        };
        if previous != ALERT_NONE {
            if let Some(cb) = on_recovery {
                // SAFETY: a callback the caller registered, given a static
                // name.
                unsafe { cb(metric.name().as_ptr()) };
            }
        }
    } else {
        // SAFETY: the caller passes a valid tracker.
        unsafe {
            let warnings = &mut (*tracker).current_metrics.performance_warnings;
            *warnings = warnings.wrapping_add(1);
            create_alert(
                tracker,
                level,
                message,
                metric.name(),
                current_value,
                threshold_value,
            );
        }
    }

    // SAFETY: the caller passes a valid tracker.
    *metric.previous(unsafe { &mut *tracker }) = level;
}

/// `append_history`: writes the current sample at `current_index` and
/// advances the ring.
fn append_history(t: &mut ServerPerformanceTracker) {
    if t.history.capacity == 0 || t.history.metrics.is_null() {
        return;
    }
    let index = t.history.current_index;
    // SAFETY: `metrics` holds `capacity` samples; the C code trusts
    // `current_index < capacity` the same way.
    unsafe {
        t.history
            .metrics
            .add(index as usize)
            .write(t.current_metrics)
    };
    t.history.current_index = (index.wrapping_add(1)) % t.history.capacity;
    if t.history.count < t.history.capacity {
        t.history.count += 1;
    }
}

/// `evaluate_metrics`: load, health, the four threshold checks, then the
/// history. CPU and memory are percentages; `tick_time_ms / 16.67` is a ratio
/// of the 60 Hz budget, scaled by 100 before the 0.3 weight.
///
/// # Safety
/// `tracker` points to a valid tracker.
unsafe fn evaluate_metrics(tracker: *mut ServerPerformanceTracker, current_time: u64) {
    {
        // SAFETY: the caller passes a valid tracker.
        let t = unsafe { &mut *tracker };
        let th = t.thresholds;
        let m = &mut t.current_metrics;
        let tick_percent = (m.tick_time_ms / 16.67) * 100.0;
        m.timestamp_ms = current_time;
        m.performance_warnings = 0;
        m.server_load_percentage =
            m.cpu_usage_percent * 0.4 + m.memory_usage_percent * 0.3 + tick_percent * 0.3;
        m.is_performance_healthy = m.cpu_usage_percent < th.cpu_warning_threshold
            && m.memory_usage_percent < th.memory_warning_threshold
            && m.tick_time_ms < th.tick_time_warning_threshold
            && m.network_latency_ms < th.latency_warning_threshold;
    }

    for metric in [Metric::Cpu, Metric::Memory, Metric::Latency, Metric::Tick] {
        // SAFETY: the caller passes a valid tracker.
        unsafe { check_threshold(tracker, metric) };
    }

    // SAFETY: the caller passes a valid tracker.
    append_history(unsafe { &mut *tracker });
}

// MARK: - Server Performance Tracker Management

/// `server_perf_tracker_init`: zeroes the tracker, allocates the history ring
/// and the alert buffer, and sets the default thresholds and a 1 s interval.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn server_perf_tracker_init(
    tracker: *mut ServerPerformanceTracker,
    history_capacity: u32,
    alert_capacity: u32,
) -> bool {
    if tracker.is_null() || history_capacity == 0 || alert_capacity == 0 {
        clog!(ERROR, c"Invalid parameters for server_perf_tracker_init");
        return false;
    }

    // SAFETY: non-NULL; the memory may be uninitialised, so write it whole
    // before taking a reference.
    unsafe { tracker.write(zeroed_tracker()) };
    // SAFETY: just initialised.
    let t = unsafe { &mut *tracker };

    // SAFETY: plain C allocation.
    let metrics = unsafe {
        libc::calloc(
            history_capacity as usize,
            size_of::<ServerPerformanceMetrics>(),
        )
    }
    .cast::<ServerPerformanceMetrics>();
    if metrics.is_null() {
        clog!(ERROR, c"Failed to allocate performance history");
        return false;
    }
    t.history.metrics = metrics;
    t.history.capacity = history_capacity;
    t.history.is_circular = true;

    // SAFETY: plain C allocation.
    let alerts = unsafe { libc::calloc(alert_capacity as usize, size_of::<PerformanceAlert>()) }
        .cast::<PerformanceAlert>();
    if alerts.is_null() {
        // SAFETY: allocated above with calloc.
        unsafe { libc::free(metrics.cast()) };
        // The C code leaves the freed pointer behind; clearing it keeps a
        // later shutdown from freeing it twice.
        t.history.metrics = ptr::null_mut();
        clog!(ERROR, c"Failed to allocate alerts buffer");
        return false;
    }
    t.alerts = alerts;
    t.alert_capacity = alert_capacity;

    t.thresholds = server_perf_get_default_thresholds();
    t.update_interval_ms = 1000; // 1 second

    clog!(
        INFO,
        c"Server performance tracker initialized (history: %u, alerts: %u)",
        history_capacity,
        alert_capacity
    );
    true
}

/// `server_perf_tracker_shutdown`: frees both buffers and zeroes the tracker.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn server_perf_tracker_shutdown(tracker: *mut ServerPerformanceTracker) {
    // SAFETY: the caller passes a valid tracker or NULL.
    let Some(t) = (unsafe { tracker.as_mut() }) else {
        return;
    };
    if !t.history.metrics.is_null() {
        // SAFETY: allocated by init with calloc.
        unsafe { libc::free(t.history.metrics.cast()) };
        t.history.metrics = ptr::null_mut();
    }
    if !t.alerts.is_null() {
        // SAFETY: allocated by init with calloc.
        unsafe { libc::free(t.alerts.cast()) };
        t.alerts = ptr::null_mut();
    }
    *t = zeroed_tracker();
    clog!(INFO, c"Server performance tracker shutdown");
}

/// `server_perf_tracker_start`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn server_perf_tracker_start(tracker: *mut ServerPerformanceTracker) -> bool {
    // SAFETY: the caller passes a valid tracker or NULL.
    let Some(t) = (unsafe { tracker.as_mut() }) else {
        return false;
    };
    t.is_tracking = true;
    // SAFETY: the engine clock takes no arguments.
    t.last_update_time_ms = unsafe { get_current_time_ms() };
    clog!(INFO, c"Server performance tracking started");
    true
}

/// `server_perf_tracker_stop`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn server_perf_tracker_stop(tracker: *mut ServerPerformanceTracker) {
    // SAFETY: the caller passes a valid tracker or NULL.
    let Some(t) = (unsafe { tracker.as_mut() }) else {
        return;
    };
    t.is_tracking = false;
    clog!(INFO, c"Server performance tracking stopped");
}

/// `server_perf_tracker_update`: once `update_interval_ms` has passed, takes
/// the submitted sample (or samples the platform) and evaluates it.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn server_perf_tracker_update(tracker: *mut ServerPerformanceTracker) {
    // SAFETY: the caller passes a valid tracker or NULL.
    let Some(t) = (unsafe { tracker.as_mut() }) else {
        return;
    };
    if !t.is_tracking {
        return;
    }

    // SAFETY: the engine clock takes no arguments.
    let current_time = unsafe { get_current_time_ms() };
    if current_time.wrapping_sub(t.last_update_time_ms) < u64::from(t.update_interval_ms) {
        return; // Not time to update yet
    }

    if t.use_submitted_metrics {
        t.current_metrics = t.submitted_metrics;
    } else {
        // SAFETY: a valid tracker.
        unsafe {
            server_perf_collect_cpu_metrics(tracker);
            server_perf_collect_memory_metrics(tracker);
            server_perf_collect_network_metrics(tracker);
            server_perf_collect_server_metrics(tracker);
        }
    }

    // SAFETY: a valid tracker.
    unsafe {
        evaluate_metrics(tracker, current_time);
        (*tracker).last_update_time_ms = current_time;
    }
}

/// `server_perf_submit_metrics`: the next update copies this sample; NULL
/// resumes platform sampling.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn server_perf_submit_metrics(
    tracker: *mut ServerPerformanceTracker,
    metrics: *const ServerPerformanceMetrics,
) {
    // SAFETY: the caller passes a valid tracker or NULL.
    let Some(t) = (unsafe { tracker.as_mut() }) else {
        return;
    };
    // SAFETY: the caller passes a valid sample or NULL.
    match unsafe { metrics.as_ref() } {
        None => t.use_submitted_metrics = false,
        Some(m) => {
            t.submitted_metrics = *m;
            t.use_submitted_metrics = true;
        }
    }
}

// MARK: - Metrics Collection

/// `server_perf_collect_cpu_metrics`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn server_perf_collect_cpu_metrics(tracker: *mut ServerPerformanceTracker) {
    // SAFETY: the caller passes a valid tracker or NULL.
    let Some(t) = (unsafe { tracker.as_mut() }) else {
        return;
    };
    let mut cpu_usage = 0.0_f32;
    let mut cores_available = 0_u32;
    let mut cores_active = 0_u32;
    // SAFETY: valid output pointers.
    if unsafe { platform_get_cpu_usage(&mut cpu_usage, &mut cores_available, &mut cores_active) } {
        t.current_metrics.cpu_usage_percent = cpu_usage;
        t.current_metrics.cpu_cores_available = cores_available;
        t.current_metrics.cpu_cores_active = cores_active;
    }
}

/// `server_perf_collect_memory_metrics`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn server_perf_collect_memory_metrics(
    tracker: *mut ServerPerformanceTracker,
) {
    // SAFETY: the caller passes a valid tracker or NULL.
    let Some(t) = (unsafe { tracker.as_mut() }) else {
        return;
    };
    let mut total_mb = 0_u64;
    let mut used_mb = 0_u64;
    let mut available_mb = 0_u64;
    // SAFETY: valid output pointers.
    if unsafe { platform_get_memory_usage(&mut total_mb, &mut used_mb, &mut available_mb) } {
        t.current_metrics.total_memory_mb = total_mb;
        t.current_metrics.used_memory_mb = used_mb;
        t.current_metrics.available_memory_mb = available_mb;
        if total_mb > 0 {
            #[allow(clippy::cast_precision_loss, reason = "C's (float) conversion")]
            {
                t.current_metrics.memory_usage_percent = used_mb as f32 / total_mb as f32 * 100.0;
            }
        }
    }
}

/// `server_perf_collect_network_metrics`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn server_perf_collect_network_metrics(
    tracker: *mut ServerPerformanceTracker,
) {
    // SAFETY: the caller passes a valid tracker or NULL.
    let Some(t) = (unsafe { tracker.as_mut() }) else {
        return;
    };
    let (mut ps, mut pr, mut bs, mut br) = (0_u32, 0_u32, 0_u32, 0_u32);
    let mut latency = 0.0_f32;
    // SAFETY: valid output pointers.
    if unsafe { platform_get_network_stats(&mut ps, &mut pr, &mut bs, &mut br, &mut latency) } {
        let m = &mut t.current_metrics;
        m.packets_sent_per_second = ps;
        m.packets_received_per_second = pr;
        m.bytes_sent_per_second = bs;
        m.bytes_received_per_second = br;
        m.network_latency_ms = latency;
    }
}

/// `server_perf_collect_server_metrics`: the C code's fixed placeholder
/// values (60 Hz, 100 entities, 10 of 100 connections).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn server_perf_collect_server_metrics(
    tracker: *mut ServerPerformanceTracker,
) {
    // SAFETY: the caller passes a valid tracker or NULL.
    let Some(t) = (unsafe { tracker.as_mut() }) else {
        return;
    };
    let m = &mut t.current_metrics;
    m.tick_rate = 60.0;
    m.tick_time_ms = 16.67;
    m.entities_processed_per_tick = 100;
    m.network_events_processed_per_tick = 50;
    m.active_connections = 10;
    m.max_connections = 100;
}

// MARK: - Performance Analysis

/// `server_perf_is_healthy`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn server_perf_is_healthy(tracker: *const ServerPerformanceTracker) -> bool {
    // SAFETY: the caller passes a valid tracker or NULL.
    unsafe { tracker.as_ref() }.is_some_and(|t| t.current_metrics.is_performance_healthy)
}

/// `server_perf_get_worst_alert_level`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn server_perf_get_worst_alert_level(
    tracker: *const ServerPerformanceTracker,
) -> AlertLevel {
    // SAFETY: the caller passes a valid tracker or NULL.
    let Some(t) = (unsafe { tracker.as_ref() }) else {
        return ALERT_NONE;
    };
    let mut worst = ALERT_NONE;
    for i in 0..t.alert_count as usize {
        // SAFETY: `alerts` holds `alert_count` alerts.
        let level = unsafe { (*t.alerts.add(i)).level };
        if level > worst {
            worst = level;
        }
    }
    worst
}

/// `server_perf_get_active_alert_count`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn server_perf_get_active_alert_count(
    tracker: *const ServerPerformanceTracker,
) -> u32 {
    // SAFETY: the caller passes a valid tracker or NULL.
    unsafe { tracker.as_ref() }.map_or(0, |t| t.alert_count)
}

// MARK: - History Management

/// `server_perf_get_current_metrics`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn server_perf_get_current_metrics(
    tracker: *const ServerPerformanceTracker,
) -> *const ServerPerformanceMetrics {
    if tracker.is_null() {
        return ptr::null();
    }
    // SAFETY: non-NULL; no reference is created.
    unsafe { &raw const (*tracker).current_metrics }
}

/// `server_perf_get_metrics_at_time`: index 0 is the newest sample.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn server_perf_get_metrics_at_time(
    tracker: *const ServerPerformanceTracker,
    index: u32,
) -> *const ServerPerformanceMetrics {
    // SAFETY: the caller passes a valid tracker or NULL.
    let Some(t) = (unsafe { tracker.as_ref() }) else {
        return ptr::null();
    };
    let h = &t.history;
    if h.metrics.is_null() || h.count == 0 || index >= h.count {
        return ptr::null();
    }
    let actual_index = h
        .current_index
        .wrapping_sub(index)
        .wrapping_sub(1)
        .wrapping_add(h.count)
        % h.count;
    // SAFETY: `actual_index < count <= capacity`.
    unsafe { h.metrics.add(actual_index as usize) }
}

/// The average of the newest `sample_count` samples (CPU, memory, latency
/// and tick time only), or `None` where the C code returns NULL.
fn average_metrics(
    t: &ServerPerformanceTracker,
    sample_count: u32,
) -> Option<ServerPerformanceMetrics> {
    let h = &t.history;
    if h.metrics.is_null() || h.count == 0 || sample_count == 0 {
        return None;
    }
    let samples_to_average = sample_count.min(h.count);
    let mut avg = ServerPerformanceMetrics::default();
    for i in 0..samples_to_average {
        // SAFETY: `t` is a valid tracker.
        let m = unsafe { server_perf_get_metrics_at_time(t, i) };
        // SAFETY: NULL or a sample inside the ring.
        if let Some(m) = unsafe { m.as_ref() } {
            avg.cpu_usage_percent += m.cpu_usage_percent;
            avg.memory_usage_percent += m.memory_usage_percent;
            avg.network_latency_ms += m.network_latency_ms;
            avg.tick_time_ms += m.tick_time_ms;
        }
    }
    #[allow(clippy::cast_precision_loss, reason = "C converts the count to float")]
    let n = samples_to_average as f32;
    avg.cpu_usage_percent /= n;
    avg.memory_usage_percent /= n;
    avg.network_latency_ms /= n;
    avg.tick_time_ms /= n;
    Some(avg)
}

/// `server_perf_get_average_metrics`: a `calloc`ed sample the caller frees
/// with `free()`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn server_perf_get_average_metrics(
    tracker: *const ServerPerformanceTracker,
    sample_count: u32,
) -> *const ServerPerformanceMetrics {
    // SAFETY: the caller passes a valid tracker or NULL.
    let Some(avg) = (unsafe { tracker.as_ref() }).and_then(|t| average_metrics(t, sample_count))
    else {
        return ptr::null();
    };
    // SAFETY: plain C allocation, freed by the caller.
    let out = unsafe { libc::calloc(1, size_of::<ServerPerformanceMetrics>()) }
        .cast::<ServerPerformanceMetrics>();
    if !out.is_null() {
        // SAFETY: freshly allocated and large enough.
        unsafe { out.write(avg) };
    }
    out
}

/// `server_perf_get_average_cpu_usage`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn server_perf_get_average_cpu_usage(
    tracker: *const ServerPerformanceTracker,
    sample_count: u32,
) -> f32 {
    // SAFETY: the caller passes a valid tracker or NULL.
    unsafe { tracker.as_ref() }
        .and_then(|t| average_metrics(t, sample_count))
        .map_or(0.0, |a| a.cpu_usage_percent)
}

/// `server_perf_get_average_memory_usage`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn server_perf_get_average_memory_usage(
    tracker: *const ServerPerformanceTracker,
    sample_count: u32,
) -> f32 {
    // SAFETY: the caller passes a valid tracker or NULL.
    unsafe { tracker.as_ref() }
        .and_then(|t| average_metrics(t, sample_count))
        .map_or(0.0, |a| a.memory_usage_percent)
}

/// `server_perf_get_average_latency`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn server_perf_get_average_latency(
    tracker: *const ServerPerformanceTracker,
    sample_count: u32,
) -> f32 {
    // SAFETY: the caller passes a valid tracker or NULL.
    unsafe { tracker.as_ref() }
        .and_then(|t| average_metrics(t, sample_count))
        .map_or(0.0, |a| a.network_latency_ms)
}

// MARK: - Alert Management

/// `server_perf_set_thresholds`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn server_perf_set_thresholds(
    tracker: *mut ServerPerformanceTracker,
    thresholds: *const PerformanceThresholds,
) {
    // SAFETY: the caller passes valid pointers or NULL.
    let (Some(t), Some(th)) = (unsafe { tracker.as_mut() }, unsafe { thresholds.as_ref() }) else {
        return;
    };
    t.thresholds = *th;
    clog!(INFO, c"Updated performance thresholds");
}

/// `server_perf_get_default_thresholds`: CPU 70/85 %, memory 75/90 %,
/// latency 50/100 ms, tick 25/33.34 ms (40 and 30 Hz).
#[unsafe(no_mangle)]
pub extern "C" fn server_perf_get_default_thresholds() -> PerformanceThresholds {
    PerformanceThresholds {
        cpu_warning_threshold: 70.0,
        cpu_critical_threshold: 85.0,
        memory_warning_threshold: 75.0,
        memory_critical_threshold: 90.0,
        latency_warning_threshold: 50.0,
        latency_critical_threshold: 100.0,
        tick_time_warning_threshold: 25.0,
        tick_time_critical_threshold: 33.34,
    }
}

/// `server_perf_get_alerts`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn server_perf_get_alerts(
    tracker: *const ServerPerformanceTracker,
    count: *mut u32,
) -> *const PerformanceAlert {
    // SAFETY: the caller passes valid pointers or NULL.
    let (Some(t), Some(count)) = (unsafe { tracker.as_ref() }, unsafe { count.as_mut() }) else {
        return ptr::null();
    };
    *count = t.alert_count;
    t.alerts
}

/// `server_perf_clear_alerts`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn server_perf_clear_alerts(tracker: *mut ServerPerformanceTracker) {
    // SAFETY: the caller passes a valid tracker or NULL.
    let Some(t) = (unsafe { tracker.as_mut() }) else {
        return;
    };
    t.alert_count = 0;
    clog!(INFO, c"Cleared all performance alerts");
}

// MARK: - Configuration

/// `server_perf_set_update_interval`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn server_perf_set_update_interval(
    tracker: *mut ServerPerformanceTracker,
    interval_ms: u32,
) {
    // SAFETY: the caller passes a valid tracker or NULL.
    let Some(t) = (unsafe { tracker.as_mut() }) else {
        return;
    };
    t.update_interval_ms = interval_ms;
    clog!(INFO, c"Set update interval to %u ms", interval_ms);
}

/// `server_perf_set_callbacks`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn server_perf_set_callbacks(
    tracker: *mut ServerPerformanceTracker,
    on_warning: AlertCallback,
    on_critical: AlertCallback,
    on_recovery: RecoveryCallback,
) {
    // SAFETY: the caller passes a valid tracker or NULL.
    let Some(t) = (unsafe { tracker.as_mut() }) else {
        return;
    };
    t.on_warning = on_warning;
    t.on_critical = on_critical;
    t.on_recovery = on_recovery;
    clog!(INFO, c"Set performance alert callbacks");
}

// MARK: - Utility Functions

/// Writes a report to standard output after anything C has buffered there,
/// so C and Rust output stay in call order.
fn print_stdout(text: &str) {
    // SAFETY: fflush(NULL) flushes every C output stream.
    unsafe { libc::fflush(ptr::null_mut()) };
    let mut out = std::io::stdout().lock();
    let _ = out.write_all(text.as_bytes());
    let _ = out.flush();
}

/// The text `server_perf_print_metrics` prints.
pub(crate) fn metrics_report(m: Option<&ServerPerformanceMetrics>) -> String {
    let Some(m) = m else {
        return "Metrics is NULL\n".to_owned();
    };
    let mut s = String::from("=== SERVER PERFORMANCE METRICS ===\n");
    s.push_str("CPU Usage: ");
    fixed32(&mut s, m.cpu_usage_percent, 2);
    s.push_str(&format!(
        "% ({}/{} cores)\n",
        m.cpu_cores_active, m.cpu_cores_available
    ));
    s.push_str(&format!(
        "Memory: {} MB used / {} MB total (",
        m.used_memory_mb, m.total_memory_mb
    ));
    fixed32(&mut s, m.memory_usage_percent, 2);
    s.push_str("%)\nNetwork: ");
    fixed32(&mut s, m.network_latency_ms, 2);
    s.push_str(&format!(
        " ms latency, {}/{} pps, {}/{} Bps\nServer: ",
        m.packets_sent_per_second,
        m.packets_received_per_second,
        m.bytes_sent_per_second,
        m.bytes_received_per_second
    ));
    fixed32(&mut s, 1000.0 / m.tick_time_ms, 1);
    s.push_str(" FPS (");
    fixed32(&mut s, m.tick_time_ms, 2);
    s.push_str(&format!(
        " ms tick), {} entities, {} events\n",
        m.entities_processed_per_tick, m.network_events_processed_per_tick
    ));
    s.push_str(&format!(
        "Connections: {}/{} active\n",
        m.active_connections, m.max_connections
    ));
    s.push_str("Server Load: ");
    fixed32(&mut s, m.server_load_percentage, 2);
    s.push_str("%\nHealth: ");
    s.push_str(if m.is_performance_healthy {
        "HEALTHY"
    } else {
        "UNHEALTHY"
    });
    s.push_str(&format!("\nTimestamp: {} ms\n", m.timestamp_ms));
    s.push_str("===============================\n");
    s
}

/// The text `server_perf_print_summary` prints.
pub(crate) fn summary_report(t: Option<&ServerPerformanceTracker>) -> String {
    let Some(t) = t else {
        return "Tracker is NULL\n".to_owned();
    };
    let mut s = String::from("=== SERVER PERFORMANCE SUMMARY ===\n");
    s.push_str(if t.is_tracking {
        "Status: TRACKING\n"
    } else {
        "Status: STOPPED\n"
    });
    s.push_str(&format!(
        "History: {}/{} samples\n",
        t.history.count, t.history.capacity
    ));
    s.push_str(&format!(
        "Alerts: {}/{} active\n",
        t.alert_count, t.alert_capacity
    ));
    // SAFETY: a valid tracker.
    let worst = unsafe { server_perf_get_worst_alert_level(t) };
    s.push_str(match worst {
        ALERT_NONE => "Worst Alert: NONE\n",
        ALERT_WARNING => "Worst Alert: WARNING\n",
        _ => "Worst Alert: CRITICAL\n",
    });

    if t.history.count > 0 {
        let n = t.history.count;
        let avg = |pick: fn(&ServerPerformanceMetrics) -> f32| {
            average_metrics(t, n).map_or(0.0, |a| pick(&a))
        };
        s.push_str("Average CPU: ");
        fixed32(&mut s, avg(|a| a.cpu_usage_percent), 2);
        s.push_str(&format!("% (last {n} samples)\nAverage Memory: "));
        fixed32(&mut s, avg(|a| a.memory_usage_percent), 2);
        s.push_str(&format!("% (last {n} samples)\nAverage Latency: "));
        fixed32(&mut s, avg(|a| a.network_latency_ms), 2);
        s.push_str(&format!(" ms (last {n} samples)\n"));
    }

    s.push_str("========================\n");
    s
}

/// `server_perf_print_metrics`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn server_perf_print_metrics(metrics: *const ServerPerformanceMetrics) {
    // SAFETY: the caller passes a valid sample or NULL.
    print_stdout(&metrics_report(unsafe { metrics.as_ref() }));
}

/// `server_perf_print_summary`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn server_perf_print_summary(tracker: *const ServerPerformanceTracker) {
    // SAFETY: the caller passes a valid tracker or NULL.
    print_stdout(&summary_report(unsafe { tracker.as_ref() }));
}

/// The CSV `server_perf_export_to_csv` writes, newest sample first. `eol` is
/// what a text-mode `fopen(..., "w")` turns `\n` into.
pub(crate) fn csv_text(t: &ServerPerformanceTracker, eol: &str) -> String {
    let mut s = String::from(
        "timestamp_ms,cpu_usage_percent,memory_usage_percent,network_latency_ms,\
         tick_time_ms,server_load_percentage,active_connections,\
         packets_sent_per_second,packets_received_per_second,\
         bytes_sent_per_second,bytes_received_per_second,is_healthy",
    );
    s.push_str(eol);
    for i in 0..t.history.count {
        // SAFETY: a valid tracker.
        let m = unsafe { server_perf_get_metrics_at_time(t, i) };
        // SAFETY: NULL or a sample inside the ring.
        let Some(m) = (unsafe { m.as_ref() }) else {
            continue;
        };
        s.push_str(&m.timestamp_ms.to_string());
        for v in [
            m.cpu_usage_percent,
            m.memory_usage_percent,
            m.network_latency_ms,
            m.tick_time_ms,
            m.server_load_percentage,
        ] {
            s.push(',');
            fixed32(&mut s, v, 2);
        }
        s.push_str(&format!(
            ",{},{},{},{},{},{}",
            m.active_connections,
            m.packets_sent_per_second,
            m.packets_received_per_second,
            m.bytes_sent_per_second,
            m.bytes_received_per_second,
            if m.is_performance_healthy {
                "true"
            } else {
                "false"
            }
        ));
        s.push_str(eol);
    }
    s
}

/// Opens `filename` for writing the way `fopen(filename, "w")` does.
fn create_file(filename: &CStr) -> Option<std::fs::File> {
    #[cfg(unix)]
    let path = {
        use std::os::unix::ffi::OsStrExt as _;
        std::path::PathBuf::from(std::ffi::OsStr::from_bytes(filename.to_bytes()))
    };
    #[cfg(not(unix))]
    let path = std::path::PathBuf::from(filename.to_str().ok()?);
    if path.as_os_str().is_empty() {
        return None;
    }
    std::fs::File::create(path).ok()
}

/// `server_perf_export_to_csv`: the history, newest first, with a header.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn server_perf_export_to_csv(
    tracker: *const ServerPerformanceTracker,
    filename: *const c_char,
) {
    if tracker.is_null() || filename.is_null() {
        return;
    }
    // SAFETY: non-NULL; the caller passes a valid tracker and C string.
    let (t, name) = unsafe { (&*tracker, CStr::from_ptr(filename)) };

    let Some(mut fp) = create_file(name) else {
        clog!(ERROR, c"Failed to open CSV file: %s", filename);
        return;
    };
    let eol = if cfg!(windows) { "\r\n" } else { "\n" };
    // Like the C code, write errors are not reported.
    let _ = fp.write_all(csv_text(t, eol).as_bytes());
    drop(fp);
    clog!(INFO, c"Exported performance data to CSV: %s", filename);
}

#[cfg(test)]
mod tests;
