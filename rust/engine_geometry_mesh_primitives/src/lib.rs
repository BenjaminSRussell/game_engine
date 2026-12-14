//! The procedural mesh generators from `src/engine/geometry/mesh_primitives.c`,
//! ported to Rust. Every export keeps its C name and ABI
//! (`src/engine/geometry/mesh_primitives.h`): `mesh_create_cube`,
//! `mesh_create_sphere`, `mesh_create_cylinder`, `mesh_create_plane`,
//! `mesh_create_cone` and `mesh_create_torus`.
//!
//! Each generator returns a `calloc`ed `mesh_t` whose vertex, index and
//! submesh arrays are `calloc`ed too, so callers keep releasing it with
//! `free` (or `mesh_destroy`). Every value is computed with the same `f32`
//! operations in the same order as the C code, and `sinf` / `cosf` come from
//! the C library (see [`c`]), so the meshes match the C ones bit for bit.
//!
//! Deliberate differences from the C code (all where C has undefined
//! behaviour):
//! - A vertex, index or submesh array that `calloc` fails to allocate makes
//!   the generator free what it allocated and return NULL. C stores the NULL
//!   pointer and then writes through it.
//! - A vertex or index count that does not fit in `u32` (for example a sphere
//!   with 2^31 segments) returns NULL. C wraps the count, allocates the
//!   wrapped size and writes past the end of the arrays.
//! - The 8 bytes after `texcoord.y` (the `Vec2` union's padding up to its
//!   SIMD member) are written as zero. C copies whatever its `Vec2`
//!   temporary held there; nothing reads them.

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

/// `EPSILON` from `src/engine/include/common.h`.
const EPSILON: f32 = 0.000_001;
/// `PI` from `src/engine/include/common.h` (`3.14159265359f`).
#[allow(
    clippy::approx_constant,
    clippy::excessive_precision,
    reason = "C's PI literal; it rounds to the same f32 as core::f32::consts::PI, but this keeps the C spelling"
)]
const PI: f32 = 3.141_592_653_59;

/// C `Vec2`, `Vec3` and `Vec4` as they sit in memory: a 16-byte, 16-aligned
/// union (`src/engine/include/core/math/types.h`). `Vec2` uses lanes 0-1,
/// `Vec3` lanes 0-2 plus the `_w` lane, which the C code always sets to 0.
/// These values are only read and written through pointers, never passed by
/// value across the FFI boundary, so the SIMD member is not needed here.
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
    /// Vertex array (`calloc`ed).
    pub vertices: *mut GeometryVertex,
    /// Number of vertices.
    pub vertex_count: u32,
    /// Allocated vertices.
    pub vertex_capacity: u32,
    /// Index array (`calloc`ed).
    pub indices: *mut u32,
    /// Number of indices.
    pub index_count: u32,
    /// Allocated indices.
    pub index_capacity: u32,
    /// Submesh array (`calloc`ed).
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
    assert!(size_of::<MeshLod>() == 12);
    assert!(offset_of!(Mesh, vertices) == 72);
    assert!(offset_of!(Mesh, indices) == 88);
    assert!(offset_of!(Mesh, submeshes) == 104);
    assert!(offset_of!(Mesh, submesh_count) == 112);
    assert!(offset_of!(Mesh, bounds) == 288);
    assert!(offset_of!(Mesh, last_accessed_frame) == 408);
    assert!(size_of::<Mesh>() == 416 && align_of::<Mesh>() == 16);
};

// --- Vec3 helpers: the inline functions of vec3_ops.h, same operation order.

type V3 = [f32; 3];

fn vec3_sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn vec3_mul(v: V3, s: f32) -> V3 {
    [v[0] * s, v[1] * s, v[2] * s]
}

fn vec3_dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn vec3_cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn vec3_length(v: V3) -> f32 {
    vec3_dot(v, v).sqrt()
}

fn vec3_normalize(v: V3) -> V3 {
    let len = vec3_length(v);
    if len < 1e-6 {
        return [0.0, 0.0, 0.0];
    }
    let inv = 1.0 / len;
    [v[0] * inv, v[1] * inv, v[2] * inv]
}

fn v2(x: f32, y: f32) -> CVec {
    CVec {
        e: [x, y, 0.0, 0.0],
    }
}

fn v3(x: f32, y: f32, z: f32) -> CVec {
    CVec { e: [x, y, z, 0.0] }
}

fn v4(x: f32, y: f32, z: f32, w: f32) -> CVec {
    CVec { e: [x, y, z, w] }
}

/// `triangle_tangent`: tangent of one triangle from its positions and UVs
/// (Lengyel), orthogonalised against `normal`; `w` is the handedness.
/// Degenerate UVs or a tangent parallel to the normal fall back to a unit
/// vector perpendicular to the normal.
fn triangle_tangent(
    p0: V3,
    p1: V3,
    p2: V3,
    uv0: [f32; 2],
    uv1: [f32; 2],
    uv2: [f32; 2],
    normal: V3,
) -> CVec {
    let e1 = vec3_sub(p1, p0);
    let e2 = vec3_sub(p2, p0);
    let du1 = uv1[0] - uv0[0];
    let dv1 = uv1[1] - uv0[1];
    let du2 = uv2[0] - uv0[0];
    let dv2 = uv2[1] - uv0[1];
    let det = du1 * dv2 - du2 * dv1;

    if det.abs() > EPSILON {
        let r = 1.0 / det;
        let t = vec3_mul(vec3_sub(vec3_mul(e1, dv2), vec3_mul(e2, dv1)), r);
        let b = vec3_mul(vec3_sub(vec3_mul(e2, du1), vec3_mul(e1, du2)), r);
        let ortho = vec3_sub(t, vec3_mul(normal, vec3_dot(normal, t)));
        if vec3_length(ortho) > EPSILON {
            let ortho = vec3_normalize(ortho);
            let w = if vec3_dot(vec3_cross(normal, ortho), b) < 0.0 {
                -1.0
            } else {
                1.0
            };
            return v4(ortho[0], ortho[1], ortho[2], w);
        }
    }

    let axis = if normal[0].abs() < 0.9 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let t = vec3_normalize(vec3_cross(normal, axis));
    v4(t[0], t[1], t[2], 1.0)
}

// --- Allocation

/// A freshly allocated mesh plus views of its arrays.
struct Allocated<'a> {
    mesh: *mut Mesh,
    vertices: &'a mut [GeometryVertex],
    indices: &'a mut [u32],
}

/// `mesh_allocate`: a zeroed mesh with `vertex_count` vertices,
/// `index_count` indices and one submesh covering them. NULL when any
/// allocation fails (C only checks the mesh itself; see the crate docs).
unsafe fn mesh_allocate<'a>(vertex_count: u32, index_count: u32) -> Option<Allocated<'a>> {
    // SAFETY: plain C allocations; every pointer is checked before use.
    unsafe {
        let mesh = c::calloc(1, size_of::<Mesh>()).cast::<Mesh>();
        if mesh.is_null() {
            return None;
        }
        let vertices =
            c::calloc(vertex_count as usize, size_of::<GeometryVertex>()).cast::<GeometryVertex>();
        let indices = c::calloc(index_count as usize, size_of::<u32>()).cast::<u32>();
        let submeshes = c::calloc(1, size_of::<Submesh>()).cast::<Submesh>();
        if (vertex_count != 0 && vertices.is_null())
            || (index_count != 0 && indices.is_null())
            || submeshes.is_null()
        {
            c::free(vertices.cast());
            c::free(indices.cast());
            c::free(submeshes.cast());
            c::free(mesh.cast());
            return None;
        }

        let m = &mut *mesh;
        m.vertex_count = vertex_count;
        m.vertex_capacity = vertex_count;
        m.vertices = vertices;
        m.index_count = index_count;
        m.index_capacity = index_count;
        m.indices = indices;
        m.submesh_count = 1;
        m.submeshes = submeshes;
        (*submeshes).index_count = index_count;
        (*submeshes).vertex_count = vertex_count;

        let vertices = if vertex_count == 0 {
            &mut []
        } else {
            core::slice::from_raw_parts_mut(vertices, vertex_count as usize)
        };
        let indices = if index_count == 0 {
            &mut []
        } else {
            core::slice::from_raw_parts_mut(indices, index_count as usize)
        };
        Some(Allocated {
            mesh,
            vertices,
            indices,
        })
    }
}

/// `strncpy(mesh->name, name, 63)`: the name is short and the mesh zeroed,
/// so this copies the bytes and leaves the rest NUL.
unsafe fn set_name(mesh: *mut Mesh, name: &[u8]) {
    // SAFETY: `mesh` is a live mesh from `mesh_allocate`; `name` is < 63 bytes.
    unsafe {
        ptr::copy_nonoverlapping(
            name.as_ptr(),
            (*mesh).name.as_mut_ptr().cast::<u8>(),
            name.len(),
        )
    };
}

/// `a * b` for vertex / index counts; `None` where C's `u32` math wraps.
fn mul(a: u32, b: u32) -> Option<u32> {
    a.checked_mul(b)
}

/// `a + b` for vertex / index counts; `None` where C's `u32` math wraps.
fn add(a: u32, b: u32) -> Option<u32> {
    a.checked_add(b)
}

/// Sphere `(sectors, vertex_count, index_count)`.
fn sphere_counts(segments: u32) -> Option<(u32, u32, u32)> {
    let sectors = mul(segments, 2)?;
    let vertex_count = mul(add(segments, 1)?, add(sectors, 1)?)?;
    let index_count = mul(mul(segments, sectors)?, 6)?;
    Some((sectors, vertex_count, index_count))
}

/// Cylinder `(vertex_count, index_count)`.
fn cylinder_counts(segments: u32) -> Option<(u32, u32)> {
    Some((
        add(mul(segments, 2)?, 2)?,
        add(mul(segments, 6)?, mul(segments, 6)?)?,
    ))
}

/// Plane `(vertices_per_side, vertex_count, index_count)`.
fn plane_counts(subdivisions: u32) -> Option<(u32, u32, u32)> {
    let side = add(subdivisions, 1)?;
    Some((
        side,
        mul(side, side)?,
        mul(mul(subdivisions, subdivisions)?, 6)?,
    ))
}

/// Torus `(vertex_count, index_count)`.
fn torus_counts(major_segments: u32, minor_segments: u32) -> Option<(u32, u32)> {
    Some((
        mul(add(major_segments, 1)?, add(minor_segments, 1)?)?,
        mul(mul(major_segments, minor_segments)?, 6)?,
    ))
}

/// Writes the two triangles of a grid quad, as the sphere, plane and torus
/// generators lay them out.
fn quad(indices: &mut [u32], i_idx: &mut usize, tri: [u32; 6]) {
    indices[*i_idx..*i_idx + 6].copy_from_slice(&tri);
    *i_idx += 6;
}

// --- Exports

/// `mesh_create_cube`: a cube of edge `size` centred on the origin, 24
/// vertices (4 per face) and 36 indices, with per-face tangents.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mesh_create_cube(size: f32) -> *mut Mesh {
    // SAFETY: allocation and pointers handled by `mesh_allocate`.
    let Some(a) = (unsafe { mesh_allocate(24, 36) }) else {
        return ptr::null_mut();
    };

    let h = size * 0.5;
    let p: [V3; 8] = [
        [-h, -h, h],
        [h, -h, h],
        [h, h, h],
        [-h, h, h],
        [-h, -h, -h],
        [h, -h, -h],
        [h, h, -h],
        [-h, h, -h],
    ];
    let n: [V3; 6] = [
        [0.0, 0.0, 1.0],
        [0.0, 0.0, -1.0],
        [0.0, 1.0, 0.0],
        [0.0, -1.0, 0.0],
        [1.0, 0.0, 0.0],
        [-1.0, 0.0, 0.0],
    ];
    // (normal index, vertex indices BL, BR, TR, TL), CCW.
    let faces: [(usize, [usize; 4]); 6] = [
        (0, [0, 1, 2, 3]),
        (1, [5, 4, 7, 6]),
        (2, [3, 2, 6, 7]),
        (3, [4, 5, 1, 0]),
        (4, [1, 5, 6, 2]),
        (5, [4, 0, 3, 7]),
    ];
    let uv: [[f32; 2]; 4] = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];

    let mut v_ptr = 0usize;
    let mut i_ptr = 0usize;
    for (n_idx, v_idx) in faces {
        let normal = n[n_idx];
        let tangent = triangle_tangent(
            p[v_idx[0]],
            p[v_idx[1]],
            p[v_idx[2]],
            uv[0],
            uv[1],
            uv[2],
            normal,
        );
        for k in 0..4 {
            let q = p[v_idx[k]];
            a.vertices[v_ptr + k] = GeometryVertex {
                position: v3(q[0], q[1], q[2]),
                normal: v3(normal[0], normal[1], normal[2]),
                texcoord: v2(uv[k][0], uv[k][1]),
                tangent,
            };
        }
        let b = v_ptr as u32;
        a.indices[i_ptr..i_ptr + 6].copy_from_slice(&[b, b + 1, b + 2, b, b + 2, b + 3]);
        v_ptr += 4;
        i_ptr += 6;
    }

    // SAFETY: `a.mesh` is the live mesh.
    unsafe { set_name(a.mesh, b"Cube") };
    a.mesh
}

/// `mesh_create_sphere`: a UV sphere with `segments` rings and
/// `2 * segments` sectors. NULL when `segments < 3` or `radius <= 0`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mesh_create_sphere(radius: f32, segments: u32) -> *mut Mesh {
    if segments < 3 || radius <= 0.0 {
        return ptr::null_mut();
    }
    let rings = segments;
    let Some((sectors, vertex_count, index_count)) = sphere_counts(segments) else {
        return ptr::null_mut();
    };
    // SAFETY: allocation and pointers handled by `mesh_allocate`.
    let Some(a) = (unsafe { mesh_allocate(vertex_count, index_count) }) else {
        return ptr::null_mut();
    };

    let rr = 1.0 / rings as f32;
    let ss = 1.0 / sectors as f32;
    let mut v_idx = 0usize;
    for r in 0..=rings {
        for s in 0..=sectors {
            let y = c::sinf(-PI * 0.5 + PI * r as f32 * rr);
            let x = c::cosf(2.0 * PI * s as f32 * ss) * c::sinf(PI * r as f32 * rr);
            let z = c::sinf(2.0 * PI * s as f32 * ss) * c::sinf(PI * r as f32 * rr);

            let mut t = [-z, 0.0f32, x];
            let tangent_length = (t[0] * t[0] + t[2] * t[2]).sqrt();
            if tangent_length > EPSILON {
                t[0] /= tangent_length;
                t[2] /= tangent_length;
            } else {
                t = [1.0, 0.0, 0.0];
            }
            a.vertices[v_idx] = GeometryVertex {
                position: v3(x * radius, y * radius, z * radius),
                normal: v3(x, y, z),
                texcoord: v2(s as f32 * ss, r as f32 * rr),
                tangent: v4(t[0], t[1], t[2], 1.0),
            };
            v_idx += 1;
        }
    }

    let mut i_idx = 0usize;
    for r in 0..rings {
        for s in 0..sectors {
            let cur_row = r * (sectors + 1);
            let next_row = (r + 1) * (sectors + 1);
            let cur = cur_row + s;
            let next = cur_row + s + 1;
            let cur_next_row = next_row + s;
            let next_next_row = next_row + s + 1;
            quad(
                a.indices,
                &mut i_idx,
                [cur, cur_next_row, next, next, cur_next_row, next_next_row],
            );
        }
    }

    // SAFETY: `a.mesh` is the live mesh.
    unsafe { set_name(a.mesh, b"Sphere") };
    a.mesh
}

/// `mesh_create_cylinder`: `segments` side quads plus top and bottom caps
/// around two centre vertices. NULL when `segments < 3`, `radius <= 0` or
/// `height <= 0`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mesh_create_cylinder(
    radius: f32,
    height: f32,
    segments: u32,
) -> *mut Mesh {
    if segments < 3 || radius <= 0.0 || height <= 0.0 {
        return ptr::null_mut();
    }
    let Some((vertex_count, index_count)) = cylinder_counts(segments) else {
        return ptr::null_mut();
    };
    // SAFETY: allocation and pointers handled by `mesh_allocate`.
    let Some(a) = (unsafe { mesh_allocate(vertex_count, index_count) }) else {
        return ptr::null_mut();
    };

    let half_height = height * 0.5;
    let mut v_idx = 0usize;
    for i in 0..segments {
        let angle = 2.0 * PI * i as f32 / segments as f32;
        let x = c::cosf(angle) * radius;
        let z = c::sinf(angle) * radius;
        let u = i as f32 / segments as f32;

        a.vertices[v_idx] = GeometryVertex {
            position: v3(x, -half_height, z),
            normal: v3(x / radius, 0.0, z / radius),
            texcoord: v2(u, 0.0),
            tangent: v4(-z / radius, 0.0, x / radius, 1.0),
        };
        v_idx += 1;
        a.vertices[v_idx] = GeometryVertex {
            position: v3(x, half_height, z),
            normal: v3(x / radius, 0.0, z / radius),
            texcoord: v2(u, 1.0),
            tangent: v4(-z / radius, 0.0, x / radius, 1.0),
        };
        v_idx += 1;
    }

    a.vertices[v_idx] = GeometryVertex {
        position: v3(0.0, -half_height, 0.0),
        normal: v3(0.0, -1.0, 0.0),
        texcoord: v2(0.5, 0.5),
        tangent: v4(1.0, 0.0, 0.0, 1.0),
    };
    let bottom_center_idx = v_idx as u32;
    v_idx += 1;
    a.vertices[v_idx] = GeometryVertex {
        position: v3(0.0, half_height, 0.0),
        normal: v3(0.0, 1.0, 0.0),
        texcoord: v2(0.5, 0.5),
        tangent: v4(1.0, 0.0, 0.0, 1.0),
    };
    let top_center_idx = v_idx as u32;

    let mut i_idx = 0usize;
    for i in 0..segments {
        let next = (i + 1) % segments;
        let bottom_idx = i * 2;
        let top_idx = bottom_idx + 1;
        let next_bottom_idx = next * 2;
        let next_top_idx = next_bottom_idx + 1;
        quad(
            a.indices,
            &mut i_idx,
            [
                bottom_idx,
                next_bottom_idx,
                top_idx,
                top_idx,
                next_bottom_idx,
                next_top_idx,
            ],
        );
    }
    for i in 0..segments {
        let next = (i + 1) % segments;
        a.indices[i_idx..i_idx + 3].copy_from_slice(&[top_center_idx, next * 2 + 1, i * 2 + 1]);
        i_idx += 3;
    }
    for i in 0..segments {
        let next = (i + 1) % segments;
        a.indices[i_idx..i_idx + 3].copy_from_slice(&[bottom_center_idx, i * 2, next * 2]);
        i_idx += 3;
    }

    // SAFETY: `a.mesh` is the live mesh.
    unsafe { set_name(a.mesh, b"Cylinder") };
    a.mesh
}

/// `mesh_create_plane`: a `width` x `depth` grid in the XZ plane facing +Y,
/// `subdivisions` quads per side. NULL when `width <= 0`, `depth <= 0` or
/// `subdivisions == 0`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mesh_create_plane(width: f32, depth: f32, subdivisions: u32) -> *mut Mesh {
    if width <= 0.0 || depth <= 0.0 || subdivisions == 0 {
        return ptr::null_mut();
    }
    let Some((vertices_per_side, vertex_count, index_count)) = plane_counts(subdivisions) else {
        return ptr::null_mut();
    };
    // SAFETY: allocation and pointers handled by `mesh_allocate`.
    let Some(a) = (unsafe { mesh_allocate(vertex_count, index_count) }) else {
        return ptr::null_mut();
    };

    let half_width = width * 0.5;
    let half_depth = depth * 0.5;
    let sub = subdivisions as f32;
    let mut v_idx = 0usize;
    for z in 0..vertices_per_side {
        for x in 0..vertices_per_side {
            let px = x as f32 / sub * width - half_width;
            let pz = z as f32 / sub * depth - half_depth;
            a.vertices[v_idx] = GeometryVertex {
                position: v3(px, 0.0, pz),
                normal: v3(0.0, 1.0, 0.0),
                texcoord: v2(x as f32 / sub, z as f32 / sub),
                tangent: v4(1.0, 0.0, 0.0, 1.0),
            };
            v_idx += 1;
        }
    }

    let mut i_idx = 0usize;
    for z in 0..subdivisions {
        for x in 0..subdivisions {
            let top_left = z * vertices_per_side + x;
            let top_right = top_left + 1;
            let bottom_left = (z + 1) * vertices_per_side + x;
            let bottom_right = bottom_left + 1;
            quad(
                a.indices,
                &mut i_idx,
                [
                    top_left,
                    bottom_left,
                    top_right,
                    top_right,
                    bottom_left,
                    bottom_right,
                ],
            );
        }
    }

    // SAFETY: `a.mesh` is the live mesh.
    unsafe { set_name(a.mesh, b"Plane") };
    a.mesh
}

/// `mesh_create_cone`: a base ring of `segments` vertices, a tip at
/// `height` and a base centre. NULL when `segments < 3`, `radius <= 0` or
/// `height <= 0`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mesh_create_cone(radius: f32, height: f32, segments: u32) -> *mut Mesh {
    if segments < 3 || radius <= 0.0 || height <= 0.0 {
        return ptr::null_mut();
    }
    let Some((vertex_count, index_count)) = add(segments, 2).zip(mul(segments, 6)) else {
        return ptr::null_mut();
    };
    // SAFETY: allocation and pointers handled by `mesh_allocate`.
    let Some(a) = (unsafe { mesh_allocate(vertex_count, index_count) }) else {
        return ptr::null_mut();
    };

    let mut v_idx = 0usize;
    for i in 0..segments {
        let angle = 2.0 * PI * i as f32 / segments as f32;
        let x = c::cosf(angle) * radius;
        let z = c::sinf(angle) * radius;
        a.vertices[v_idx] = GeometryVertex {
            position: v3(x, 0.0, z),
            // Normalised below, as in C.
            normal: v3(x, radius, z),
            texcoord: v2(i as f32 / segments as f32, 0.0),
            tangent: v4(-z, 0.0, x, 1.0),
        };
        v_idx += 1;
    }

    a.vertices[v_idx] = GeometryVertex {
        position: v3(0.0, height, 0.0),
        normal: v3(0.0, 1.0, 0.0),
        texcoord: v2(0.5, 1.0),
        tangent: v4(1.0, 0.0, 0.0, 1.0),
    };
    let tip_idx = v_idx as u32;
    v_idx += 1;
    a.vertices[v_idx] = GeometryVertex {
        position: v3(0.0, 0.0, 0.0),
        normal: v3(0.0, -1.0, 0.0),
        texcoord: v2(0.5, 0.5),
        tangent: v4(1.0, 0.0, 0.0, 1.0),
    };
    let base_center_idx = v_idx as u32;

    for vertex in &mut a.vertices[..segments as usize] {
        let n = &mut vertex.normal.e;
        let length = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        if length > EPSILON {
            n[0] /= length;
            n[1] /= length;
            n[2] /= length;
        }
    }

    let mut i_idx = 0usize;
    for i in 0..segments {
        let next = (i + 1) % segments;
        a.indices[i_idx..i_idx + 3].copy_from_slice(&[i, next, tip_idx]);
        i_idx += 3;
    }
    for i in 0..segments {
        let next = (i + 1) % segments;
        a.indices[i_idx..i_idx + 3].copy_from_slice(&[base_center_idx, next, i]);
        i_idx += 3;
    }

    // SAFETY: `a.mesh` is the live mesh.
    unsafe { set_name(a.mesh, b"Cone") };
    a.mesh
}

/// `mesh_create_torus`: a torus around +Y with `major_segments` x
/// `minor_segments` quads (seam vertices duplicated). NULL when either
/// segment count is below 3 or either radius is `<= 0`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mesh_create_torus(
    major_radius: f32,
    minor_radius: f32,
    major_segments: u32,
    minor_segments: u32,
) -> *mut Mesh {
    if major_segments < 3 || minor_segments < 3 || major_radius <= 0.0 || minor_radius <= 0.0 {
        return ptr::null_mut();
    }
    let Some((vertex_count, index_count)) = torus_counts(major_segments, minor_segments) else {
        return ptr::null_mut();
    };
    // SAFETY: allocation and pointers handled by `mesh_allocate`.
    let Some(a) = (unsafe { mesh_allocate(vertex_count, index_count) }) else {
        return ptr::null_mut();
    };

    let mut v_idx = 0usize;
    for i in 0..=major_segments {
        let u = 2.0 * PI * i as f32 / major_segments as f32;
        for j in 0..=minor_segments {
            let v = 2.0 * PI * j as f32 / minor_segments as f32;
            let cos_u = c::cosf(u);
            let sin_u = c::sinf(u);
            let cos_v = c::cosf(v);
            let sin_v = c::sinf(v);

            let x = (major_radius + minor_radius * cos_v) * cos_u;
            let y = minor_radius * sin_v;
            let z = (major_radius + minor_radius * cos_v) * sin_u;

            let ctp = [x - major_radius * cos_u, y, z - major_radius * sin_u];
            let length = (ctp[0] * ctp[0] + ctp[1] * ctp[1] + ctp[2] * ctp[2]).sqrt();
            let normal = if length > EPSILON {
                v3(ctp[0] / length, ctp[1] / length, ctp[2] / length)
            } else {
                v3(1.0, 0.0, 0.0)
            };

            let t = [-sin_u, 0.0f32, cos_u];
            let length = (t[0] * t[0] + t[2] * t[2]).sqrt();
            let tangent = if length > EPSILON {
                v4(t[0] / length, t[1] / length, t[2] / length, 1.0)
            } else {
                v4(1.0, 0.0, 0.0, 1.0)
            };

            a.vertices[v_idx] = GeometryVertex {
                position: v3(x, y, z),
                normal,
                texcoord: v2(
                    i as f32 / major_segments as f32,
                    j as f32 / minor_segments as f32,
                ),
                tangent,
            };
            v_idx += 1;
        }
    }

    let mut i_idx = 0usize;
    for i in 0..major_segments {
        for j in 0..minor_segments {
            let cur_row = i * (minor_segments + 1);
            let next_row = (i + 1) * (minor_segments + 1);
            let cur = cur_row + j;
            let next = cur_row + j + 1;
            let cur_next_row = next_row + j;
            let next_next_row = next_row + j + 1;
            quad(
                a.indices,
                &mut i_idx,
                [cur, cur_next_row, next, next, cur_next_row, next_next_row],
            );
        }
    }

    // SAFETY: `a.mesh` is the live mesh.
    unsafe { set_name(a.mesh, b"Torus") };
    a.mesh
}
