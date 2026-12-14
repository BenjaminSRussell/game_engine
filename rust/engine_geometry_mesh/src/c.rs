//! The C library functions `mesh.c` calls. They stay in C:
//! - `calloc` / `realloc` / `free`: C code (`lod_generator.c`,
//!   `mesh_loader.c`, `csg.c`) and the mesh primitives allocate or release
//!   the mesh and its arrays with the C allocator, so the port must use it too.
//! - `printf`: the warnings and `mesh_print_stats` go to C `stdout` with the
//!   same format strings, so the output is byte-identical and interleaves
//!   with the rest of the engine's C output.
//!
//! `sqrtf` is an exact IEEE operation, so Rust's `f32::sqrt` gives the same
//! bits and no libm call is needed.

use core::ffi::{c_char, c_int, c_void};

// MSVC defines printf inline in its headers; the linkable symbol lives in
// legacy_stdio_definitions.lib. Only matters for local Windows test builds.
#[cfg_attr(target_env = "msvc", link(name = "legacy_stdio_definitions"))]
unsafe extern "C" {
    pub(crate) fn calloc(count: usize, size: usize) -> *mut c_void;
    pub(crate) fn realloc(ptr: *mut c_void, size: usize) -> *mut c_void;
    pub(crate) fn free(ptr: *mut c_void);
    pub(crate) fn printf(format: *const c_char, ...) -> c_int;
}
