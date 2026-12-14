//! The CPU mesh container from `src/engine/geometry/mesh.c`, ported to Rust.
//! Every export keeps its C name and ABI (`src/engine/geometry/mesh.h`):
//! `mesh_create`, `mesh_destroy`, `mesh_allocate_buffers`,
//! `mesh_set_vertices`, `mesh_set_indices`, `mesh_add_submesh`,
//! `mesh_clear_submeshes`, `mesh_set_material`, `mesh_calculate_bounds`,
//! `mesh_calculate_normals`, `mesh_calculate_tangents`, `mesh_upload`,
//! `mesh_unload`, `mesh_print_stats` and `mesh_validate`.
//!
//! The mesh and its vertex, index and submesh arrays come from the C
//! allocator (see [`c`]), because C code (`lod_generator.c`, `mesh_loader.c`,
//! `csg.c`, the mesh primitives) allocates or frees them too. Every float is
//! computed with the same `f32` operations in the same order as the C code,
//! and every message goes through C `printf` with the C format string, so
//! results and output match the C code bit for bit and byte for byte.
//!
//! `mesh_upload` / `mesh_unload` were never wired to a GPU backend in C: they
//! print a warning and (for upload) return false. The port does the same;
//! there are no renderer calls to keep as C externs.
//!
//! Deliberate differences from the C code (all where C has undefined
//! behaviour):
//! - `mesh_set_vertices` / `mesh_set_indices` treat an `offset + count` that
//!   overflows `u32` as exceeding the capacity (same warning, nothing
//!   written). C wraps the sum, passes the check and copies out of bounds.
//! - `mesh_calculate_bounds` / `_normals` / `_tangents` return without
//!   touching the mesh when `vertex_count` (or `index_count`) is non-zero but
//!   the matching array pointer is NULL; `mesh_validate` skips the index or
//!   submesh checks for a NULL array. C dereferences the NULL pointer.

#![allow(
    clippy::missing_safety_doc,
    reason = "every export mirrors a C function; the C header is the contract"
)]

mod c;
#[cfg(test)]
mod tests;

use core::ffi::{c_char, c_void};
use core::mem::size_of;
use core::ptr;
use core::sync::atomic::{AtomicU32, Ordering};

/// `EPSILON` from `src/engine/include/common.h` (`0.000001f`).
const EPSILON: f32 = 0.000_001;

/// C `Vec2`, `Vec3` and `Vec4` as they sit in memory: a 16-byte, 16-aligned
/// union (`src/engine/include/core/math/types.h`). `Vec3` is `x, y, z, _w`.
/// These values are only read and written through pointers or inside larger
/// structs, never passed alone by value across the FFI boundary, so the SIMD
/// member is not needed here.
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CVec {
    /// `e[4]`.
    pub e: [f32; 4],
}

/// C `geometry_vertex_t` (64 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GeometryVertex {
    /// `Vec3 position`.
    pub position: CVec,
    /// `Vec3 normal`.
    pub normal: CVec,
    /// `Vec2 texcoord`.
    pub texcoord: CVec,
    /// `Vec4 tangent`; `w` is the bitangent handedness.
    pub tangent: CVec,
}

/// C `mesh_bounds_t`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct MeshBounds {
    /// AABB min.
    pub min: CVec,
    /// AABB max.
    pub max: CVec,
    /// Bounding sphere centre.
    pub sphere_center: CVec,
    /// Bounding sphere radius.
    pub sphere_radius: f32,
}

/// C `submesh_t` (96 bytes; passed by value to `mesh_add_submesh`, which
/// every supported ABI does through memory because it is over 16 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Submesh {
    /// First index in the mesh index buffer.
    pub index_start: u32,
    /// Number of indices.
    pub index_count: u32,
    /// Base vertex.
    pub vertex_start: u32,
    /// Number of vertices.
    pub vertex_count: u32,
    /// Material table index.
    pub material_index: u32,
    /// Submesh bounds.
    pub bounds: MeshBounds,
}

/// C `mesh_lod_t`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct MeshLod {
    /// First index.
    pub index_start: u32,
    /// Number of indices.
    pub index_count: u32,
    /// Switching threshold.
    pub screen_size_threshold: f32,
}

/// `MESH_MAX_LODS`.
pub const MESH_MAX_LODS: usize = 8;
/// `MESH_MAX_MATERIALS`.
pub const MESH_MAX_MATERIALS: usize = 16;

/// C `mesh_t` (`src/engine/geometry/geometry_types.h`).
#[repr(C)]
pub struct Mesh {
    /// Mesh name, NUL-terminated.
    pub name: [c_char; 64],
    /// Unique mesh id.
    pub id: u32,
    /// `mesh_flags_e` bits.
    pub flags: u32,
    /// Vertex array (C heap).
    pub vertices: *mut GeometryVertex,
    /// Number of vertices.
    pub vertex_count: u32,
    /// Allocated vertices.
    pub vertex_capacity: u32,
    /// Index array (C heap).
    pub indices: *mut u32,
    /// Number of indices.
    pub index_count: u32,
    /// Allocated indices.
    pub index_capacity: u32,
    /// Submesh array (C heap).
    pub submeshes: *mut Submesh,
    /// Number of submeshes.
    pub submesh_count: u32,
    /// LOD table.
    pub lods: [MeshLod; MESH_MAX_LODS],
    /// Number of LODs.
    pub lod_count: u32,
    /// Material ids.
    pub material_ids: [u32; MESH_MAX_MATERIALS],
    /// Number of materials.
    pub material_count: u32,
    /// Mesh bounds.
    pub bounds: MeshBounds,
    /// GPU vertex buffer handle.
    pub vertex_buffer_handle: u32,
    /// GPU index buffer handle.
    pub index_buffer_handle: u32,
    /// `blend_shape_t *`.
    pub blend_shapes: *mut c_void,
    /// Number of blend shapes.
    pub blend_shape_count: u32,
    /// Original vertices for blend shapes.
    pub base_vertices: *mut GeometryVertex,
    /// `skeleton_t *`.
    pub skeleton: *mut c_void,
    /// `vertex_skinned_t *`.
    pub skinned_vertices: *mut c_void,
    /// Reference count.
    pub ref_count: u32,
    /// Last frame the mesh was used.
    pub last_accessed_frame: u64,
}

#[cfg(target_pointer_width = "64")]
const _: () = {
    use core::mem::{align_of, offset_of};
    assert!(size_of::<CVec>() == 16 && align_of::<CVec>() == 16);
    assert!(size_of::<GeometryVertex>() == 64);
    assert!(size_of::<MeshBounds>() == 64);
    assert!(size_of::<Submesh>() == 96);
    assert!(offset_of!(Submesh, bounds) == 32);
    assert!(size_of::<MeshLod>() == 12);
    assert!(offset_of!(Mesh, id) == 64);
    assert!(offset_of!(Mesh, vertices) == 72);
    assert!(offset_of!(Mesh, indices) == 88);
    assert!(offset_of!(Mesh, submeshes) == 104);
    assert!(offset_of!(Mesh, submesh_count) == 112);
    assert!(offset_of!(Mesh, material_ids) == 216);
    assert!(offset_of!(Mesh, bounds) == 288);
    assert!(offset_of!(Mesh, vertex_buffer_handle) == 352);
    assert!(offset_of!(Mesh, ref_count) == 400);
    assert!(offset_of!(Mesh, last_accessed_frame) == 408);
    assert!(size_of::<Mesh>() == 416 && align_of::<Mesh>() == 16);
};

/// `static u32 g_next_mesh_id = 1;` (C increments it without wrapping
/// checks; `fetch_add` wraps the same way).
static NEXT_MESH_ID: AtomicU32 = AtomicU32::new(1);

/// `printf` with a constant format and no arguments.
fn say(msg: &core::ffi::CStr) {
    // SAFETY: `msg` is a NUL-terminated format with no conversions.
    unsafe {
        c::printf(msg.as_ptr());
    }
}

/// The vertices `0..count` of `mesh` as a slice (`count` must not exceed the
/// allocation; C relies on the same invariant).
unsafe fn verts<'a>(m: &Mesh, count: u32) -> &'a mut [GeometryVertex] {
    // SAFETY: the caller checked `vertices` is non-NULL and holds `count`.
    unsafe { core::slice::from_raw_parts_mut(m.vertices, count as usize) }
}

/// `mesh_t *mesh_create(const char *name)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mesh_create(name: *const c_char) -> *mut Mesh {
    // SAFETY: C calloc; a zeroed mesh_t is a valid Mesh (NULL pointers, 0s).
    let mesh = unsafe { c::calloc(1, size_of::<Mesh>()) }.cast::<Mesh>();
    if mesh.is_null() {
        return ptr::null_mut();
    }
    // SAFETY: `mesh` is a fresh, zeroed allocation of one Mesh.
    let m = unsafe { &mut *mesh };

    if !name.is_null() {
        // strncpy(mesh->name, name, 63); mesh->name[63] = '\0'. The rest of
        // the array is already zero, which is what strncpy pads with.
        for (i, slot) in m.name.iter_mut().enumerate().take(63) {
            // SAFETY: `name` is a C string; reading stops at its NUL.
            let ch = unsafe { *name.add(i) };
            if ch == 0 {
                break;
            }
            *slot = ch;
        }
        m.name[63] = 0;
    }

    m.id = NEXT_MESH_ID.fetch_add(1, Ordering::Relaxed);
    m.vertex_buffer_handle = 0;
    m.index_buffer_handle = 0;
    m.ref_count = 1;
    m.last_accessed_frame = 0;
    mesh
}

/// `void mesh_destroy(mesh_t *mesh)`: drops one reference; frees the mesh
/// and its vertex, index and submesh arrays once none are left (or when the
/// count was already 0).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mesh_destroy(mesh: *mut Mesh) {
    if mesh.is_null() {
        return;
    }
    // SAFETY: the caller passes a live mesh.
    let m = unsafe { &mut *mesh };
    if m.ref_count > 0 {
        m.ref_count -= 1;
        if m.ref_count > 0 {
            return; // Still referenced elsewhere
        }
    }
    // SAFETY: all four blocks come from the C allocator (or are NULL).
    unsafe {
        c::free(m.vertices.cast());
        c::free(m.indices.cast());
        c::free(m.submeshes.cast());
        c::free(mesh.cast());
    }
}

/// `void mesh_allocate_buffers(mesh_t *mesh, u32 vertex_count, u32 index_count)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mesh_allocate_buffers(
    mesh: *mut Mesh,
    vertex_count: u32,
    index_count: u32,
) {
    if mesh.is_null() {
        return;
    }
    // SAFETY: the caller passes a live mesh.
    let m = unsafe { &mut *mesh };
    // SAFETY: the old arrays are C allocations (or NULL); the new ones are
    // C callocs of the same element sizes as the C code.
    unsafe {
        if !m.vertices.is_null() {
            c::free(m.vertices.cast());
        }
        if !m.indices.is_null() {
            c::free(m.indices.cast());
        }
        m.vertices = c::calloc(vertex_count as usize, size_of::<GeometryVertex>()).cast();
        m.indices = c::calloc(index_count as usize, size_of::<u32>()).cast();
    }

    m.vertex_capacity = if m.vertices.is_null() {
        0
    } else {
        vertex_count
    };
    m.vertex_count = 0;
    m.index_capacity = if m.indices.is_null() { 0 } else { index_count };
    m.index_count = 0;
}

/// `void mesh_set_vertices(mesh_t *mesh, const geometry_vertex_t *vertices,
/// u32 count, u32 offset)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mesh_set_vertices(
    mesh: *mut Mesh,
    vertices: *const GeometryVertex,
    count: u32,
    offset: u32,
) {
    if mesh.is_null() || vertices.is_null() || count == 0 {
        return;
    }
    // SAFETY: the caller passes a live mesh.
    let m = unsafe { &mut *mesh };
    // Deliberate difference: an overflowing sum counts as too large (C wraps).
    let end = match offset.checked_add(count) {
        Some(end) if end <= m.vertex_capacity => end,
        _ => {
            say(c"Warning: Vertex data exceeds capacity\n");
            return;
        }
    };
    // SAFETY: `offset..end` lies inside the `vertex_capacity` allocation and
    // `vertices` holds `count` elements (memcpy in C; copy allows overlap).
    unsafe { ptr::copy(vertices, m.vertices.add(offset as usize), count as usize) };
    if end > m.vertex_count {
        m.vertex_count = end;
    }
}

/// `void mesh_set_indices(mesh_t *mesh, const u32 *indices, u32 count, u32 offset)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mesh_set_indices(
    mesh: *mut Mesh,
    indices: *const u32,
    count: u32,
    offset: u32,
) {
    if mesh.is_null() || indices.is_null() || count == 0 {
        return;
    }
    // SAFETY: the caller passes a live mesh.
    let m = unsafe { &mut *mesh };
    // Deliberate difference: an overflowing sum counts as too large (C wraps).
    let end = match offset.checked_add(count) {
        Some(end) if end <= m.index_capacity => end,
        _ => {
            say(c"Warning: Index data exceeds capacity\n");
            return;
        }
    };
    // SAFETY: `offset..end` lies inside the `index_capacity` allocation.
    unsafe { ptr::copy(indices, m.indices.add(offset as usize), count as usize) };
    if end > m.index_count {
        m.index_count = end;
    }
}

/// `void mesh_add_submesh(mesh_t *mesh, submesh_t submesh)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mesh_add_submesh(mesh: *mut Mesh, submesh: Submesh) {
    if mesh.is_null() {
        return;
    }
    // SAFETY: the caller passes a live mesh.
    let m = unsafe { &mut *mesh };
    // (mesh->submesh_count + 1) * sizeof(submesh_t): u32 add, then size_t.
    let bytes = m.submesh_count.wrapping_add(1) as usize * size_of::<Submesh>();
    // SAFETY: `submeshes` is a C allocation or NULL.
    let grown = unsafe { c::realloc(m.submeshes.cast(), bytes) }.cast::<Submesh>();
    if grown.is_null() {
        say(c"Warning: Failed to allocate memory for submesh\n");
        return;
    }
    m.submeshes = grown;
    // SAFETY: the block now holds `submesh_count + 1` elements.
    unsafe { grown.add(m.submesh_count as usize).write(submesh) };
    m.submesh_count = m.submesh_count.wrapping_add(1);
}

/// `void mesh_clear_submeshes(mesh_t *mesh)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mesh_clear_submeshes(mesh: *mut Mesh) {
    if mesh.is_null() {
        return;
    }
    // SAFETY: the caller passes a live mesh; `submeshes` is C heap or NULL.
    unsafe {
        let m = &mut *mesh;
        c::free(m.submeshes.cast());
        m.submeshes = ptr::null_mut();
        m.submesh_count = 0;
    }
}

/// `void mesh_set_material(mesh_t *mesh, u32 slot, u32 material_id)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mesh_set_material(mesh: *mut Mesh, slot: u32, material_id: u32) {
    if mesh.is_null() || slot as usize >= MESH_MAX_MATERIALS {
        return;
    }
    // SAFETY: the caller passes a live mesh.
    let m = unsafe { &mut *mesh };
    m.material_ids[slot as usize] = material_id;
    if slot >= m.material_count {
        m.material_count = slot + 1;
    }
}

/// `void mesh_calculate_bounds(mesh_t *mesh)`: AABB of the vertices, the
/// sphere around its centre through its corner.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mesh_calculate_bounds(mesh: *mut Mesh) {
    if mesh.is_null() {
        return;
    }
    // SAFETY: the caller passes a live mesh.
    let m = unsafe { &mut *mesh };
    if m.vertex_count == 0 || m.vertices.is_null() {
        return;
    }
    // SAFETY: non-NULL and holds `vertex_count` vertices.
    let v = unsafe { verts(m, m.vertex_count) };
    let b = &mut m.bounds;

    // Whole 16-byte copies, `_w` lane included, as the C struct assignment.
    b.min = v[0].position;
    b.max = v[0].position;
    for vert in &v[1..] {
        let pos = vert.position.e;
        for k in 0..3 {
            if pos[k] < b.min.e[k] {
                b.min.e[k] = pos[k];
            }
        }
        for k in 0..3 {
            if pos[k] > b.max.e[k] {
                b.max.e[k] = pos[k];
            }
        }
    }

    for k in 0..3 {
        b.sphere_center.e[k] = (b.min.e[k] + b.max.e[k]) * 0.5;
    }
    let tx = b.max.e[0] - b.sphere_center.e[0];
    let ty = b.max.e[1] - b.sphere_center.e[1];
    let tz = b.max.e[2] - b.sphere_center.e[2];
    b.sphere_radius = (tx * tx + ty * ty + tz * tz).sqrt();
}

/// The three in-range vertex indices of triangle `i`, or None (C `continue`).
fn triangle(idx: &[u32], i: usize, vertex_count: u32) -> Option<[usize; 3]> {
    let (i0, i1, i2) = (idx[i], idx[i + 1], idx[i + 2]);
    if i0 >= vertex_count || i1 >= vertex_count || i2 >= vertex_count {
        return None;
    }
    Some([i0 as usize, i1 as usize, i2 as usize])
}

/// Triangle starts `0, 3, 6, ...` while `i + 2 < index_count` (the C loop
/// runs `i < index_count` and breaks when `i + 2 >= index_count`).
fn triangle_starts(index_count: u32) -> impl Iterator<Item = usize> {
    (0..index_count as usize)
        .step_by(3)
        .take_while(move |&i| i + 2 < index_count as usize)
}

/// `void mesh_calculate_normals(mesh_t *mesh)`: area-weighted vertex normals
/// from the triangle list, `(0, 1, 0)` where they cancel out.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mesh_calculate_normals(mesh: *mut Mesh) {
    if mesh.is_null() {
        return;
    }
    // SAFETY: the caller passes a live mesh.
    let m = unsafe { &mut *mesh };
    if m.vertex_count == 0 || m.index_count < 3 || m.vertices.is_null() || m.indices.is_null() {
        return;
    }
    let vc = m.vertex_count;
    // SAFETY: non-NULL and holding `vertex_count` / `index_count` elements.
    let v = unsafe { verts(m, vc) };
    // SAFETY: as above.
    let idx = unsafe { core::slice::from_raw_parts(m.indices, m.index_count as usize) };

    for vert in v.iter_mut() {
        vert.normal = CVec::default(); // (Vec3){0, 0, 0}: _w is 0 too
    }

    for i in triangle_starts(m.index_count) {
        let Some([i0, i1, i2]) = triangle(idx, i, vc) else {
            continue;
        };
        let (v0, v1, v2) = (v[i0].position.e, v[i1].position.e, v[i2].position.e);
        let e1 = [v1[0] - v0[0], v1[1] - v0[1], v1[2] - v0[2]];
        let e2 = [v2[0] - v0[0], v2[1] - v0[1], v2[2] - v0[2]];
        let n = [
            e1[1] * e2[2] - e1[2] * e2[1],
            e1[2] * e2[0] - e1[0] * e2[2],
            e1[0] * e2[1] - e1[1] * e2[0],
        ];
        for vi in [i0, i1, i2] {
            for k in 0..3 {
                v[vi].normal.e[k] += n[k];
            }
        }
    }

    for vert in v.iter_mut() {
        let n = vert.normal.e;
        let length = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        if length > EPSILON {
            for c in &mut vert.normal.e[..3] {
                *c /= length;
            }
        } else {
            vert.normal = CVec {
                e: [0.0, 1.0, 0.0, 0.0],
            }; // Default up
        }
    }
}

/// `void mesh_calculate_tangents(mesh_t *mesh)`: per-vertex tangents from the
/// UVs, Gram-Schmidt against the normal, handedness in `w`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mesh_calculate_tangents(mesh: *mut Mesh) {
    if mesh.is_null() {
        return;
    }
    // SAFETY: the caller passes a live mesh.
    let m = unsafe { &mut *mesh };
    if m.vertex_count == 0 || m.index_count < 3 || m.vertices.is_null() || m.indices.is_null() {
        return;
    }
    let vc = m.vertex_count;
    // SAFETY: non-NULL and holding `vertex_count` / `index_count` elements.
    let v = unsafe { verts(m, vc) };
    // SAFETY: as above.
    let idx = unsafe { core::slice::from_raw_parts(m.indices, m.index_count as usize) };

    for vert in v.iter_mut() {
        vert.tangent = CVec::default();
    }

    for i in triangle_starts(m.index_count) {
        let Some([i0, i1, i2]) = triangle(idx, i, vc) else {
            continue;
        };
        let (v0, v1, v2) = (v[i0].position.e, v[i1].position.e, v[i2].position.e);
        let (uv0, uv1, uv2) = (v[i0].texcoord.e, v[i1].texcoord.e, v[i2].texcoord.e);

        let e1 = [v1[0] - v0[0], v1[1] - v0[1], v1[2] - v0[2]];
        let e2 = [v2[0] - v0[0], v2[1] - v0[1], v2[2] - v0[2]];
        let ue1 = [uv1[0] - uv0[0], uv1[1] - uv0[1]];
        let ue2 = [uv2[0] - uv0[0], uv2[1] - uv0[1]];

        let r = 1.0 / (ue1[0] * ue2[1] - ue1[1] * ue2[0]);
        let t = [
            (e1[0] * ue2[1] - e2[0] * ue1[1]) * r,
            (e1[1] * ue2[1] - e2[1] * ue1[1]) * r,
            (e1[2] * ue2[1] - e2[2] * ue1[1]) * r,
        ];
        for vi in [i0, i1, i2] {
            for k in 0..3 {
                v[vi].tangent.e[k] += t[k];
            }
        }
    }

    for vert in v.iter_mut() {
        let mut t = [vert.tangent.e[0], vert.tangent.e[1], vert.tangent.e[2]];
        let n = vert.normal.e;

        // Gram-Schmidt orthogonalization
        let dot = t[0] * n[0] + t[1] * n[1] + t[2] * n[2];
        for k in 0..3 {
            t[k] -= dot * n[k];
        }

        let length = (t[0] * t[0] + t[1] * t[1] + t[2] * t[2]).sqrt();
        if length > EPSILON {
            for c in &mut t {
                *c /= length;
            }
        } else {
            t = [1.0, 0.0, 0.0];
        }

        let bitangent = [
            n[1] * t[2] - n[2] * t[1],
            n[2] * t[0] - n[0] * t[2],
            n[0] * t[1] - n[1] * t[0],
        ];
        let expected = [
            t[1] * n[2] - t[2] * n[1],
            t[2] * n[0] - t[0] * n[2],
            t[0] * n[1] - t[1] * n[0],
        ];
        let handedness = if (expected[0] * bitangent[0]
            + expected[1] * bitangent[1]
            + expected[2] * bitangent[2])
            < 0.0
        {
            -1.0
        } else {
            1.0
        };

        vert.tangent = CVec {
            e: [t[0], t[1], t[2], handedness],
        };
    }
}

/// `bool mesh_upload(mesh_t *mesh)`: never implemented in C (no GPU backend
/// call); prints a warning and returns false.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mesh_upload(_mesh: *mut Mesh) -> bool {
    say(c"Warning: mesh_upload not yet implemented with GPU backend\n");
    false
}

/// `void mesh_unload(mesh_t *mesh)`: never implemented in C; prints a warning.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mesh_unload(_mesh: *mut Mesh) {
    say(c"Warning: mesh_unload not yet implemented with GPU backend\n");
}

/// `void mesh_print_stats(const mesh_t *mesh)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mesh_print_stats(mesh: *const Mesh) {
    if mesh.is_null() {
        say(c"Mesh: NULL\n");
        return;
    }
    // SAFETY: the caller passes a live mesh; every conversion gets the C
    // type it expects (`%u` u32, `%s` the NUL-terminated name, `%.3f` the
    // float promoted to double as C varargs do).
    unsafe {
        let m = &*mesh;
        say(c"Mesh Stats:\n");
        c::printf(c"  Name: %s\n".as_ptr(), m.name.as_ptr());
        c::printf(c"  ID: %u\n".as_ptr(), m.id);
        c::printf(c"  Flags: %u\n".as_ptr(), m.flags);
        c::printf(
            c"  Vertices: %u / %u\n".as_ptr(),
            m.vertex_count,
            m.vertex_capacity,
        );
        c::printf(
            c"  Indices: %u / %u\n".as_ptr(),
            m.index_count,
            m.index_capacity,
        );
        c::printf(c"  Submeshes: %u\n".as_ptr(), m.submesh_count);
        c::printf(c"  LODs: %u\n".as_ptr(), m.lod_count);
        c::printf(c"  Materials: %u\n".as_ptr(), m.material_count);
        c::printf(c"  Ref Count: %u\n".as_ptr(), m.ref_count);

        if m.vertex_count > 0 {
            let b = &m.bounds;
            let d = |x: f32| f64::from(x);
            say(c"  Bounds:\n");
            c::printf(
                c"    Min: (%.3f, %.3f, %.3f)\n".as_ptr(),
                d(b.min.e[0]),
                d(b.min.e[1]),
                d(b.min.e[2]),
            );
            c::printf(
                c"    Max: (%.3f, %.3f, %.3f)\n".as_ptr(),
                d(b.max.e[0]),
                d(b.max.e[1]),
                d(b.max.e[2]),
            );
            c::printf(
                c"    Sphere Center: (%.3f, %.3f, %.3f)\n".as_ptr(),
                d(b.sphere_center.e[0]),
                d(b.sphere_center.e[1]),
                d(b.sphere_center.e[2]),
            );
            c::printf(c"    Sphere Radius: %.3f\n".as_ptr(), d(b.sphere_radius));
        }
    }
}

/// `bool mesh_validate(const mesh_t *mesh)`: counts within capacity, every
/// index below `vertex_count`, every submesh inside the index range with a
/// material slot below `MESH_MAX_MATERIALS`. Prints the first problem.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mesh_validate(mesh: *const Mesh) -> bool {
    if mesh.is_null() {
        say(c"Validation Error: Mesh is NULL\n");
        return false;
    }
    // SAFETY: the caller passes a live mesh.
    let m = unsafe { &*mesh };

    if m.vertex_count == 0 && m.index_count == 0 {
        // SAFETY: `%s` gets the NUL-terminated name.
        unsafe {
            c::printf(
                c"Validation Warning: Empty mesh '%s'\n".as_ptr(),
                m.name.as_ptr(),
            )
        };
        return true; // Empty mesh is valid
    }
    if !m.vertices.is_null() && m.vertex_count > m.vertex_capacity {
        say(c"Validation Error: Vertex count exceeds capacity\n");
        return false;
    }
    if !m.indices.is_null() && m.index_count > m.index_capacity {
        say(c"Validation Error: Index count exceeds capacity\n");
        return false;
    }

    if !m.indices.is_null() {
        for i in 0..m.index_count {
            // SAFETY: `indices` holds `index_count` elements (checked above
            // against the capacity).
            let index = unsafe { *m.indices.add(i as usize) };
            if index >= m.vertex_count {
                // SAFETY: three `%u` conversions, three u32s.
                unsafe {
                    c::printf(
                        c"Validation Error: Index %u out of bounds (vertex %u >= %u)\n".as_ptr(),
                        i,
                        index,
                        m.vertex_count,
                    );
                }
                return false;
            }
        }
    }

    if !m.submeshes.is_null() {
        for i in 0..m.submesh_count {
            // SAFETY: `submeshes` holds `submesh_count` elements.
            let s = unsafe { &*m.submeshes.add(i as usize) };
            // u32 add, wrapping as in C.
            if s.index_start.wrapping_add(s.index_count) > m.index_count {
                // SAFETY: one `%u`, one u32.
                unsafe {
                    c::printf(
                        c"Validation Error: Submesh %u index range out of bounds\n".as_ptr(),
                        i,
                    )
                };
                return false;
            }
            if s.material_index as usize >= MESH_MAX_MATERIALS {
                // SAFETY: one `%u`, one u32.
                unsafe {
                    c::printf(
                        c"Validation Error: Submesh %u material index out of bounds\n".as_ptr(),
                        i,
                    )
                };
                return false;
            }
        }
    }

    true
}
