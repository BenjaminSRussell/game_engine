//! The season clock from `src/engine/environment/season_system.c`, ported to
//! Rust. Every export keeps its C name and ABI
//! (`src/engine/environment/season_system.h`).
//!
//! Seasons last five minutes (300 s) and cycle spring, summer, autumn,
//! winter. `season_system_update` adds `dt` to the time spent in the current
//! season and, once that reaches 300 s, moves on by as many seasons as fit,
//! keeps the remainder and prints the new season to `stdout`.
//!
//! The arithmetic is the C code's, in `f32` and in the same order (no fused
//! multiply-add), so the clock reaches every boundary on the same call as C.
//! The messages are byte for byte the C ones, written through the C
//! library's `stdout` (see [`c`]).
//!
//! Like the C file, the clock is one process-wide instance. C keeps it in
//! two plain statics; the port keeps it in relaxed atomics, which behave the
//! same for single-threaded use (the only defined use in C) and avoid
//! `static mut`.

mod c;
#[cfg(test)]
mod tests;

use core::ffi::CStr;
use core::sync::atomic::{AtomicU32, Ordering};

/// C `Season`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Season {
    /// `SEASON_SPRING`.
    Spring = 0,
    /// `SEASON_SUMMER`.
    Summer = 1,
    /// `SEASON_AUTUMN`.
    Autumn = 2,
    /// `SEASON_WINTER`.
    Winter = 3,
}

impl Season {
    /// The season with C value `index % 4`.
    const fn from_index(index: u32) -> Self {
        match index % 4 {
            0 => Self::Spring,
            1 => Self::Summer,
            2 => Self::Autumn,
            _ => Self::Winter,
        }
    }

    /// The line C prints when this season starts.
    const fn announcement(self) -> &'static CStr {
        match self {
            Self::Spring => c"The season has changed to Spring.",
            Self::Summer => c"The season has changed to Summer.",
            Self::Autumn => c"The season has changed to Autumn.",
            Self::Winter => c"The season has changed to Winter.",
        }
    }
}

/// `season_duration`: five minutes per season.
const SEASON_DURATION: f32 = 60.0 * 5.0;

/// `current_season`, as its C value.
static CURRENT_SEASON: AtomicU32 = AtomicU32::new(Season::Spring as u32);
/// `time_in_season`, as `f32` bits (starts at 0.0).
static TIME_IN_SEASON: AtomicU32 = AtomicU32::new(0);

fn time_in_season() -> f32 {
    f32::from_bits(TIME_IN_SEASON.load(Ordering::Relaxed))
}

fn set_time_in_season(t: f32) {
    TIME_IN_SEASON.store(t.to_bits(), Ordering::Relaxed);
}

/// Resets the clock to the start of spring and prints
/// `Season system initialized.`.
#[unsafe(no_mangle)]
pub extern "C" fn season_system_init() {
    CURRENT_SEASON.store(Season::Spring as u32, Ordering::Relaxed);
    set_time_in_season(0.0);
    c::print_line(c"Season system initialized.");
}

/// Advances the clock by `dt` seconds. Non-positive and NaN `dt` are
/// ignored; `dt` above 64 seasons counts as 64 seasons.
#[unsafe(no_mangle)]
pub extern "C" fn season_system_update(dt: f32) {
    // C: `!(dt > 0.0f) || dt != dt`, which is true exactly for NaN and for
    // dt <= 0 (the second test is already covered by the first).
    if dt.is_nan() || dt <= 0.0 {
        return;
    }
    let dt = if dt > SEASON_DURATION * 64.0 {
        SEASON_DURATION * 64.0
    } else {
        dt
    };

    let mut time = time_in_season() + dt;
    set_time_in_season(time);
    if time < SEASON_DURATION {
        return;
    }

    let whole = time / SEASON_DURATION;
    // `(int)whole`: `whole` is below 65 here (time < 300 + 64 * 300 before
    // the division), so the conversion is in range and truncates like C.
    let mut steps = whole as i32;
    if steps < 1 {
        steps = 1;
    }
    time -= steps as f32 * SEASON_DURATION;
    if time < 0.0 {
        time = 0.0;
    }
    set_time_in_season(time);

    // `((int)current_season + steps) % 4`; both are non-negative.
    let season = Season::from_index(CURRENT_SEASON.load(Ordering::Relaxed) + steps.unsigned_abs());
    CURRENT_SEASON.store(season as u32, Ordering::Relaxed);
    c::print_line(season.announcement());
}

/// The current season.
#[unsafe(no_mangle)]
pub extern "C" fn get_current_season() -> Season {
    Season::from_index(CURRENT_SEASON.load(Ordering::Relaxed))
}
