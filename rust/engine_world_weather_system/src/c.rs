//! The C functions the weather system calls. They stay in C:
//! - `calloc` allocates the lightning bolts (the C code pairs it with
//!   `UNIFIED_FREE`, see `weather_manager_shutdown`);
//! - `unified_memory_free` is what `UNIFIED_FREE` expands to
//!   (`src/engine/include/core/memory/unified_memory_allocator.h`);
//! - `fminf` is the C library's, so zone edge distances round and treat NaN
//!   and signed zeros exactly as in C. It is called through an opaque function
//!   pointer (see [`fminf`]) so LLVM cannot replace it with its own `minnum`.

use core::ffi::{c_char, c_int, c_void};

unsafe extern "C" {
    pub(crate) fn calloc(count: usize, size: usize) -> *mut c_void;
    pub(crate) fn unified_memory_free(
        ptr: *mut c_void,
        file: *const c_char,
        line: c_int,
        function: *const c_char,
    );
    #[link_name = "fminf"]
    fn c_fminf(x: f32, y: f32) -> f32;
}

/// The C library's `fminf`, through `black_box` so the call is not rewritten.
pub(crate) fn fminf(x: f32, y: f32) -> f32 {
    let f: unsafe extern "C" fn(f32, f32) -> f32 = core::hint::black_box(c_fminf);
    // SAFETY: fminf has no preconditions.
    unsafe { f(x, y) }
}
