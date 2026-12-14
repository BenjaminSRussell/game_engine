//! The C library functions the generators call. They stay in C so the port
//! produces the same bits as the C code:
//! - `calloc` / `free`: callers release a mesh and its three arrays with
//!   `free` (`mesh_destroy` in `src/engine/geometry/mesh.c`), so they must
//!   come from the C allocator.
//! - `sinf` / `cosf`: the C library's, not Rust's. They are called through
//!   [`core::hint::black_box`]ed function pointers so LLVM cannot fold a
//!   `sinf` / `cosf` pair on the same argument into `sincosf` or evaluate a
//!   call at compile time with its own implementation; either could change
//!   the last bit compared with the C code.
//!
//! `sqrtf` and `fabsf` are exact IEEE operations, so Rust's `f32::sqrt` /
//! `f32::abs` give the same bits.

use core::ffi::c_void;
use core::hint::black_box;

unsafe extern "C" {
    pub(crate) fn calloc(count: usize, size: usize) -> *mut c_void;
    pub(crate) fn free(ptr: *mut c_void);
    #[link_name = "sinf"]
    fn c_sinf(x: f32) -> f32;
    #[link_name = "cosf"]
    fn c_cosf(x: f32) -> f32;
}

/// The C library's `sinf`.
#[inline(never)]
pub(crate) fn sinf(x: f32) -> f32 {
    let f: unsafe extern "C" fn(f32) -> f32 = black_box(c_sinf);
    // SAFETY: `sinf` is a pure C library function defined for every f32.
    unsafe { f(x) }
}

/// The C library's `cosf`.
#[inline(never)]
pub(crate) fn cosf(x: f32) -> f32 {
    let f: unsafe extern "C" fn(f32) -> f32 = black_box(c_cosf);
    // SAFETY: `cosf` is a pure C library function defined for every f32.
    unsafe { f(x) }
}
