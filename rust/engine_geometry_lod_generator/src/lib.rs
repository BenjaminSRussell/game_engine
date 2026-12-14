//! Automatic LOD generation by edge collapse, ported from
//! `src/engine/geometry/lod/lod_generator.c`. The exports keep the C names
//! and ABI of `geometry/lod/lod_generator.h`: `lod_get_default_config`,
//! `lod_generate_chain`, `lod_generate_chain_advanced`, `lod_chain_destroy`,
//! `qem_simplify` and `qem_simplify_advanced`.
//!
//! The simplifier builds a vertex adjacency table from the triangles, lists
//! every edge once with an error (weighted position distance, normal angle
//! and UV distance), sorts the list with the C library's `qsort`, and
//! collapses edges in that order onto their midpoint until enough triangles
//! are gone, skipping boundary, sharp-feature and UV-seam edges when the
//! config asks. Triangles are then rebuilt through the collapse forest and
//! the compacted vertex buffer; degenerate and tiny triangles are dropped.
//!
//! Every float is computed with the same `f32` operations in the same order
//! as the C code (built with `-ffp-contract=off`), `acosf` and `qsort` come
//! from the C library, and meshes are created and released through the C
//! mesh functions (see [`c`]), so results match the C code bit for bit.
//!
//! C behaviour kept on purpose:
//! - `lod_chain_t.lods[0]` is the caller's source mesh; `lod_chain_destroy`
//!   destroys `lods[1..lod_count]` and frees the chain. Like C it indexes
//!   `lods` without a bounds check.
//! - Each generated level prints `Generated LOD ...` (or `Warning: Failed to
//!   generate LOD ...`) with the C library `printf` and the C format strings.
//! - A NaN ratio passes the range checks, as in C; the triangle target then
//!   converts to 0 (what both x86-64 and aarch64 compiled C give).
//! - A config `bool` must be 0 or 1, as for C.
//!
//! Deliberate differences from the C code (allocation failure only): the
//! internal work buffers (adjacency lists, the edge list, the collapse
//! forest, the vertex remap) are Rust vectors, so running out of memory for
//! them aborts instead of returning NULL. C also ignores a failed adjacency
//! `realloc` and carries on with a shorter list; Rust never sees one. The
//! chain, the result meshes and the copied submesh array still come from
//! the C allocator and fail the same way C does.

#![allow(
    clippy::missing_safety_doc,
    reason = "every export mirrors a C function; the C header is the contract"
)]

mod c;
#[cfg(test)]
mod tests;

use core::ffi::{c_char, c_double, c_int, c_uint, c_void};
use core::mem::size_of;
use core::ptr;

/// `LOD_MIN_TRIANGLE_AREA`.
const MIN_TRIANGLE_AREA: f32 = 1e-6;
/// `LOD_DEFAULT_FEATURE_ANGLE`.
const DEFAULT_FEATURE_ANGLE: f32 = 30.0;
/// `LOD_DEFAULT_WELD_DISTANCE`.
const DEFAULT_WELD_DISTANCE: f32 = 0.001;
/// `RAD_TO_DEG` (`180.0f / PI`; both C spellings of `PI` round to this f32).
const RAD_TO_DEG: f32 = 180.0 / core::f32::consts::PI;

/// C `Vec2`, `Vec3` and `Vec4` as they sit in memory: a 16-byte, 16-aligned
/// union (`src/engine/include/core/math/types.h`). `Vec2` uses lanes 0-1,
/// `Vec3` lanes 0-2 plus `_w`. These values are only read and written
/// through pointers, never passed by value across the FFI boundary, so the
/// SIMD member is not needed here.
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
    /// `Vec4 tangent`.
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

/// C `submesh_t`.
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
    /// Vertex array.
    pub vertices: *mut GeometryVertex,
    /// Number of vertices.
    pub vertex_count: u32,
    /// Allocated vertices.
    pub vertex_capacity: u32,
    /// Index array.
    pub indices: *mut u32,
    /// Number of indices.
    pub index_count: u32,
    /// Allocated indices.
    pub index_capacity: u32,
    /// Submesh array.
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

/// C `lod_generation_config_t` (`geometry/lod/lod_generator.h`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LodGenerationConfig {
    /// Target reduction for LODs 1-4.
    pub reduction_ratios: [f32; 4],
    /// Position, normal and UV error weights.
    pub quality_weights: [f32; 3],
    /// Skip boundary edges.
    pub preserve_boundaries: bool,
    /// Skip UV-seam edges.
    pub preserve_seams: bool,
    /// Skip sharp-feature edges.
    pub preserve_features: bool,
    /// Sharp-feature angle in degrees.
    pub feature_angle: f32,
    /// Distance under which two corners count as one (seam test).
    pub weld_distance: f32,
    /// How much of the removed vertex's normal is blended in, 0-1.
    pub normal_smoothing: f32,
}

/// C `lod_chain_t` (`geometry/lod/lod_generator.h`).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct LodChain {
    /// Mesh per LOD; `lods[0]` is the caller's source mesh.
    pub lods: [*mut Mesh; 8],
    /// Screen-coverage thresholds.
    pub switch_distances: [f32; 8],
    /// Geometric error per LOD.
    pub geometric_errors: [f32; 8],
    /// Number of LODs in the chain.
    pub lod_count: u32,
    /// Config used to generate the chain.
    pub config: LodGenerationConfig,
}

/// C `edge_collapse_t`. Sorted in place by the C library's `qsort`, so it
/// keeps the C layout (48 bytes).
#[repr(C)]
#[derive(Clone, Copy)]
struct EdgeCollapse {
    vertex1: u32,
    vertex2: u32,
    target_position: CVec,
    error: f32,
    valid: bool,
}

#[cfg(target_pointer_width = "64")]
const _: () = {
    use core::mem::{align_of, offset_of};
    assert!(size_of::<CVec>() == 16 && align_of::<CVec>() == 16);
    assert!(size_of::<GeometryVertex>() == 64);
    assert!(size_of::<MeshBounds>() == 64);
    assert!(size_of::<Submesh>() == 96);
    assert!(size_of::<MeshLod>() == 12);
    assert!(offset_of!(Mesh, vertices) == 72);
    assert!(offset_of!(Mesh, vertex_count) == 80);
    assert!(offset_of!(Mesh, indices) == 88);
    assert!(offset_of!(Mesh, index_count) == 96);
    assert!(offset_of!(Mesh, submeshes) == 104);
    assert!(offset_of!(Mesh, submesh_count) == 112);
    assert!(offset_of!(Mesh, material_ids) == 216);
    assert!(offset_of!(Mesh, material_count) == 280);
    assert!(offset_of!(Mesh, bounds) == 288);
    assert!(offset_of!(Mesh, ref_count) == 400);
    assert!(offset_of!(Mesh, last_accessed_frame) == 408);
    assert!(size_of::<Mesh>() == 416 && align_of::<Mesh>() == 16);
    assert!(size_of::<LodChain>() == 176);
    assert!(offset_of!(LodChain, switch_distances) == 64);
    assert!(offset_of!(LodChain, lod_count) == 128);
    assert!(offset_of!(LodChain, config) == 132);
};

const _: () = {
    use core::mem::offset_of;
    assert!(size_of::<LodGenerationConfig>() == 44);
    assert!(offset_of!(LodGenerationConfig, preserve_boundaries) == 28);
    assert!(offset_of!(LodGenerationConfig, feature_angle) == 32);
    assert!(size_of::<EdgeCollapse>() == 48);
    assert!(offset_of!(EdgeCollapse, target_position) == 16);
    assert!(offset_of!(EdgeCollapse, error) == 32);
    assert!(offset_of!(EdgeCollapse, valid) == 36);
};

// --- The inline vector functions of vec3_ops.h / vec2.h, same operation
// order. Results built by `vec3_create` have `_w` 0.

fn vec3(x: f32, y: f32, z: f32) -> CVec {
    CVec { e: [x, y, z, 0.0] }
}

fn vec3_add(a: CVec, b: CVec) -> CVec {
    vec3(a.e[0] + b.e[0], a.e[1] + b.e[1], a.e[2] + b.e[2])
}

fn vec3_sub(a: CVec, b: CVec) -> CVec {
    vec3(a.e[0] - b.e[0], a.e[1] - b.e[1], a.e[2] - b.e[2])
}

fn vec3_mul(v: CVec, s: f32) -> CVec {
    vec3(v.e[0] * s, v.e[1] * s, v.e[2] * s)
}

fn vec3_dot(a: CVec, b: CVec) -> f32 {
    a.e[0] * b.e[0] + a.e[1] * b.e[1] + a.e[2] * b.e[2]
}

fn vec3_cross(a: CVec, b: CVec) -> CVec {
    vec3(
        a.e[1] * b.e[2] - a.e[2] * b.e[1],
        a.e[2] * b.e[0] - a.e[0] * b.e[2],
        a.e[0] * b.e[1] - a.e[1] * b.e[0],
    )
}

fn vec3_length(v: CVec) -> f32 {
    vec3_dot(v, v).sqrt()
}

fn vec3_distance(a: CVec, b: CVec) -> f32 {
    vec3_length(vec3_sub(a, b))
}

fn vec3_normalize(v: CVec) -> CVec {
    let len = vec3_length(v);
    if len < 1e-6 {
        return vec3(0.0, 0.0, 0.0);
    }
    let inv = 1.0 / len;
    vec3(v.e[0] * inv, v.e[1] * inv, v.e[2] * inv)
}

fn vec3_lerp(a: CVec, b: CVec, t: f32) -> CVec {
    vec3_add(a, vec3_mul(vec3_sub(b, a), t))
}

fn vec2_distance(a: CVec, b: CVec) -> f32 {
    let x = a.e[0] - b.e[0];
    let y = a.e[1] - b.e[1];
    (x * x + y * y).sqrt()
}

/// `fmaxf(-1.0f, fminf(1.0f, x))`. The bounds are constants, so the only
/// cases where `fminf` / `fmaxf` leave a choice (equal signed zeros) cannot
/// occur; NaN gives 1, as in C.
fn clamp_unit(x: f32) -> f32 {
    (-1.0f32).max(1.0f32.min(x))
}

// --- Internal structures.

/// C `vertex_info_t` (the never-read `collapse_count` is left out; the
/// adjacency array is a vector).
struct VertexInfo {
    position: CVec,
    normal: CVec,
    texcoord: CVec,
    deleted: bool,
    adjacent: Vec<u32>,
}

/// `calculate_triangle_area`.
fn calculate_triangle_area(v1: CVec, v2: CVec, v3: CVec) -> f32 {
    let edge1 = vec3_sub(v2, v1);
    let edge2 = vec3_sub(v3, v1);
    vec3_length(vec3_cross(edge1, edge2)) * 0.5
}

/// `calculate_edge_error`.
fn calculate_edge_error(
    v1: &VertexInfo,
    v2: &VertexInfo,
    config: Option<&LodGenerationConfig>,
) -> f32 {
    let mut position_weight = 1.0f32;
    let mut normal_weight = 0.1f32;
    let mut uv_weight = 0.05f32;
    let distance = vec3_distance(v1.position, v2.position);
    let normal_diff = c::acosf(clamp_unit(vec3_dot(v1.normal, v2.normal)));
    let uv_diff = vec2_distance(v1.texcoord, v2.texcoord);

    if let Some(cfg) = config {
        position_weight = cfg.quality_weights[0];
        normal_weight = cfg.quality_weights[1];
        uv_weight = cfg.quality_weights[2];
    }

    distance * position_weight + normal_diff * normal_weight + uv_diff * uv_weight
}

/// `push_adjacent`: adds `idx` once.
fn push_adjacent(vertex: &mut VertexInfo, idx: u32) {
    if !vertex.adjacent.contains(&idx) {
        vertex.adjacent.push(idx);
    }
}

/// `resolve_collapse`: root of `index` in the collapse forest, with path
/// compression.
fn resolve_collapse(parent: &mut [u32], mut index: u32) -> u32 {
    let mut root = index;
    while parent[root as usize] != root {
        root = parent[root as usize];
    }
    while parent[index as usize] != root {
        let next = parent[index as usize];
        parent[index as usize] = root;
        index = next;
    }
    root
}

/// `is_sharp_feature`.
fn is_sharp_feature(v1: &VertexInfo, v2: &VertexInfo, feature_angle_deg: f32) -> bool {
    let dot = clamp_unit(vec3_dot(v1.normal, v2.normal));
    let angle_deg = c::acosf(dot) * RAD_TO_DEG;
    angle_deg > feature_angle_deg
}

/// `is_boundary_edge`: exactly one live vertex is adjacent to both ends.
fn is_boundary_edge(vertices: &[VertexInfo], v1: u32, v2: u32) -> bool {
    let shared = vertices
        .iter()
        .filter(|v| !v.deleted && v.adjacent.contains(&v1) && v.adjacent.contains(&v2))
        .count();
    shared == 1
}

/// `create_vertex_info`.
///
/// # Safety
/// `mesh` is a live mesh with `vertex_count > 0` readable vertices and, if
/// `indices` is not NULL, `index_count` readable indices.
unsafe fn create_vertex_info(mesh: &Mesh) -> Vec<VertexInfo> {
    let vc = mesh.vertex_count;
    // SAFETY: the caller guarantees the arrays.
    let src = unsafe { core::slice::from_raw_parts(mesh.vertices, vc as usize) };
    let mut vertices: Vec<VertexInfo> = src
        .iter()
        .map(|v| VertexInfo {
            position: v.position,
            normal: v.normal,
            texcoord: v.texcoord,
            deleted: false,
            adjacent: Vec::new(),
        })
        .collect();

    if mesh.indices.is_null() {
        return vertices;
    }
    // SAFETY: as above.
    let indices = unsafe { core::slice::from_raw_parts(mesh.indices, mesh.index_count as usize) };

    for tri in indices.chunks_exact(3) {
        if tri[0] >= vc || tri[1] >= vc || tri[2] >= vc {
            continue;
        }
        for j in 0..3 {
            let vertex = &mut vertices[tri[j] as usize];
            push_adjacent(vertex, tri[(j + 1) % 3]);
            push_adjacent(vertex, tri[(j + 2) % 3]);
        }
    }
    vertices
}

/// `create_edge_collapse_list`: every live edge `(i, j)` with `i < j`, in
/// adjacency order, with its error and midpoint.
fn create_edge_collapse_list(
    vertices: &[VertexInfo],
    config: Option<&LodGenerationConfig>,
) -> Vec<EdgeCollapse> {
    let vc = vertices.len();
    let mut collapses = Vec::with_capacity(vc * 8);
    for (i, vi) in vertices.iter().enumerate() {
        if vi.deleted {
            continue;
        }
        for &adjacent in &vi.adjacent {
            let a = adjacent as usize;
            if a >= vc || a <= i || vertices[a].deleted {
                continue;
            }
            collapses.push(EdgeCollapse {
                vertex1: i as u32,
                vertex2: adjacent,
                error: calculate_edge_error(vi, &vertices[a], config),
                target_position: vec3_lerp(vi.position, vertices[a].position, 0.5),
                valid: true,
            });
        }
    }
    collapses
}

/// `compare_edge_collapse`, handed to the C `qsort`.
unsafe extern "C" fn compare_edge_collapse(a: *const c_void, b: *const c_void) -> c_int {
    // SAFETY: qsort passes pointers to elements of the EdgeCollapse array.
    let (ea, eb) = unsafe {
        (
            (*a.cast::<EdgeCollapse>()).error,
            (*b.cast::<EdgeCollapse>()).error,
        )
    };
    if ea < eb {
        return -1;
    }
    if ea > eb {
        return 1;
    }
    0
}

/// `simplify_mesh_qem`.
///
/// # Safety
/// `source` is NULL or a live mesh whose arrays hold their counts.
unsafe fn simplify_mesh_qem(
    source: *const Mesh,
    target_ratio: f32,
    config: Option<&LodGenerationConfig>,
) -> *mut Mesh {
    // SAFETY: NULL checked; otherwise the caller guarantees a live mesh.
    let Some(src) = (unsafe { source.as_ref() }) else {
        return ptr::null_mut();
    };
    if src.vertices.is_null() || src.vertex_count == 0 || target_ratio >= 1.0 || target_ratio <= 0.0
    {
        return ptr::null_mut();
    }
    if src.index_count > 0 && src.indices.is_null() {
        return ptr::null_mut();
    }

    // `(u32)(count / 3 * ratio)`: the product is in [0, count) or NaN (which
    // C converts to 0 on x86-64 and aarch64, as `as` does).
    let target_triangles = ((src.index_count / 3) as f32 * target_ratio) as u32;
    let current_triangles = src.index_count / 3;

    if target_triangles >= current_triangles {
        // SAFETY: C mesh functions on a mesh they created; source arrays as
        // guaranteed by the caller.
        unsafe {
            let result = c::mesh_create(c"simplified_copy".as_ptr());
            if result.is_null() {
                return ptr::null_mut();
            }
            c::mesh_allocate_buffers(result, src.vertex_count, src.index_count);
            c::mesh_set_vertices(result, src.vertices, src.vertex_count, 0);
            c::mesh_set_indices(result, src.indices, src.index_count, 0);
            return result;
        }
    }

    let vc = src.vertex_count;
    // SAFETY: checked above: vertices non-NULL, vertex_count > 0, indices
    // non-NULL whenever index_count > 0.
    let mut vertices = unsafe { create_vertex_info(src) };
    let mut collapses = create_edge_collapse_list(&vertices, config);
    let mut collapse_parent: Vec<u32> = (0..vc).collect();

    // SAFETY: a contiguous array of `len` EdgeCollapse values.
    unsafe {
        c::qsort(
            collapses.as_mut_ptr().cast(),
            collapses.len(),
            size_of::<EdgeCollapse>(),
            compare_edge_collapse,
        );
    }

    let mut collapsed_edges = 0u32;
    let target_collapses = current_triangles - target_triangles;

    for collapse in &collapses {
        if collapsed_edges >= target_collapses {
            break;
        }
        let (i1, i2) = (collapse.vertex1, collapse.vertex2);
        if !collapse.valid
            || i1 >= vc
            || i2 >= vc
            || vertices[i1 as usize].deleted
            || vertices[i2 as usize].deleted
        {
            continue;
        }

        if config.is_some_and(|cfg| cfg.preserve_boundaries) && is_boundary_edge(&vertices, i1, i2)
        {
            continue;
        }

        let (v1, v2) = (&vertices[i1 as usize], &vertices[i2 as usize]);

        if config
            .is_some_and(|cfg| cfg.preserve_features && is_sharp_feature(v1, v2, cfg.feature_angle))
        {
            continue;
        }

        if let Some(cfg) = config.filter(|cfg| cfg.preserve_seams) {
            let weld = if cfg.weld_distance < 0.0 {
                0.0
            } else {
                cfg.weld_distance
            };
            let dist = vec3_distance(v1.position, v2.position);
            let uv_gap = vec2_distance(v1.texcoord, v2.texcoord);
            if dist <= weld && uv_gap > 1e-3 {
                continue;
            }
        }

        // v2 folds onto v1.
        let v2_normal = v2.normal;
        let v1 = &mut vertices[i1 as usize];
        v1.position = collapse.target_position;
        // `f32::clamp` tests `< 0` then `> 1` like the C ifs and keeps NaN.
        let smooth = config
            .map_or(1.0f32, |cfg| cfg.normal_smoothing)
            .clamp(0.0, 1.0);
        let blended = vec3_add(v1.normal, vec3_mul(v2_normal, smooth));
        if vec3_length(blended) > 1e-6 {
            v1.normal = vec3_normalize(blended);
        }

        collapse_parent[i2 as usize] = i1;
        vertices[i2 as usize].deleted = true;

        // Re-read v2's list each step: when v2 lists itself, the loop below
        // rewrites that list as it walks it, as in C.
        let mut j = 0;
        while j < vertices[i2 as usize].adjacent.len() {
            let adjacent = vertices[i2 as usize].adjacent[j];
            j += 1;
            if adjacent == i1 || adjacent >= vc {
                continue;
            }
            push_adjacent(&mut vertices[i1 as usize], adjacent);
            let other = &mut vertices[adjacent as usize].adjacent;
            if let Some(k) = other.iter().position(|&x| x == i2) {
                other[k] = i1;
            }
        }

        collapsed_edges += 1;
    }

    let new_vertex_count = vertices.iter().filter(|v| !v.deleted).count() as u32;

    // SAFETY: C mesh functions on the mesh they create; the buffers are
    // checked before use and sized new_vertex_count / source index_count.
    unsafe {
        let simplified = c::mesh_create(c"simplified_mesh".as_ptr());
        if simplified.is_null() {
            return ptr::null_mut();
        }
        c::mesh_allocate_buffers(simplified, new_vertex_count, src.index_count);
        let out = &mut *simplified;
        if (new_vertex_count > 0 && out.vertices.is_null())
            || (src.index_count > 0 && out.indices.is_null())
        {
            c::mesh_destroy(simplified);
            return ptr::null_mut();
        }

        let mut vertex_remap = vec![0u32; vc as usize];
        let mut vertex_index = 0u32;
        for (i, info) in vertices.iter().enumerate() {
            if info.deleted {
                vertex_remap[i] = u32::MAX;
                continue;
            }
            vertex_remap[i] = vertex_index;
            let nv = &mut *out.vertices.add(vertex_index as usize);
            nv.position = info.position;
            nv.normal = info.normal;
            nv.texcoord = info.texcoord;
            nv.tangent = (*src.vertices.add(i)).tangent;
            vertex_index += 1;
        }

        let src_indices: &[u32] = if src.index_count == 0 {
            &[]
        } else {
            core::slice::from_raw_parts(src.indices, src.index_count as usize)
        };
        let mut new_index_count = 0u32;
        for tri in src_indices.chunks_exact(3) {
            if tri[0] >= vc || tri[1] >= vc || tri[2] >= vc {
                continue;
            }
            let r0 = resolve_collapse(&mut collapse_parent, tri[0]);
            let r1 = resolve_collapse(&mut collapse_parent, tri[1]);
            let r2 = resolve_collapse(&mut collapse_parent, tri[2]);
            if r0 == r1 || r1 == r2 || r2 == r0 {
                continue;
            }
            let (i0, i1, i2) = (
                vertex_remap[r0 as usize],
                vertex_remap[r1 as usize],
                vertex_remap[r2 as usize],
            );
            if i0 == u32::MAX || i1 == u32::MAX || i2 == u32::MAX {
                continue;
            }
            let area = calculate_triangle_area(
                (*out.vertices.add(i0 as usize)).position,
                (*out.vertices.add(i1 as usize)).position,
                (*out.vertices.add(i2 as usize)).position,
            );
            if area < MIN_TRIANGLE_AREA {
                continue;
            }
            for idx in [i0, i1, i2] {
                *out.indices.add(new_index_count as usize) = idx;
                new_index_count += 1;
            }
        }

        out.vertex_count = new_vertex_count;
        out.index_count = new_index_count;

        out.submesh_count = 0;
        out.submeshes = ptr::null_mut();
        if src.submesh_count > 0 && !src.submeshes.is_null() {
            let n = src.submesh_count as usize;
            let copied = c::malloc(n * size_of::<Submesh>()).cast::<Submesh>();
            if !copied.is_null() {
                // Byte copy, like C's memcpy (padding included).
                ptr::copy_nonoverlapping(
                    src.submeshes.cast::<u8>(),
                    copied.cast::<u8>(),
                    n * size_of::<Submesh>(),
                );
                if n == 1 {
                    let s = &mut *copied;
                    s.index_start = 0;
                    s.index_count = new_index_count;
                    s.vertex_start = 0;
                    s.vertex_count = new_vertex_count;
                } else {
                    for k in 0..n {
                        let s = &mut *copied.add(k);
                        if s.index_start >= new_index_count {
                            s.index_start = 0;
                            s.index_count = 0;
                        } else if s.index_start.wrapping_add(s.index_count) > new_index_count {
                            s.index_count = new_index_count - s.index_start;
                        }
                        if s.vertex_count > new_vertex_count {
                            s.vertex_count = new_vertex_count;
                        }
                    }
                }
                out.submeshes = copied;
                out.submesh_count = src.submesh_count;
            }
        }

        let mat_count = src.material_count.min(MESH_MAX_MATERIALS as u32);
        out.material_count = mat_count;
        let m = mat_count as usize;
        out.material_ids[..m].copy_from_slice(&src.material_ids[..m]);

        c::mesh_calculate_bounds(simplified);
        simplified
    }
}

/// `lod_get_default_config`: four levels at 75/50/25/10 %, weights
/// 1 / 0.5 / 0.3, everything preserved, 30 degree features, 0.001 weld,
/// 0.5 normal smoothing.
#[unsafe(no_mangle)]
pub extern "C" fn lod_get_default_config() -> LodGenerationConfig {
    LodGenerationConfig {
        reduction_ratios: [0.75, 0.5, 0.25, 0.1],
        quality_weights: [1.0, 0.5, 0.3],
        preserve_boundaries: true,
        preserve_seams: true,
        preserve_features: true,
        feature_angle: DEFAULT_FEATURE_ANGLE,
        weld_distance: DEFAULT_WELD_DISTANCE,
        normal_smoothing: 0.5,
    }
}

/// `lod_generate_chain_advanced`: LOD 0 is `source` itself; each ratio in
/// (0, 1) (or NaN) adds one simplified level. A NULL config uses the
/// defaults. Returns NULL only for a NULL source or a failed allocation.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lod_generate_chain_advanced(
    source: *const Mesh,
    config: *const LodGenerationConfig,
) -> *mut LodChain {
    if source.is_null() {
        return ptr::null_mut();
    }
    // SAFETY: C allocator; the chain is zeroed and ours; `config` is NULL or
    // a valid config; `source` is a live mesh.
    unsafe {
        let chain = c::calloc(1, size_of::<LodChain>()).cast::<LodChain>();
        if chain.is_null() {
            return ptr::null_mut();
        }
        let defaults;
        let cfg: &LodGenerationConfig = match config.as_ref() {
            Some(cfg) => cfg,
            None => {
                defaults = lod_get_default_config();
                &defaults
            }
        };
        let ch = &mut *chain;
        ch.config = *cfg;

        ch.lods[0] = source.cast_mut();
        ch.geometric_errors[0] = 0.0;
        ch.switch_distances[0] = 1.0;
        ch.lod_count = 1;

        for &ratio in &cfg.reduction_ratios {
            if ch.lod_count as usize >= MESH_MAX_LODS {
                break;
            }
            if ratio <= 0.0 || ratio >= 1.0 {
                continue;
            }
            let lod_mesh = simplify_mesh_qem(source, ratio, Some(cfg));
            if lod_mesh.is_null() {
                c::printf(
                    c"Warning: Failed to generate LOD %u\n".as_ptr(),
                    ch.lod_count as c_uint,
                );
                continue;
            }
            let n = ch.lod_count as usize;
            ch.lods[n] = lod_mesh;

            let mut reduction_ratio = 1.0f32;
            if (*source).vertex_count > 0 {
                reduction_ratio = (*lod_mesh).vertex_count as f32 / (*source).vertex_count as f32;
            }
            ch.geometric_errors[n] = 1.0 - reduction_ratio;
            ch.switch_distances[n] = ratio;
            ch.lod_count += 1;

            c::printf(
                c"Generated LOD %u: %u vertices, %u triangles (%.1f%% of original)\n".as_ptr(),
                (ch.lod_count - 1) as c_uint,
                (*lod_mesh).vertex_count as c_uint,
                ((*lod_mesh).index_count / 3) as c_uint,
                c_double::from(reduction_ratio * 100.0),
            );
        }
        chain
    }
}

/// `lod_generate_chain`: the default config with its ratios replaced by the
/// first `min(count, 4)` caller ratios (the rest 0, so no extra levels).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lod_generate_chain(
    source: *const Mesh,
    ratios: *const f32,
    count: u32,
) -> *mut LodChain {
    if source.is_null() || ratios.is_null() || count == 0 {
        return ptr::null_mut();
    }
    let mut config = lod_get_default_config();
    let copy_count = count.min(4) as usize;
    for (i, r) in config.reduction_ratios.iter_mut().enumerate() {
        // SAFETY: the caller passes `count` readable ratios; i < copy_count
        // <= count.
        *r = if i < copy_count {
            unsafe { *ratios.add(i) }
        } else {
            0.0
        };
    }
    // SAFETY: as the caller guarantees for `source`; config is local.
    unsafe { lod_generate_chain_advanced(source, &config) }
}

/// `lod_chain_destroy`: destroys `lods[1..lod_count]` (not LOD 0, the
/// caller's mesh) and frees the chain. Like C, `lods` is indexed without a
/// bounds check.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lod_chain_destroy(chain: *mut LodChain) {
    if chain.is_null() {
        return;
    }
    // SAFETY: a chain from this module (C allocator); reads stay where C's
    // reads go.
    unsafe {
        let lods = (&raw const (*chain).lods).cast::<*mut Mesh>();
        for i in 1..(*chain).lod_count as usize {
            let mesh = lods.add(i).read();
            if !mesh.is_null() {
                c::mesh_destroy(mesh);
            }
        }
        c::free(chain.cast());
    }
}

/// `qem_simplify`: one simplified copy at `target_ratio` with the default
/// config; NULL for a NULL or empty mesh or a ratio outside (0, 1).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn qem_simplify(source: *const Mesh, target_ratio: f32) -> *mut Mesh {
    let config = lod_get_default_config();
    // SAFETY: as the caller guarantees for `source`.
    unsafe { simplify_mesh_qem(source, target_ratio, Some(&config)) }
}

/// `qem_simplify_advanced`: as [`qem_simplify`] with the caller's config
/// (NULL: no preservation, weights 1 / 0.1 / 0.05, full normal smoothing).
/// `out_error`, if not NULL, gets `1 - result vertices / source vertices`,
/// or 0 when nothing was produced.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn qem_simplify_advanced(
    source: *const Mesh,
    target_ratio: f32,
    config: *const LodGenerationConfig,
    out_error: *mut f32,
) -> *mut Mesh {
    // SAFETY: `config` is NULL or valid; `source` as the caller guarantees.
    let result = unsafe { simplify_mesh_qem(source, target_ratio, config.as_ref()) };
    // SAFETY: `out_error` is NULL or writable; non-NULL meshes are live.
    unsafe {
        if let Some(out) = out_error.as_mut() {
            *out = if !result.is_null() && !source.is_null() && (*source).vertex_count > 0 {
                1.0 - (*result).vertex_count as f32 / (*source).vertex_count as f32
            } else {
                0.0
            };
        }
    }
    result
}
