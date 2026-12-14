//! The C library allocator. The spline is allocated with the C library's
//! `calloc` and released with its `free`, so a spline from either side can be
//! released by the other (and by C callers that call `free` directly).

use core::ffi::c_void;

unsafe extern "C" {
    pub(crate) fn calloc(count: usize, size: usize) -> *mut c_void;
    pub(crate) fn free(ptr: *mut c_void);
}
