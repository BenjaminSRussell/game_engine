//! The C allocator and stdio. Structs these modules hand to C are allocated
//! with `calloc`/`malloc` and released with `free`, as the C code did, so C
//! callers that free them (or build them) keep working.

use core::ffi::{c_char, c_int, c_void};

// MSVC defines printf inline in its headers; the linkable symbol lives in
// legacy_stdio_definitions.lib. Only matters for local Windows test builds.
#[cfg_attr(target_env = "msvc", link(name = "legacy_stdio_definitions"))]
unsafe extern "C" {
    pub(crate) fn calloc(count: usize, size: usize) -> *mut c_void;
    pub(crate) fn malloc(size: usize) -> *mut c_void;
    pub(crate) fn free(ptr: *mut c_void);
    pub(crate) fn printf(format: *const c_char, ...) -> c_int;
}
