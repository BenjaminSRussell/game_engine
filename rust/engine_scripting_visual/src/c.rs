//! The C functions the graph calls: the unified allocator (graphs are
//! allocated and freed through `MALLOC`/`CALLOC`/`FREE`, as in C) and
//! `printf`, so the execution trace goes into the same buffered C `stdout`
//! as the rest of the engine's output.

use core::ffi::{c_char, c_int, c_void};

// MSVC defines printf inline in its headers; the linkable symbol lives in
// legacy_stdio_definitions.lib. Only matters for local Windows test builds.
#[cfg_attr(target_env = "msvc", link(name = "legacy_stdio_definitions"))]
unsafe extern "C" {
    /// `core/memory/unified_memory_allocator.h`; `MALLOC` and `CALLOC`
    /// expand to it.
    fn unified_memory_alloc(
        size: usize,
        strategy: c_int,
        flags: c_int,
        file: *const c_char,
        line: c_int,
        function: *const c_char,
    ) -> *mut c_void;
    /// `FREE` expands to it.
    fn unified_memory_free(
        ptr: *mut c_void,
        file: *const c_char,
        line: c_int,
        function: *const c_char,
    );

    pub(crate) fn printf(format: *const c_char, ...) -> c_int;
}

/// `MEMORY_STRATEGY_TRACKED`.
const MEMORY_STRATEGY_TRACKED: c_int = 4;
/// `MEMORY_FLAG_ZERO`.
const MEMORY_FLAG_ZERO: c_int = 1 << 0;
/// `MEMORY_FLAG_TRACK`.
const MEMORY_FLAG_TRACK: c_int = 1 << 3;

const FILE: &core::ffi::CStr = c"rust/engine_scripting_visual/src/graph.rs";

/// `MALLOC(size)`.
pub(crate) unsafe fn malloc(size: usize, function: &core::ffi::CStr) -> *mut c_void {
    // SAFETY: the strings are NUL-terminated literals.
    unsafe {
        unified_memory_alloc(
            size,
            MEMORY_STRATEGY_TRACKED,
            MEMORY_FLAG_TRACK,
            FILE.as_ptr(),
            0,
            function.as_ptr(),
        )
    }
}

/// `CALLOC(count, size)`: one zeroed block of `count * size` bytes (the C
/// macro multiplies in `size_t` without an overflow check).
pub(crate) unsafe fn calloc(count: usize, size: usize, function: &core::ffi::CStr) -> *mut c_void {
    // SAFETY: the strings are NUL-terminated literals.
    unsafe {
        unified_memory_alloc(
            count.wrapping_mul(size),
            MEMORY_STRATEGY_TRACKED,
            MEMORY_FLAG_ZERO | MEMORY_FLAG_TRACK,
            FILE.as_ptr(),
            0,
            function.as_ptr(),
        )
    }
}

/// `FREE(ptr)`.
pub(crate) unsafe fn free(ptr: *mut c_void, function: &core::ffi::CStr) {
    // SAFETY: the strings are NUL-terminated literals; the caller passes a
    // block from the allocator above.
    unsafe { unified_memory_free(ptr, FILE.as_ptr(), 0, function.as_ptr()) }
}
