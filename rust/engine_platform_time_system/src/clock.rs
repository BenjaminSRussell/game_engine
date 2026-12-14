//! `time_get_high_res_time`, `time_get_elapsed_seconds`, `time_get_current_ms`,
//! `get_time_nanos` and `nanos_to_ms`.
//!
//! Each platform reads the same clock as the C file, with the same arithmetic
//! in the same order:
//! - Windows: `QueryPerformanceCounter` over `QueryPerformanceFrequency` (the
//!   frequency is cached after the first call, as the C `static` is).
//! - Apple: `mach_absolute_time` scaled by `mach_timebase_info` (also cached).
//! - Everything else: `clock_gettime(CLOCK_MONOTONIC)`.

#[cfg(windows)]
mod os {
    use std::sync::atomic::{AtomicI64, Ordering};

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn QueryPerformanceFrequency(frequency: *mut i64) -> i32;
        fn QueryPerformanceCounter(count: *mut i64) -> i32;
    }

    /// The C file keeps one cached frequency per function; so does this.
    fn cached_frequency(cache: &AtomicI64) -> i64 {
        let mut frequency = cache.load(Ordering::Relaxed);
        if frequency == 0 {
            // SAFETY: the out pointer is a valid local.
            unsafe { QueryPerformanceFrequency(&raw mut frequency) };
            cache.store(frequency, Ordering::Relaxed);
        }
        frequency
    }

    fn counter() -> i64 {
        let mut counter = 0i64;
        // SAFETY: the out pointer is a valid local.
        unsafe { QueryPerformanceCounter(&raw mut counter) };
        counter
    }

    pub(super) fn high_res_time() -> f64 {
        static FREQUENCY: AtomicI64 = AtomicI64::new(0);
        let frequency = cached_frequency(&FREQUENCY);
        counter() as f64 / frequency as f64
    }

    pub(super) fn nanos() -> u64 {
        static FREQUENCY: AtomicI64 = AtomicI64::new(0);
        let frequency = cached_frequency(&FREQUENCY);
        // C converts an out-of-range double to u64 (undefined); `as`
        // saturates. Only reachable with a counter far beyond 584 years.
        (counter() as f64 * 1e9 / frequency as f64) as u64
    }
}

#[cfg(target_vendor = "apple")]
mod os {
    use std::sync::atomic::{AtomicU32, Ordering};

    #[repr(C)]
    struct MachTimebaseInfo {
        numer: u32,
        denom: u32,
    }

    unsafe extern "C" {
        fn mach_absolute_time() -> u64;
        fn mach_timebase_info(info: *mut MachTimebaseInfo) -> i32;
    }

    /// The C file keeps one cached timebase per function; so does this.
    struct Timebase {
        numer: AtomicU32,
        denom: AtomicU32,
    }

    impl Timebase {
        const fn new() -> Self {
            Self {
                numer: AtomicU32::new(0),
                denom: AtomicU32::new(0),
            }
        }

        fn get(&self) -> (u32, u32) {
            if self.denom.load(Ordering::Acquire) == 0 {
                let mut info = MachTimebaseInfo { numer: 0, denom: 0 };
                // SAFETY: the out pointer is a valid local.
                unsafe { mach_timebase_info(&raw mut info) };
                self.numer.store(info.numer, Ordering::Relaxed);
                self.denom.store(info.denom, Ordering::Release);
            }
            (
                self.numer.load(Ordering::Relaxed),
                self.denom.load(Ordering::Acquire),
            )
        }
    }

    pub(super) fn high_res_time() -> f64 {
        static TIMEBASE: Timebase = Timebase::new();
        let (numer, denom) = TIMEBASE.get();
        // SAFETY: no preconditions.
        let now = unsafe { mach_absolute_time() };
        now as f64 * numer as f64 / denom as f64 / 1e9
    }

    pub(super) fn nanos() -> u64 {
        static TIMEBASE: Timebase = Timebase::new();
        let (numer, denom) = TIMEBASE.get();
        // SAFETY: no preconditions.
        let now = unsafe { mach_absolute_time() };
        // u64 * u32 in C promotes to u64 and wraps.
        now.wrapping_mul(u64::from(numer)) / u64::from(denom)
    }
}

#[cfg(not(any(windows, target_vendor = "apple")))]
mod os {
    /// `clock_gettime(CLOCK_MONOTONIC, &ts)`. The C code ignores the return
    /// value and would then read an uninitialised `ts`; here a failed call
    /// leaves it zeroed.
    fn monotonic() -> libc::timespec {
        let mut ts = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: the out pointer is a valid local.
        unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &raw mut ts) };
        ts
    }

    pub(super) fn high_res_time() -> f64 {
        let ts = monotonic();
        ts.tv_sec as f64 + ts.tv_nsec as f64 / 1e9
    }

    pub(super) fn nanos() -> u64 {
        let ts = monotonic();
        // (u64)ts.tv_sec * 1000000000ULL + (u64)ts.tv_nsec, wrapping.
        (ts.tv_sec as u64)
            .wrapping_mul(1_000_000_000)
            .wrapping_add(ts.tv_nsec as u64)
    }
}

/// Seconds from the platform's monotonic high-resolution clock.
#[unsafe(no_mangle)]
pub extern "C" fn time_get_high_res_time() -> f64 {
    os::high_res_time()
}

/// Seconds since `start_time` (a value from `time_get_high_res_time`).
#[unsafe(no_mangle)]
pub extern "C" fn time_get_elapsed_seconds(start_time: f64) -> f64 {
    time_get_high_res_time() - start_time
}

/// The high-resolution clock in whole milliseconds. Out-of-range values
/// (negative, NaN, too large) are undefined in C; `as` saturates, which is
/// what the C conversion does on aarch64.
#[unsafe(no_mangle)]
pub extern "C" fn time_get_current_ms() -> u64 {
    (time_get_high_res_time() * 1000.0) as u64
}

/// The monotonic clock in nanoseconds, computed in integers.
#[unsafe(no_mangle)]
pub extern "C" fn get_time_nanos() -> u64 {
    os::nanos()
}

/// Nanoseconds to milliseconds, in `f32`.
#[unsafe(no_mangle)]
pub extern "C" fn nanos_to_ms(nanos: u64) -> f32 {
    nanos as f32 / 1_000_000.0f32
}
