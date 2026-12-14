//! `time_get_timestamp` and `time_format_timestamp`.

use std::ffi::c_char;
use std::ptr;

/// `DateTime` from `core/time_system.h`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DateTime {
    /// Full year, for example 2026.
    pub year: i32,
    /// 1 to 12.
    pub month: i32,
    /// 1 to 31.
    pub day: i32,
    /// 0 to 23.
    pub hour: i32,
    /// 0 to 59.
    pub minute: i32,
    /// 0 to 60 (leap second).
    pub second: i32,
    /// 0 to 999.
    pub millisecond: i32,
}

/// Local wall-clock time from `GetLocalTime`.
#[cfg(windows)]
#[unsafe(no_mangle)]
pub extern "C" fn time_get_timestamp() -> DateTime {
    #[repr(C)]
    #[derive(Default)]
    struct SystemTime {
        year: u16,
        month: u16,
        day_of_week: u16,
        day: u16,
        hour: u16,
        minute: u16,
        second: u16,
        milliseconds: u16,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetLocalTime(time: *mut SystemTime);
    }

    let mut st = SystemTime::default();
    // SAFETY: the out pointer is a valid local.
    unsafe { GetLocalTime(&raw mut st) };
    DateTime {
        year: i32::from(st.year),
        month: i32::from(st.month),
        day: i32::from(st.day),
        hour: i32::from(st.hour),
        minute: i32::from(st.minute),
        second: i32::from(st.second),
        millisecond: i32::from(st.milliseconds),
    }
}

/// Local wall-clock time from `clock_gettime(CLOCK_REALTIME)` and
/// `localtime`, as the C file does on every non-Windows platform (Apple
/// included).
///
/// Deliberate difference: when `localtime` fails (a clock reading whose year
/// does not fit an `int`), C dereferences the null result and crashes; this
/// returns the date fields zeroed with the millisecond still filled in.
#[cfg(not(windows))]
#[unsafe(no_mangle)]
pub extern "C" fn time_get_timestamp() -> DateTime {
    let mut ts = DateTime::default();
    let mut spec = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: the out pointer is a valid local.
    unsafe { libc::clock_gettime(libc::CLOCK_REALTIME, &raw mut spec) };
    // SAFETY: localtime reads the local time_t and returns null or a pointer
    // to libc's static struct tm, read before any other call can reuse it.
    let tm_info = unsafe { libc::localtime(&raw const spec.tv_sec).as_ref() };
    if let Some(tm) = tm_info {
        ts.year = tm.tm_year + 1900;
        ts.month = tm.tm_mon + 1;
        ts.day = tm.tm_mday;
        ts.hour = tm.tm_hour;
        ts.minute = tm.tm_min;
        ts.second = tm.tm_sec;
    }
    ts.millisecond = (spec.tv_nsec / 1_000_000) as i32;
    ts
}

/// Writes `ts` as `YYYY-MM-DD HH:MM:SS.mmm` into `buffer`, truncated to
/// `size - 1` bytes and NUL-terminated like `snprintf`. Returns `buffer`, or
/// null when `ts` or `buffer` is null or `size` is 0.
///
/// The text is built in Rust with the same widths and sign handling as the
/// C format `%04d-%02d-%02d %02d:%02d:%02d.%03d` (zero padding after the
/// sign, wider values never cut).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn time_format_timestamp(
    ts: *const DateTime,
    buffer: *mut c_char,
    size: u32,
) -> *const c_char {
    // SAFETY: the caller passes null or a valid DateTime.
    let Some(ts) = (unsafe { ts.as_ref() }) else {
        return ptr::null();
    };
    if buffer.is_null() || size == 0 {
        return ptr::null();
    }
    let text = format_date_time(ts);
    let len = text.len().min(size as usize - 1);
    // SAFETY: the caller passes `size` writable bytes at `buffer`, and
    // `len + 1 <= size`.
    unsafe {
        ptr::copy_nonoverlapping(text.as_ptr(), buffer.cast::<u8>(), len);
        *buffer.add(len) = 0;
    }
    buffer
}

/// The full, untruncated text `snprintf` would produce.
pub fn format_date_time(ts: &DateTime) -> String {
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}",
        ts.year, ts.month, ts.day, ts.hour, ts.minute, ts.second, ts.millisecond
    )
}
