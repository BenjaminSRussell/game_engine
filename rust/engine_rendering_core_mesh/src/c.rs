//! The C library functions `mesh.c` calls that stay in C.
//!
//! `mesh_init` allocates the vertex and index arrays with `calloc`, and
//! `mesh_free` releases them with `free`. C code fills, resizes or frees
//! those arrays too, so the port must use the same C allocator.
//!
//! `sqrtf` is an exact IEEE operation, so Rust's `f32::sqrt` gives the same
//! bits and no libm call is needed.

use core::ffi::c_void;

unsafe extern "C" {
    pub(crate) fn calloc(count: usize, size: usize) -> *mut c_void;
    pub(crate) fn free(ptr: *mut c_void);
}
