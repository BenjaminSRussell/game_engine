//! The C library functions the particle system calls. They stay in C: the
//! system, emitter and particle buffers are `malloc`/`calloc` blocks that C
//! code (the renderer, the examples, the tests) may free with `free`, and the
//! random spread comes from the C library's `rand`, so a port and the C code
//! seeded the same way draw the same numbers.

use core::ffi::{c_int, c_void};

unsafe extern "C" {
    pub(crate) fn malloc(size: usize) -> *mut c_void;
    pub(crate) fn calloc(count: usize, size: usize) -> *mut c_void;
    pub(crate) fn free(ptr: *mut c_void);
    pub(crate) fn rand() -> c_int;
}

/// `RAND_MAX` of the C library `rand` above: 0x7fff for the Windows CRTs
/// (msvcrt, UCRT, MinGW), 0x7fffffff for glibc, musl and the Apple libc.
#[cfg(windows)]
pub(crate) const RAND_MAX: c_int = 0x7fff;
/// `RAND_MAX` of the C library `rand` above: 0x7fff for the Windows CRTs
/// (msvcrt, UCRT, MinGW), 0x7fffffff for glibc, musl and the Apple libc.
#[cfg(not(windows))]
pub(crate) const RAND_MAX: c_int = 0x7fff_ffff;
