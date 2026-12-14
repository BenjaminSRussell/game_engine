//! The C library functions the spawner calls. They stay in C so the port
//! draws the same numbers as the C code: `srand` / `rand` share the C
//! library's generator state, `acosf` is the C library's, and the spawner is
//! allocated with `calloc` because callers release it with `free` (there is
//! no destroy function).

use core::ffi::{c_int, c_uint, c_void};

unsafe extern "C" {
    pub(crate) fn calloc(count: usize, size: usize) -> *mut c_void;
    pub(crate) fn srand(seed: c_uint);
    pub(crate) fn rand() -> c_int;
    pub(crate) fn acosf(x: f32) -> f32;
}

/// `RAND_MAX`: 0x7FFF in the Windows C runtimes (MSVC and MinGW), 0x7FFFFFFF
/// in glibc, musl and Apple's libc.
#[cfg(windows)]
pub(crate) const RAND_MAX: c_int = 0x7FFF;
/// `RAND_MAX`: 0x7FFF in the Windows C runtimes (MSVC and MinGW), 0x7FFFFFFF
/// in glibc, musl and Apple's libc.
#[cfg(not(windows))]
pub(crate) const RAND_MAX: c_int = 0x7FFF_FFFF;
