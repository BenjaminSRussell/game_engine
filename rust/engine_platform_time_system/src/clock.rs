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
        // Out-of-range values (only reachable with a counter far beyond
        // 584 years) convert as the C cast does; see `c_f64_to_u64`.
        super::c_f64_to_u64(counter() as f64 * 1e9 / frequency as f64)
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
/// (negative, NaN, too large) convert as the C cast does on this target; see
/// `c_f64_to_u64`.
#[unsafe(no_mangle)]
pub extern "C" fn time_get_current_ms() -> u64 {
    c_f64_to_u64(time_get_high_res_time() * 1000.0)
}

/// The C cast `(u64)x` from `double`, including the out-of-range inputs
/// (negative, NaN, at least 2^64) for which C leaves the result undefined.
/// The port reproduces what the compiled C actually returns:
/// - x86_64: GCC's sequence, see `gcc_x86_64_f64_to_u64`.
/// - aarch64 and everything else: `fcvtzu` saturates (NaN gives 0), which
///   is exactly Rust's `as`.
pub fn c_f64_to_u64(x: f64) -> u64 {
    #[cfg(target_arch = "x86_64")]
    {
        gcc_x86_64_f64_to_u64(x)
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        x as u64
    }
}

/// GCC's x86_64 code for `(uint64_t)x`, read from `objdump -d` of GCC 16.2
/// at `-O0` and `-O2` (both emit the same branch):
///
/// ```text
/// comisd  2^63, x ; jae big
/// cvttsd2si x, rax                    ; x < 2^63, or NaN (unordered: CF=1)
/// ret
/// big: subsd 2^63, x ; cvttsd2si x, rax ; btc/xor 63, rax
/// ```
///
/// `cvttsd2si` gives `0x8000_0000_0000_0000` for NaN and for anything
/// outside the `i64` range. So negatives in range wrap as two's complement,
/// NaN and values below -2^63 give `0x8000_0000_0000_0000`, and values of
/// 2^64 and above give 0. Clang's x86_64 sequence differs out of range; GCC
/// is the compiler the engine's C builds use.
pub fn gcc_x86_64_f64_to_u64(x: f64) -> u64 {
    /// 2^63 as a double.
    const TWO_63: f64 = 9_223_372_036_854_775_808.0;
    /// `cvttsd2si` to a 64-bit register.
    fn cvttsd2si(x: f64) -> i64 {
        if x.is_nan() || !(-TWO_63..TWO_63).contains(&x) {
            i64::MIN
        } else {
            x as i64
        }
    }
    // `comisd` + `jae`: taken only when ordered and x >= 2^63.
    if x >= TWO_63 {
        (cvttsd2si(x - TWO_63) as u64) ^ (1 << 63)
    } else {
        cvttsd2si(x) as u64
    }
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
