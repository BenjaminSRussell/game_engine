//! The game analytics tracker (`src/engine/tools/analytics.c`), ported to
//! Rust: a bounded event log, performance and engagement counters, named
//! position heatmaps, session timing and A/B test events. Every exported
//! function keeps its C name and ABI (`tools/analytics.h`).
//!
//! The crate calls back into C for the unified logger and for `time(NULL)`
//! (both stubbed for `cargo test`). It does no file or network I/O: the C
//! upload and offline-cache functions are logging stubs, and so are these.
//!
//! # State
//!
//! One process-wide state, like `static struct {...} g_analytics` in C. It
//! lives behind a mutex; the lock is released before every logger call, so a
//! logger that re-enters the tracker does not deadlock. As in C,
//! `analytics_init` on an uninitialized tracker resets everything (the C
//! `memset`), and the other setters work before `analytics_init`.
//!
//! The event and heatmap buffers are deques instead of fixed arrays shifted
//! with `memmove`: the same oldest-first eviction at the same caps (1024
//! events, 16 heatmaps of 10000 points), without the copy.
//!
//! # Intentional divergence from C
//!
//! Inputs on which C crashes or has undefined behaviour:
//!
//! * a NULL `event_name` in `analytics_track_event` (C: `strncpy` from NULL)
//!   is stored as the empty name;
//! * a NULL heatmap name in `analytics_add_heatmap_point` (C: `strcmp` or
//!   `strncpy` on NULL) adds nothing and does not read the clock;
//! * a NULL string formatted with `%s` (the action, metric, error type,
//!   quest, item, death type, test or variant names; undefined in C) is
//!   written as `(null)`, which is what glibc prints;
//! * `analytics_ab_get_variant` with a NULL buffer or a size of 0 (C: NULL
//!   write, or `strncpy` with `(size_t)-1`) writes nothing and returns true.
//!
//! Event parameter strings are built in Rust with C's `snprintf` rules
//! (`%.6f`, `%.2f`, `%u`, `%ld`, truncation to 255 bytes). They have no read
//! API, so the only formatting that may differ from a given C library is
//! NaN, written as glibc does (`nan` / `-nan`).

#![allow(
    clippy::missing_safety_doc,
    reason = "every export mirrors a C function; the C source is the contract"
)]

mod c;

use core::ffi::{CStr, c_char, c_long};
use std::collections::VecDeque;
use std::sync::{Mutex, MutexGuard};

use libc::time_t;

use crate::c::{clog, now};

/// `MAX_ANALYTICS_EVENTS`.
pub const MAX_ANALYTICS_EVENTS: usize = 1024;
/// `MAX_HEATMAPS`.
pub const MAX_HEATMAPS: usize = 16;
/// `MAX_HEATMAP_POINTS`.
pub const MAX_HEATMAP_POINTS: usize = 10000;

/// `char event_name[128]`: at most 127 bytes are kept.
const EVENT_NAME_MAX: usize = 127;
/// `char parameters[256]`, and the `char params[256]` the helpers format
/// into: at most 255 bytes are kept.
const PARAMS_MAX: usize = 255;
/// `char name[64]` of a heatmap: at most 63 bytes are kept.
const HEATMAP_NAME_MAX: usize = 63;
/// `char api_endpoint[256]`.
const ENDPOINT_LEN: usize = 256;

/// `PerformanceMetrics`, returned by value.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PerformanceMetrics {
    /// The last FPS passed to `analytics_update_fps`.
    pub current_fps: f64,
    /// The lowest FPS seen since `analytics_init` (starts at 60).
    pub min_fps: f64,
    /// The highest FPS seen since `analytics_init` (starts at 60).
    pub max_fps: f64,
    /// The last memory usage passed to `analytics_update_memory_usage`.
    pub memory_usage: u64,
    /// The highest memory usage seen.
    pub peak_memory: u64,
    /// The last GPU utilization passed to `analytics_update_gpu_usage`.
    pub gpu_utilization: f64,
    /// Never written by C (always 0).
    pub session_start_time: time_t,
}

/// `EngagementMetrics`, returned by value.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EngagementMetrics {
    /// Quests completed (wraps like the C `u32`).
    pub quests_completed: u32,
    /// Items used, summed over every `count` (wraps).
    pub items_used: u32,
    /// Deaths recorded.
    pub deaths: u32,
    /// The last level passed to `analytics_track_level_up` (starts at 1).
    pub current_level: u32,
    /// When the current or last session started.
    pub session_start_time: time_t,
    /// Length of the current or last session, in seconds.
    pub session_duration: time_t,
}

const ZERO_PERFORMANCE: PerformanceMetrics = PerformanceMetrics {
    current_fps: 0.0,
    min_fps: 0.0,
    max_fps: 0.0,
    memory_usage: 0,
    peak_memory: 0,
    gpu_utilization: 0.0,
    session_start_time: 0,
};

const ZERO_ENGAGEMENT: EngagementMetrics = EngagementMetrics {
    quests_completed: 0,
    items_used: 0,
    deaths: 0,
    current_level: 0,
    session_start_time: 0,
    session_duration: 0,
};

/// `AnalyticsEvent`.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Event {
    name: Vec<u8>,
    parameters: Vec<u8>,
    timestamp: time_t,
}

/// `HeatmapPoint`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct HeatmapPoint {
    x: f32,
    y: f32,
    z: f32,
    timestamp: time_t,
}

/// `HeatmapData`.
#[derive(Debug)]
struct Heatmap {
    /// The name as stored: truncated to 63 bytes.
    name: Vec<u8>,
    points: VecDeque<HeatmapPoint>,
}

/// The fields of C's `g_analytics`.
struct State {
    initialized: bool,
    enabled: bool,
    offline_mode: bool,
    /// NUL-terminated, like the C array.
    api_endpoint: [c_char; ENDPOINT_LEN],
    events: VecDeque<Event>,
    performance: PerformanceMetrics,
    engagement: EngagementMetrics,
    heatmaps: Vec<Heatmap>,
    session_start: time_t,
    session_active: bool,
}

impl State {
    /// The all-zero state (`g_analytics = {0}` and the `memset` in init).
    const fn new() -> Self {
        Self {
            initialized: false,
            enabled: false,
            offline_mode: false,
            api_endpoint: [0; ENDPOINT_LEN],
            events: VecDeque::new(),
            performance: ZERO_PERFORMANCE,
            engagement: ZERO_ENGAGEMENT,
            heatmaps: Vec::new(),
            session_start: 0,
            session_active: false,
        }
    }

    fn active(&self) -> bool {
        self.initialized && self.enabled
    }

    /// `analytics_track_event`.
    fn track_event(&mut self, name: &[u8], parameters: Option<&[u8]>) {
        if !self.active() {
            return;
        }
        if self.events.len() >= MAX_ANALYTICS_EVENTS {
            self.events.pop_front();
        }
        self.events.push_back(Event {
            name: name[..name.len().min(EVENT_NAME_MAX)].to_vec(),
            parameters: parameters.map_or_else(Vec::new, |p| p[..p.len().min(PARAMS_MAX)].to_vec()),
            timestamp: now(),
        });
    }

    /// `analytics_track_performance_metric`.
    fn track_metric(&mut self, metric: &[u8], value: f64) {
        let mut p = Params::new();
        p.s(b"metric=").s(metric).s(b",value=").f(value, 6);
        self.track_event(b"performance_metric", Some(&p.finish()));
    }

    /// `analytics_track_session_end`; returns the duration it logs.
    fn session_end(&mut self) -> Option<time_t> {
        if !self.active() || !self.session_active {
            return None;
        }
        let end = now();
        let duration = end.wrapping_sub(self.session_start);
        self.engagement.session_duration = duration;
        self.session_active = false;
        let mut p = Params::new();
        p.s(b"duration=")
            .s(format!("{}", duration as c_long).as_bytes());
        self.track_event(b"session_end", Some(&p.finish()));
        Some(duration)
    }

    /// `analytics_update_session_duration`: not gated on `initialized`.
    fn update_session_duration(&mut self) {
        if self.session_active {
            self.engagement.session_duration = now().wrapping_sub(self.session_start);
        }
    }

    /// `analytics_add_heatmap_point`.
    fn add_heatmap_point(&mut self, name: &[u8], x: f32, y: f32, z: f32) {
        if !self.active() {
            return;
        }
        // `get_heatmap`: the full name is compared with the stored, truncated
        // one, so a name of 64 bytes or more never matches and takes a new
        // heatmap every time.
        let index = match self.heatmaps.iter().position(|h| h.name == name) {
            Some(i) => i,
            None if self.heatmaps.len() < MAX_HEATMAPS => {
                self.heatmaps.push(Heatmap {
                    name: name[..name.len().min(HEATMAP_NAME_MAX)].to_vec(),
                    points: VecDeque::new(),
                });
                self.heatmaps.len() - 1
            }
            None => return,
        };
        let heatmap = &mut self.heatmaps[index];
        if heatmap.points.len() >= MAX_HEATMAP_POINTS {
            heatmap.points.pop_front();
        }
        heatmap.points.push_back(HeatmapPoint {
            x,
            y,
            z,
            timestamp: now(),
        });
    }
}

static STATE: Mutex<State> = Mutex::new(State::new());

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// A `char params[256]` being filled by `snprintf`.
struct Params(Vec<u8>);

impl Params {
    fn new() -> Self {
        Self(Vec::with_capacity(64))
    }

    /// Bytes, as `%s` (or a literal part of the format).
    fn s(&mut self, bytes: &[u8]) -> &mut Self {
        self.0.extend_from_slice(bytes);
        self
    }

    /// `%u`.
    fn u(&mut self, value: u32) -> &mut Self {
        self.s(format!("{value}").as_bytes())
    }

    /// `%.<precision>f` of a double.
    fn f(&mut self, value: f64, precision: usize) -> &mut Self {
        if value.is_nan() {
            self.s(if value.is_sign_negative() {
                b"-nan"
            } else {
                b"nan"
            })
        } else {
            // Rust rounds the exact binary value to the nearest decimal, ties
            // to even, as glibc does; infinities print as `inf` / `-inf`.
            self.s(format!("{value:.precision$}").as_bytes())
        }
    }

    /// The `snprintf` result: at most 255 bytes.
    fn finish(&mut self) -> Vec<u8> {
        self.0.truncate(PARAMS_MAX);
        core::mem::take(&mut self.0)
    }
}

/// The bytes of a C string; NULL reads as `(null)` (see the crate docs).
///
/// # Safety
/// `p` is NULL or a NUL-terminated string.
unsafe fn cstr_or_null<'a>(p: *const c_char) -> &'a [u8] {
    if p.is_null() {
        b"(null)"
    } else {
        // SAFETY: the caller passes a NUL-terminated string.
        unsafe { CStr::from_ptr(p) }.to_bytes()
    }
}

// MARK: - System Management

/// `bool analytics_init(const char *api_endpoint)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn analytics_init(api_endpoint: *const c_char) -> bool {
    {
        let mut s = state();
        if s.initialized {
            return true;
        }
        *s = State::new();
        s.enabled = true;
        s.offline_mode = false;
        if !api_endpoint.is_null() {
            // SAFETY: a non-NULL endpoint is a NUL-terminated string.
            let bytes = unsafe { CStr::from_ptr(api_endpoint) }.to_bytes();
            for (dst, &b) in s.api_endpoint[..ENDPOINT_LEN - 1].iter_mut().zip(bytes) {
                *dst = b as c_char;
            }
        }
        s.performance.current_fps = 60.0;
        s.performance.min_fps = 60.0;
        s.performance.max_fps = 60.0;
        s.performance.memory_usage = 0;
        s.performance.peak_memory = 0;
        s.performance.gpu_utilization = 0.0;
        s.engagement.quests_completed = 0;
        s.engagement.items_used = 0;
        s.engagement.deaths = 0;
        s.engagement.current_level = 1;
        s.initialized = true;
    }
    clog!(c"analytics_init", c"Analytics system initialized");
    true
}

/// `void analytics_shutdown(void)`: ends an active session first.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn analytics_shutdown() {
    let ended = {
        let mut s = state();
        if !s.initialized {
            return;
        }
        let ended = if s.session_active {
            s.session_end()
        } else {
            None
        };
        s.initialized = false;
        ended
    };
    if let Some(duration) = ended {
        log_session_ended(duration);
    }
    clog!(c"analytics_shutdown", c"Analytics system shutdown");
}

/// `void analytics_set_enabled(bool enabled)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn analytics_set_enabled(enabled: bool) {
    state().enabled = enabled;
    let word = if enabled { c"enabled" } else { c"disabled" };
    clog!(c"analytics_set_enabled", c"Analytics %s", word.as_ptr());
}

/// `void analytics_set_offline_mode(bool offline)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn analytics_set_offline_mode(offline: bool) {
    state().offline_mode = offline;
    let word = if offline { c"enabled" } else { c"disabled" };
    clog!(
        c"analytics_set_offline_mode",
        c"Analytics offline mode %s",
        word.as_ptr()
    );
}

// MARK: - Event Tracking

/// `void analytics_track_event(const char *event_name, const char *parameters)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn analytics_track_event(
    event_name: *const c_char,
    parameters: *const c_char,
) {
    let mut s = state();
    if !s.active() {
        return;
    }
    let name: &[u8] = if event_name.is_null() {
        b""
    } else {
        // SAFETY: a non-NULL name is a NUL-terminated string.
        unsafe { CStr::from_ptr(event_name) }.to_bytes()
    };
    let parameters = if parameters.is_null() {
        None
    } else {
        // SAFETY: non-NULL parameters are a NUL-terminated string.
        Some(unsafe { CStr::from_ptr(parameters) }.to_bytes())
    };
    s.track_event(name, parameters);
}

/// `void analytics_track_player_action(const char *action, const char *details)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn analytics_track_player_action(
    action: *const c_char,
    details: *const c_char,
) {
    let mut p = Params::new();
    // SAFETY: the caller passes NULL or NUL-terminated strings.
    let (action, details) = unsafe {
        (
            cstr_or_null(action),
            if details.is_null() {
                &b""[..]
            } else {
                cstr_or_null(details)
            },
        )
    };
    p.s(b"action=").s(action).s(b",details=").s(details);
    state().track_event(b"player_action", Some(&p.finish()));
}

/// `void analytics_track_performance_metric(const char *metric_name, f64 value)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn analytics_track_performance_metric(
    metric_name: *const c_char,
    value: f64,
) {
    // SAFETY: the caller passes NULL or a NUL-terminated string.
    let metric = unsafe { cstr_or_null(metric_name) };
    state().track_metric(metric, value);
}

/// `void analytics_track_error(const char *error_type, const char *error_message)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn analytics_track_error(
    error_type: *const c_char,
    error_message: *const c_char,
) {
    let mut p = Params::new();
    // SAFETY: the caller passes NULL or NUL-terminated strings.
    let (kind, message) = unsafe {
        (
            cstr_or_null(error_type),
            if error_message.is_null() {
                &b""[..]
            } else {
                cstr_or_null(error_message)
            },
        )
    };
    p.s(b"type=").s(kind).s(b",message=").s(message);
    state().track_event(b"error", Some(&p.finish()));
}

// MARK: - Session Tracking

/// `void analytics_track_session_start(void)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn analytics_track_session_start() {
    {
        let mut s = state();
        if !s.active() {
            return;
        }
        let start = now();
        s.session_start = start;
        s.session_active = true;
        s.engagement.session_start_time = start;
        s.track_event(b"session_start", Some(b""));
    }
    clog!(
        c"analytics_track_session_start",
        c"Analytics session started"
    );
}

fn log_session_ended(duration: time_t) {
    clog!(
        c"analytics_track_session_end",
        c"Analytics session ended (duration: %ld seconds)",
        duration
    );
}

/// `void analytics_track_session_end(void)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn analytics_track_session_end() {
    let ended = state().session_end();
    if let Some(duration) = ended {
        log_session_ended(duration);
    }
}

/// `void analytics_update_session_duration(void)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn analytics_update_session_duration() {
    state().update_session_duration();
}

// MARK: - Performance Telemetry

/// `void analytics_update_fps(f64 fps)`: below 30 also records `low_fps`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn analytics_update_fps(fps: f64) {
    let mut s = state();
    if !s.initialized {
        return;
    }
    s.performance.current_fps = fps;
    if fps < s.performance.min_fps {
        s.performance.min_fps = fps;
    }
    if fps > s.performance.max_fps {
        s.performance.max_fps = fps;
    }
    if fps < 30.0 {
        s.track_metric(b"low_fps", fps);
    }
}

/// `void analytics_update_memory_usage(u64 memory_bytes)`: above 1 GiB also
/// records `high_memory`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn analytics_update_memory_usage(memory_bytes: u64) {
    let mut s = state();
    if !s.initialized {
        return;
    }
    s.performance.memory_usage = memory_bytes;
    if memory_bytes > s.performance.peak_memory {
        s.performance.peak_memory = memory_bytes;
    }
    if memory_bytes > 1024 * 1024 * 1024 {
        s.track_metric(b"high_memory", memory_bytes as f64);
    }
}

/// `void analytics_update_gpu_usage(f64 gpu_utilization)`: above 90 also
/// records `high_gpu`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn analytics_update_gpu_usage(gpu_utilization: f64) {
    let mut s = state();
    if !s.initialized {
        return;
    }
    s.performance.gpu_utilization = gpu_utilization;
    if gpu_utilization > 90.0 {
        s.track_metric(b"high_gpu", gpu_utilization);
    }
}

// MARK: - Engagement Metrics

/// `void analytics_track_quest_completion(const char *quest_id)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn analytics_track_quest_completion(quest_id: *const c_char) {
    let mut s = state();
    if !s.active() {
        return;
    }
    s.engagement.quests_completed = s.engagement.quests_completed.wrapping_add(1);
    let mut p = Params::new();
    // SAFETY: the caller passes NULL or a NUL-terminated string.
    p.s(b"quest_id=").s(unsafe { cstr_or_null(quest_id) });
    p.s(b",total_completed=").u(s.engagement.quests_completed);
    s.track_event(b"quest_completed", Some(&p.finish()));
}

/// `void analytics_track_item_usage(const char *item_id, u32 count)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn analytics_track_item_usage(item_id: *const c_char, count: u32) {
    let mut s = state();
    if !s.active() {
        return;
    }
    s.engagement.items_used = s.engagement.items_used.wrapping_add(count);
    let mut p = Params::new();
    // SAFETY: the caller passes NULL or a NUL-terminated string.
    p.s(b"item_id=").s(unsafe { cstr_or_null(item_id) });
    p.s(b",count=").u(count);
    p.s(b",total_used=").u(s.engagement.items_used);
    s.track_event(b"item_used", Some(&p.finish()));
}

/// `void analytics_track_death(const char *death_type, f32 x, f32 y, f32 z)`:
/// also adds the position to the `death_locations` heatmap.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn analytics_track_death(death_type: *const c_char, x: f32, y: f32, z: f32) {
    let mut s = state();
    if !s.active() {
        return;
    }
    s.engagement.deaths = s.engagement.deaths.wrapping_add(1);
    let mut p = Params::new();
    // SAFETY: the caller passes NULL or a NUL-terminated string.
    p.s(b"type=").s(unsafe { cstr_or_null(death_type) });
    p.s(b",position=").f(f64::from(x), 2);
    p.s(b",").f(f64::from(y), 2);
    p.s(b",").f(f64::from(z), 2);
    p.s(b",total_deaths=").u(s.engagement.deaths);
    s.track_event(b"player_death", Some(&p.finish()));
    s.add_heatmap_point(b"death_locations", x, y, z);
}

/// `void analytics_track_level_up(u32 new_level)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn analytics_track_level_up(new_level: u32) {
    let mut s = state();
    if !s.active() {
        return;
    }
    s.engagement.current_level = new_level;
    let mut p = Params::new();
    p.s(b"new_level=").u(new_level);
    s.track_event(b"level_up", Some(&p.finish()));
}

// MARK: - Heatmap System

/// `void analytics_add_heatmap_point(const char *heatmap_name, f32 x, f32 y, f32 z)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn analytics_add_heatmap_point(
    heatmap_name: *const c_char,
    x: f32,
    y: f32,
    z: f32,
) {
    if heatmap_name.is_null() {
        return;
    }
    // SAFETY: a non-NULL name is a NUL-terminated string.
    let name = unsafe { CStr::from_ptr(heatmap_name) }.to_bytes();
    state().add_heatmap_point(name, x, y, z);
}

// MARK: - Data Upload

/// `bool analytics_upload_events(void)`: logs the attempt and drops the
/// events (C has no HTTP upload either).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn analytics_upload_events() -> bool {
    let (count, endpoint) = {
        let mut s = state();
        if !s.initialized || s.offline_mode {
            return false;
        }
        let count = s.events.len() as u32;
        let endpoint = s.api_endpoint;
        s.events.clear();
        (count, endpoint)
    };
    clog!(
        c"analytics_upload_events",
        c"Uploading %u analytics events to %s",
        count,
        endpoint.as_ptr()
    );
    true
}

/// `void analytics_process_offline_cache(void)`: logs only, as in C.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn analytics_process_offline_cache() {
    if !state().initialized {
        return;
    }
    clog!(
        c"analytics_process_offline_cache",
        c"Processing offline analytics cache"
    );
}

// MARK: - Data Retrieval

/// `PerformanceMetrics analytics_get_performance_metrics(void)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn analytics_get_performance_metrics() -> PerformanceMetrics {
    state().performance
}

/// `EngagementMetrics analytics_get_engagement_metrics(void)`: refreshes the
/// session duration first.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn analytics_get_engagement_metrics() -> EngagementMetrics {
    let mut s = state();
    s.update_session_duration();
    s.engagement
}

/// `u32 analytics_get_event_count(void)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn analytics_get_event_count() -> u32 {
    state().events.len() as u32
}

// MARK: - A/B Testing Framework

/// `void analytics_ab_test_init(const char *test_name, const char *variant)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn analytics_ab_test_init(test_name: *const c_char, variant: *const c_char) {
    // SAFETY: the caller passes NULL or NUL-terminated strings.
    unsafe { ab_event(b"ab_test_init", test_name, variant) }
}

/// `void analytics_ab_track_conversion(const char *test_name, const char *variant)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn analytics_ab_track_conversion(
    test_name: *const c_char,
    variant: *const c_char,
) {
    // SAFETY: the caller passes NULL or NUL-terminated strings.
    unsafe { ab_event(b"ab_test_conversion", test_name, variant) }
}

/// The body shared by the two A/B event functions.
///
/// # Safety
/// `test_name` and `variant` are NULL or NUL-terminated strings.
unsafe fn ab_event(event: &[u8], test_name: *const c_char, variant: *const c_char) {
    let mut s = state();
    if !s.active() {
        return;
    }
    let mut p = Params::new();
    // SAFETY: forwarded from the caller.
    let (test_name, variant) = unsafe { (cstr_or_null(test_name), cstr_or_null(variant)) };
    p.s(b"test=").s(test_name).s(b",variant=").s(variant);
    s.track_event(event, Some(&p.finish()));
}

/// `bool analytics_ab_get_variant(const char *test_name, char *variant,
/// size_t variant_size)`: always `"control"`, copied like
/// `strncpy(variant, "control", variant_size - 1)` (so a buffer of 8 bytes
/// or fewer is left unterminated, and the last byte is never written).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn analytics_ab_get_variant(
    _test_name: *const c_char,
    variant: *mut c_char,
    variant_size: usize,
) -> bool {
    if variant.is_null() || variant_size == 0 {
        return true;
    }
    let src = b"control";
    for i in 0..variant_size - 1 {
        let b = src.get(i).copied().unwrap_or(0);
        // SAFETY: the buffer holds `variant_size` bytes and `i < variant_size - 1`.
        unsafe { *variant.add(i) = b as c_char };
    }
    true
}

#[cfg(test)]
mod tests;

/// The C functions the crate calls, for `cargo test`.
#[cfg(test)]
mod test_stubs {
    use core::ffi::{CStr, c_char, c_int};
    use core::sync::atomic::{AtomicI64, AtomicU64, Ordering};
    use std::sync::Mutex;

    /// `(level, category, function, format)` of every logger call.
    pub(crate) static LOGS: Mutex<Vec<(c_int, c_int, String, String)>> = Mutex::new(Vec::new());
    /// The value the next `now()` returns.
    pub(crate) static CLOCK: AtomicI64 = AtomicI64::new(0);
    /// How far the clock moves after each read.
    pub(crate) static STEP: AtomicI64 = AtomicI64::new(0);
    /// Number of clock reads.
    pub(crate) static READS: AtomicU64 = AtomicU64::new(0);

    /// The scripted `time(NULL)`.
    pub(crate) fn now() -> libc::time_t {
        READS.fetch_add(1, Ordering::SeqCst);
        let step = STEP.load(Ordering::SeqCst);
        CLOCK.fetch_add(step, Ordering::SeqCst) as libc::time_t
    }

    /// Non-variadic stand-in: records the level, category, function and
    /// format, not the variadic arguments (their ABI differs by platform).
    #[unsafe(no_mangle)]
    extern "C" fn unified_logger_log(
        level: c_int,
        category: c_int,
        _file: *const c_char,
        _line: c_int,
        function: *const c_char,
        format: *const c_char,
    ) {
        // SAFETY: the crate always passes NUL-terminated literals.
        let (function, format) = unsafe {
            (
                CStr::from_ptr(function).to_string_lossy().into_owned(),
                CStr::from_ptr(format).to_string_lossy().into_owned(),
            )
        };
        LOGS.lock()
            .unwrap_or_else(|e| e.into_inner())
            .push((level, category, function, format));
    }
}

/// Read access to the state that C has no getter for, for the unit tests.
#[cfg(test)]
pub(crate) mod inspect {
    use super::{state, time_t};

    /// `(name, parameters, timestamp)` of every stored event, oldest first.
    pub(crate) fn events() -> Vec<(Vec<u8>, Vec<u8>, time_t)> {
        state()
            .events
            .iter()
            .map(|e| (e.name.clone(), e.parameters.clone(), e.timestamp))
            .collect()
    }

    /// One heatmap point as `(x, y, z, timestamp)`.
    pub(crate) type Point = (f32, f32, f32, time_t);

    /// `(stored name, points)` of every heatmap.
    pub(crate) fn heatmaps() -> Vec<(Vec<u8>, Vec<Point>)> {
        state()
            .heatmaps
            .iter()
            .map(|h| {
                (
                    h.name.clone(),
                    h.points
                        .iter()
                        .map(|p| (p.x, p.y, p.z, p.timestamp))
                        .collect(),
                )
            })
            .collect()
    }

    /// The stored endpoint bytes, up to the NUL.
    pub(crate) fn endpoint() -> Vec<u8> {
        let s = state();
        s.api_endpoint
            .iter()
            .take_while(|&&b| b != 0)
            .map(|&b| b as u8)
            .collect()
    }
}
