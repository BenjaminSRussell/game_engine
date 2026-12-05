//! The C functions this module calls: the C allocator and `time`.

use core::ffi::c_void;

unsafe extern "C" {
    /// The C allocator: `LobbySystem`, its lobby and its local player are
    /// handed to C, so they come from (and go back to) `malloc` / `free`.
    pub(crate) fn malloc(size: usize) -> *mut c_void;
    /// See `malloc`.
    pub(crate) fn free(ptr: *mut c_void);
}

#[cfg(unix)]
unsafe extern "C" {
    /// `<time.h>`: lobby ids and event timestamps, as in C.
    #[link_name = "time"]
    fn c_time(t: *mut i64) -> i64;
}

/// `time(NULL)`. `time_t` is 64-bit on every unix target the engine builds
/// for.
#[cfg(unix)]
pub(crate) fn time_now() -> i64 {
    // SAFETY: `time(NULL)` only returns the clock.
    unsafe { c_time(core::ptr::null_mut()) }
}

/// Windows' `time` is an inline wrapper in the UCRT headers with no symbol
/// to link, so read the same clock from std.
#[cfg(not(unix))]
pub(crate) fn time_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}
