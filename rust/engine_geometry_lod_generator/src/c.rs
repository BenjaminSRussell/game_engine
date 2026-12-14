//! The C functions the generator calls.
//!
//! - Mesh allocation stays in C (`src/engine/geometry/mesh.c`): every mesh
//!   the generator returns comes from `mesh_create` / `mesh_allocate_buffers`
//!   and callers release it with `mesh_destroy`.
//! - `malloc` / `calloc` / `free`: the chain and the copied submesh array are
//!   released by C code (`lod_chain_destroy` callers, `mesh_destroy`), so
//!   they come from the C allocator.
//! - `qsort`: the edge-collapse list is sorted with the C library's `qsort`
//!   and the same comparator. The comparator ties on equal errors (and is
//!   inconsistent for NaN), so only the same sort routine gives the same
//!   order.
//! - `acosf`: the C library's, called through a [`black_box`]ed function
//!   pointer so LLVM cannot evaluate it with its own implementation.
//! - `printf`: the progress lines, with the C format strings.
//!
//! `sqrtf` is an exact IEEE operation, so `f32::sqrt` gives the same bits.

use core::ffi::{c_char, c_int, c_void};
use core::hint::black_box;

use crate::Mesh;

/// A `qsort` comparison callback.
pub(crate) type Compare = unsafe extern "C" fn(*const c_void, *const c_void) -> c_int;

unsafe extern "C" {
    pub(crate) fn mesh_create(name: *const c_char) -> *mut Mesh;
    pub(crate) fn mesh_destroy(mesh: *mut Mesh);
    pub(crate) fn mesh_allocate_buffers(mesh: *mut Mesh, vertex_count: u32, index_count: u32);
    pub(crate) fn mesh_set_vertices(
        mesh: *mut Mesh,
        vertices: *const crate::GeometryVertex,
        count: u32,
        offset: u32,
    );
    pub(crate) fn mesh_set_indices(mesh: *mut Mesh, indices: *const u32, count: u32, offset: u32);
    pub(crate) fn mesh_calculate_bounds(mesh: *mut Mesh);
}

// MSVC defines printf inline in its headers; the linkable symbol lives in
// legacy_stdio_definitions.lib. Only matters for local Windows test builds.
#[cfg_attr(target_env = "msvc", link(name = "legacy_stdio_definitions"))]
unsafe extern "C" {
    pub(crate) fn malloc(size: usize) -> *mut c_void;
    pub(crate) fn calloc(count: usize, size: usize) -> *mut c_void;
    pub(crate) fn free(ptr: *mut c_void);
    pub(crate) fn qsort(base: *mut c_void, count: usize, size: usize, compare: Compare);
    pub(crate) fn printf(format: *const c_char, ...) -> c_int;
    #[link_name = "acosf"]
    fn c_acosf(x: f32) -> f32;
}

/// The C library's `acosf`.
#[inline(never)]
pub(crate) fn acosf(x: f32) -> f32 {
    let f: unsafe extern "C" fn(f32) -> f32 = black_box(c_acosf);
    // SAFETY: `acosf` is a pure C library function defined for every f32.
    unsafe { f(x) }
}
