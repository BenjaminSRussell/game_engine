//! The renderer's basic mesh storage from `src/engine/rendering/core/mesh.c`,
//! ported to Rust. Every export keeps its C name and ABI:
//! `mesh_init` and `mesh_free` (declared in `rendering/mesh.h`) and
//! `mesh_optimize_vertex_cache` (declared in `rendering/mesh_optimizer.h`).
//!
//! The vertex and index arrays come from the C allocator (see [`c`]), because
//! C code fills and frees them too. The vertex cache optimiser keeps its
//! temporary arrays in Rust `Vec`s, allocated fallibly so that an allocation
//! failure leaves the mesh unchanged, as in C. Every float is computed with
//! the same `f32` operations in the same order as the C code, so the emitted
//! triangle order matches the C code exactly. Rust never fuses `a + b * c`
//! into a fused multiply-add; the C reference matches it when built with
//! `-ffp-contract=off` (the parity test's `STRICT` mode).
//!
//! `mesh.c` makes no GPU or renderer calls, so there are no C externs besides
//! `calloc` and `free`.
//!
//! Deliberate differences from the C code:
//! - The `Mesh` layout is the default one, without the two `MeshAllocation`
//!   members that `rendering/mesh.h` adds under `VULKAN_BUILD` (the opt-in
//!   Vulkan backend, which does not compile today). With `VULKAN_BUILD`,
//!   `mesh_init` would clear only the first 64 bytes, where C clears the
//!   whole struct.
//! - Only 64-bit targets are supported (the layout is pinned with const
//!   asserts below), like the rest of `engine_rs`.

#![allow(
    clippy::missing_safety_doc,
    reason = "every export mirrors a C function; the C header is the contract"
)]

mod c;
#[cfg(test)]
mod tests;

use core::ffi::c_void;
use core::mem::size_of;
use core::ptr;

/// C `Vec2` / `Vec3` as they sit in memory: a 16-byte, 16-aligned union
/// (`src/engine/include/core/math/types.h`). Only ever read and written
/// inside [`Vertex`], never passed alone by value across the FFI boundary,
/// so the SIMD member is not needed here.
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CVec {
    /// `e[4]`.
    pub e: [f32; 4],
}

/// C `Vertex` from `rendering/mesh.h` (64 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vertex {
    /// `Vec3 position`.
    pub position: CVec,
    /// `Vec3 normal`.
    pub normal: CVec,
    /// `Vec2 uv`.
    pub uv: CVec,
    /// `u32 ao`.
    pub ao: u32,
    /// `u32 light`.
    pub light: u32,
    /// `u32 texture_id`.
    pub texture_id: u32,
    /// `f32 wave_phase`.
    pub wave_phase: f32,
}

/// C `Mesh` from `rendering/mesh.h` (default layout, 64 bytes).
#[repr(C)]
#[derive(Debug)]
pub struct Mesh {
    /// Vertex array (C allocator).
    pub vertices: *mut Vertex,
    /// Vertices in use.
    pub vertex_count: u32,
    /// Vertex array length.
    pub vertex_capacity: u32,
    /// Index array (C allocator).
    pub indices: *mut u32,
    /// Indices in use.
    pub index_count: u32,
    /// Index array length.
    pub index_capacity: u32,
    /// OpenGL vertex array object.
    pub vao: u32,
    /// OpenGL vertex buffer object.
    pub vbo: u32,
    /// OpenGL element buffer object.
    pub ebo: u32,
    /// `struct Material *`.
    pub material: *mut c_void,
    /// Whether the mesh was uploaded to the GPU.
    pub is_uploaded: bool,
}

const _: () = {
    use core::mem::{align_of, offset_of};
    assert!(size_of::<CVec>() == 16 && align_of::<CVec>() == 16);
    assert!(size_of::<Vertex>() == 64 && align_of::<Vertex>() == 16);
    assert!(offset_of!(Vertex, ao) == 48);
    assert!(offset_of!(Vertex, wave_phase) == 60);
    assert!(offset_of!(Mesh, vertex_count) == 8);
    assert!(offset_of!(Mesh, indices) == 16);
    assert!(offset_of!(Mesh, index_count) == 24);
    assert!(offset_of!(Mesh, vao) == 32);
    assert!(offset_of!(Mesh, ebo) == 40);
    assert!(offset_of!(Mesh, material) == 48);
    assert!(offset_of!(Mesh, is_uploaded) == 56);
    assert!(size_of::<Mesh>() == 64);
};

/// `void mesh_init(Mesh *mesh, u32 vertex_capacity, u32 index_capacity)`.
///
/// Clears the whole struct, records the capacities and allocates zeroed
/// arrays with C `calloc` (an array stays NULL when its capacity is 0 or the
/// allocation fails; the capacity is recorded either way, as in C).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mesh_init(mesh: *mut Mesh, vertex_capacity: u32, index_capacity: u32) {
    if mesh.is_null() {
        return;
    }
    // SAFETY: the caller passes a writable Mesh; memset(mesh, 0, sizeof(Mesh)).
    unsafe { ptr::write_bytes(mesh, 0, 1) };
    // SAFETY: just cleared, so every field is a valid value.
    let m = unsafe { &mut *mesh };
    m.vertex_capacity = vertex_capacity;
    m.index_capacity = index_capacity;
    if vertex_capacity > 0 {
        // SAFETY: plain C allocation.
        m.vertices =
            unsafe { c::calloc(vertex_capacity as usize, size_of::<Vertex>()) }.cast::<Vertex>();
    }
    if index_capacity > 0 {
        // SAFETY: plain C allocation.
        m.indices = unsafe { c::calloc(index_capacity as usize, size_of::<u32>()) }.cast::<u32>();
    }
    m.is_uploaded = false;
}

/// `void mesh_free(Mesh *mesh)`.
///
/// Frees both arrays with C `free` and resets the counts, capacities and
/// upload flag. The GPU handles and material are left as they are.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mesh_free(mesh: *mut Mesh) {
    if mesh.is_null() {
        return;
    }
    // SAFETY: the caller passes a live mesh.
    let m = unsafe { &mut *mesh };
    if !m.vertices.is_null() {
        // SAFETY: the array comes from the C allocator.
        unsafe { c::free(m.vertices.cast()) };
        m.vertices = ptr::null_mut();
    }
    if !m.indices.is_null() {
        // SAFETY: the array comes from the C allocator.
        unsafe { c::free(m.indices.cast()) };
        m.indices = ptr::null_mut();
    }
    m.vertex_count = 0;
    m.vertex_capacity = 0;
    m.index_count = 0;
    m.index_capacity = 0;
    m.is_uploaded = false;
}

/// Post-transform cache size that Forsyth's scoring is tuned for
/// (`MESH_VCACHE_SIZE`).
const VCACHE_SIZE: usize = 32;

/// Forsyth's vertex score (`mesh_vcache_vertex_score`, "Linear-Speed Vertex
/// Cache Optimisation", 2006). Vertices near the front of the cache score
/// high; vertices with few unemitted triangles left get a boost.
fn vertex_score(cache_pos: i32, active_tris: u32) -> f32 {
    if active_tris == 0 {
        return -1.0;
    }
    let mut score = 0.0f32;
    if cache_pos >= 0 {
        if cache_pos < 3 {
            score = 0.75; // vertex of the triangle emitted last
        } else {
            score = 1.0 - (cache_pos - 3) as f32 / (VCACHE_SIZE - 3) as f32;
            score += score * score.sqrt(); // cache decay: score^1.5
        }
    }
    score + 2.0 / (active_tris as f32).sqrt() // valence boost: 2 * active^-0.5
}

/// A zero-filled `Vec` of `len` elements, or `None` when it cannot be
/// allocated (where C `malloc`/`calloc` returns NULL).
fn try_filled<T: Clone>(len: usize, value: T) -> Option<Vec<T>> {
    let mut v = Vec::new();
    v.try_reserve_exact(len).ok()?;
    v.resize(len, value);
    Some(v)
}

/// The triangle's three indices.
fn tri_at(indices: &[u32], t: u32) -> [u32; 3] {
    let i = 3 * t as usize;
    [indices[i], indices[i + 1], indices[i + 2]]
}

/// Sum of the triangle's vertex scores, in C order.
fn tri_score(vscore: &[f32], tri: [u32; 3]) -> f32 {
    vscore[tri[0] as usize] + vscore[tri[1] as usize] + vscore[tri[2] as usize]
}

/// `mesh_vcache_reorder`: writes the triangles of `indices` to `out` in
/// cache-friendly order, each keeping its vertex order. Every index must be
/// below `vertex_count`. Returns false (and leaves `out` unwritten) when the
/// temporary arrays cannot be allocated.
fn vcache_reorder(indices: &[u32], out: &mut [u32], vertex_count: u32, tri_count: u32) -> bool {
    let vc = vertex_count as usize;
    let index_count = tri_count as usize * 3;
    let (
        Some(mut adj_begin),
        Some(mut adj_fill),
        Some(mut adj_tris),
        Some(mut active),
        Some(mut vscore),
        Some(mut emitted),
    ) = (
        try_filled(vc + 1, 0u32),
        try_filled(vc, 0u32),
        try_filled(index_count, 0u32),
        try_filled(vc, 0u32),
        try_filled(vc, 0.0f32),
        try_filled(tri_count as usize, false),
    )
    else {
        return false;
    };

    // Triangles touching each vertex, as ranges of adj_tris.
    for &v in &indices[..index_count] {
        adj_begin[v as usize + 1] += 1;
    }
    let mut running = 0u32;
    for begin in &mut adj_begin[1..] {
        running += *begin;
        *begin = running;
    }
    adj_fill.copy_from_slice(&adj_begin[..vc]);
    for (i, &v) in indices[..index_count].iter().enumerate() {
        let slot = &mut adj_fill[v as usize];
        adj_tris[*slot as usize] = (i / 3) as u32;
        *slot += 1;
    }
    for ((range, a), s) in adj_begin.windows(2).zip(&mut active).zip(&mut vscore) {
        *a = range[1] - range[0];
        *s = vertex_score(-1, *a);
    }

    // Greedy emission: the best-scoring triangle that touches the cache. When
    // none is left, fall back to the lowest-numbered unemitted triangle.
    let mut cache = [0u32; VCACHE_SIZE]; // most recently used first
    let mut cache_len = 0usize;
    let mut cursor = 0u32;
    let mut next = 0u32;
    let mut best = 0.0f32;
    for t in 0..tri_count {
        let s = tri_score(&vscore, tri_at(indices, t));
        if t == 0 || s > best {
            best = s;
            next = t;
        }
    }

    let mut written = 0usize;
    for _ in 0..tri_count {
        let t = next;
        let tri = tri_at(indices, t);
        emitted[t as usize] = true;
        for &v in &tri {
            out[written] = v;
            written += 1;
            active[v as usize] -= 1;
        }

        // The emitted triangle's vertices move to the front of the cache.
        // Older entries follow until the cache is full; the rest are evicted.
        let mut fresh = [0u32; VCACHE_SIZE];
        let mut fresh_len = 0usize;
        for &v in &tri {
            if !fresh[..fresh_len].contains(&v) {
                fresh[fresh_len] = v;
                fresh_len += 1;
            }
        }
        for &v in &cache[..cache_len] {
            if tri.contains(&v) {
                continue;
            }
            if fresh_len < VCACHE_SIZE {
                fresh[fresh_len] = v;
                fresh_len += 1;
            } else {
                vscore[v as usize] = vertex_score(-1, active[v as usize]);
            }
        }
        cache_len = fresh_len;
        cache[..cache_len].copy_from_slice(&fresh[..cache_len]);
        for (j, &v) in cache[..cache_len].iter().enumerate() {
            vscore[v as usize] = vertex_score(j as i32, active[v as usize]);
        }

        // Best unemitted triangle that touches a cached vertex.
        let mut found = false;
        for &v in &cache[..cache_len] {
            let range = adj_begin[v as usize] as usize..adj_begin[v as usize + 1] as usize;
            for &u in &adj_tris[range] {
                if emitted[u as usize] {
                    continue;
                }
                let s = tri_score(&vscore, tri_at(indices, u));
                if !found || s > best {
                    found = true;
                    best = s;
                    next = u;
                }
            }
        }
        if !found {
            while cursor < tri_count && emitted[cursor as usize] {
                cursor += 1;
            }
            next = cursor;
        }
    }
    true
}

/// `void mesh_optimize_vertex_cache(Mesh *mesh)`.
///
/// Reorders the mesh's triangles for GPU post-transform vertex cache
/// locality; the uploaded index buffer is not updated. The mesh is left
/// unchanged if its indices are not whole triangles, reference a vertex at or
/// past `vertex_count`, or memory cannot be allocated.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mesh_optimize_vertex_cache(mesh: *mut Mesh) {
    if mesh.is_null() {
        return;
    }
    // SAFETY: the caller passes a live mesh.
    let m = unsafe { &mut *mesh };
    if m.indices.is_null() || m.vertex_count == 0 || m.index_count < 3 || m.index_count % 3 != 0 {
        return;
    }
    // SAFETY: the mesh holds index_count valid indices.
    let indices = unsafe { core::slice::from_raw_parts_mut(m.indices, m.index_count as usize) };
    if indices.iter().any(|&i| i >= m.vertex_count) {
        return;
    }
    let Some(mut out) = try_filled(indices.len(), 0u32) else {
        return;
    };
    if vcache_reorder(indices, &mut out, m.vertex_count, m.index_count / 3) {
        indices.copy_from_slice(&out);
    }
}
