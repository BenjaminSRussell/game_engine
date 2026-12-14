//! `TimeSystem`: the per-frame clock with time scale, pause, slow motion, a
//! fixed-timestep accumulator and frame statistics.

use crate::clock::time_get_high_res_time;

/// `TimeSystem` from `core/time_system.h`, field for field.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct TimeSystem {
    /// Clock reading at `time_system_init`.
    pub start_time: f64,
    /// Clock reading at the last update.
    pub current_time: f64,
    /// Clock reading at the previous update.
    pub last_frame_time: f64,
    /// Scaled, clamped frame time in seconds.
    pub delta_time: f32,
    /// The fixed timestep passed to init.
    pub fixed_delta_time: f32,
    /// Multiplier on real time, clamped to [0, 10].
    pub time_scale: f32,
    /// Updates do nothing while paused.
    pub paused: bool,
    /// Fixed-timestep accumulator.
    pub accumulator: f32,
    /// The fixed timestep the accumulator is compared against.
    pub fixed_step: f32,
    /// Smoothed frames per second.
    pub fps: f32,
    /// The last frame time in milliseconds.
    pub frame_time_ms: f32,
    /// Smallest frame time seen.
    pub min_frame_time_ms: f32,
    /// Largest frame time seen.
    pub max_frame_time_ms: f32,
    /// Number of updates.
    pub frame_count: u64,
    /// Extra multiplier on `delta_time` while slow motion is active.
    pub slow_motion_factor: f32,
    /// Whether slow motion is applied.
    pub slow_motion_active: bool,
    /// `accumulator / fixed_step`, or 1 once a step is due.
    pub interpolation_factor: f32,
}

/// Longest frame an update accepts, so a stall cannot spiral.
const MAX_DELTA_TIME: f32 = 0.25;
/// Weight of the newest frame in the smoothed FPS.
const ALPHA: f32 = 0.1;

/// `a + b` with `a` as the first source operand of the add instruction.
///
/// When both operands are NaN the hardware returns the first source's NaN,
/// so the sign of a NaN `fps` depends on which side the compiler puts first.
/// x86 SSE makes this visible: an invalid operation (0 * inf, inf - inf)
/// yields the negative default NaN 0xffc00000, while the C `NAN` constant
/// is 0x7fc00000. For `fps * 0.9 + instant * 0.1` the C reference built by
/// GCC 13 (Ubuntu CI, -O0) keeps the `fps` term first; LLVM is free to
/// commute an `fadd` and put the `instant` term first, which is what it did.
/// On x86_64 the add is therefore issued as `addss a, b` by hand; the NaN
/// itself still comes from the hardware. On aarch64 every NaN the engine
/// can produce is 0x7fc00000, so the order cannot show and a plain add is
/// used.
///
/// Note: the operand order of the C side is a compiler choice. WinLibs
/// GCC 16.2 at -O0 emits the opposite order (`instant` first) for the same
/// line, so a C reference built with it differs here when both terms are
/// NaN with different signs.
#[inline]
pub fn add_first_operand_nan(a: f32, b: f32) -> f32 {
    #[cfg(target_arch = "x86_64")]
    {
        let mut sum = a;
        // SAFETY: a register-only SSE add; SSE is in the x86_64 baseline.
        unsafe {
            std::arch::asm!(
                "addss {sum}, {b}",
                sum = inout(xmm_reg) sum,
                b = in(xmm_reg) b,
                options(pure, nomem, nostack, preserves_flags)
            );
        }
        sum
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        a + b
    }
}

/// `time_system_init` with the clock reading `now` already taken.
pub fn init_at(time: &mut TimeSystem, fixed_timestep: f32, now: f64) {
    time.start_time = now;
    time.current_time = time.start_time;
    time.last_frame_time = time.start_time;
    time.fixed_delta_time = fixed_timestep;
    time.fixed_step = fixed_timestep;
    time.time_scale = 1.0;
    time.paused = false;
    time.accumulator = 0.0;
    time.fps = 60.0;
    time.min_frame_time_ms = 1000.0;
    time.max_frame_time_ms = 0.0;
}

/// The body of `time_system_update` after the pause check, with the clock
/// reading `now` already taken. Same operations, same order, all in `f32`
/// except the `f64` frame time.
pub fn update_at(time: &mut TimeSystem, now: f64) {
    time.current_time = now;

    let frame_time = time.current_time - time.last_frame_time;
    time.delta_time = frame_time as f32 * time.time_scale;
    time.last_frame_time = time.current_time;

    if time.delta_time > MAX_DELTA_TIME {
        time.delta_time = MAX_DELTA_TIME;
    }

    time.accumulator += time.delta_time;

    if time.accumulator >= time.fixed_step {
        time.interpolation_factor = 1.0;
    } else {
        time.interpolation_factor = time.accumulator / time.fixed_step;
    }

    time.frame_count = time.frame_count.wrapping_add(1);
    time.frame_time_ms = time.delta_time * 1000.0;

    let instant_fps = 1.0f32 / time.delta_time;
    time.fps = add_first_operand_nan(time.fps * (1.0f32 - ALPHA), instant_fps * ALPHA);

    if time.frame_time_ms < time.min_frame_time_ms {
        time.min_frame_time_ms = time.frame_time_ms;
    }
    if time.frame_time_ms > time.max_frame_time_ms {
        time.max_frame_time_ms = time.frame_time_ms;
    }

    if time.slow_motion_active {
        time.delta_time *= time.slow_motion_factor;
    }
}

/// Clears `time` (padding included, as the C `memset` does) and starts it at
/// the current clock reading.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn time_system_init(time: *mut TimeSystem, fixed_timestep: f32) {
    if time.is_null() {
        return;
    }
    // SAFETY: the caller passes a valid, writable TimeSystem. Zeroing bytes
    // first keeps the padding identical to the C memset.
    unsafe { time.write_bytes(0, 1) };
    let now = time_get_high_res_time();
    // SAFETY: as above.
    init_at(unsafe { &mut *time }, fixed_timestep, now);
}

/// Does nothing, as in C.
#[unsafe(no_mangle)]
pub extern "C" fn time_system_shutdown(_time: *mut TimeSystem) {}

/// Advances one frame from the clock unless paused.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn time_system_update(time: *mut TimeSystem) {
    // SAFETY: the caller passes null or a valid TimeSystem.
    let Some(time) = (unsafe { time.as_mut() }) else {
        return;
    };
    if time.paused {
        return;
    }
    let now = time_get_high_res_time();
    update_at(time, now);
}

/// Stops updates.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn time_system_pause(time: *mut TimeSystem) {
    // SAFETY: the caller passes null or a valid TimeSystem.
    if let Some(time) = unsafe { time.as_mut() } {
        time.paused = true;
    }
}

/// Restarts updates. The paused interval is not skipped: the next update's
/// frame time spans it, as in C.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn time_system_resume(time: *mut TimeSystem) {
    // SAFETY: the caller passes null or a valid TimeSystem.
    if let Some(time) = unsafe { time.as_mut() } {
        time.paused = false;
    }
}

/// Sets the time scale, clamped to [0, 10]. NaN passes through, since both
/// comparisons are false, as in C.
#[allow(
    clippy::manual_clamp,
    reason = "kept as the two C comparisons, in the same order"
)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn time_system_set_time_scale(time: *mut TimeSystem, scale: f32) {
    // SAFETY: the caller passes null or a valid TimeSystem.
    if let Some(time) = unsafe { time.as_mut() } {
        time.time_scale = scale;
        if time.time_scale < 0.0 {
            time.time_scale = 0.0;
        }
        if time.time_scale > 10.0 {
            time.time_scale = 10.0;
        }
    }
}

/// Sets the slow-motion factor and whether it applies.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn time_system_set_slow_motion(
    time: *mut TimeSystem,
    factor: f32,
    active: bool,
) {
    // SAFETY: the caller passes null or a valid TimeSystem.
    if let Some(time) = unsafe { time.as_mut() } {
        time.slow_motion_factor = factor;
        time.slow_motion_active = active;
    }
}

/// The last frame's delta time, or 0 for null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn time_system_get_delta_time(time: *const TimeSystem) -> f32 {
    // SAFETY: the caller passes null or a valid TimeSystem.
    unsafe { time.as_ref() }.map_or(0.0, |t| t.delta_time)
}

/// The fixed timestep, or 0 for null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn time_system_get_fixed_delta_time(time: *const TimeSystem) -> f32 {
    // SAFETY: the caller passes null or a valid TimeSystem.
    unsafe { time.as_ref() }.map_or(0.0, |t| t.fixed_delta_time)
}

/// The clock reading at the last update, or 0 for null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn time_system_get_time(time: *const TimeSystem) -> f64 {
    // SAFETY: the caller passes null or a valid TimeSystem.
    unsafe { time.as_ref() }.map_or(0.0, |t| t.current_time)
}

/// Seconds from init to the last update, or 0 for null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn time_system_get_total_time(time: *const TimeSystem) -> f64 {
    // SAFETY: the caller passes null or a valid TimeSystem.
    unsafe { time.as_ref() }.map_or(0.0, |t| t.current_time - t.start_time)
}

/// The smoothed FPS, or 0 for null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn time_system_get_fps(time: *const TimeSystem) -> f32 {
    // SAFETY: the caller passes null or a valid TimeSystem.
    unsafe { time.as_ref() }.map_or(0.0, |t| t.fps)
}

/// The fixed-timestep interpolation factor, or 0 for null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn time_system_get_interpolation_factor(time: *const TimeSystem) -> f32 {
    // SAFETY: the caller passes null or a valid TimeSystem.
    unsafe { time.as_ref() }.map_or(0.0, |t| t.interpolation_factor)
}

/// Whether updates are paused; false for null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn time_system_is_paused(time: *const TimeSystem) -> bool {
    // SAFETY: the caller passes null or a valid TimeSystem.
    unsafe { time.as_ref() }.is_some_and(|t| t.paused)
}
