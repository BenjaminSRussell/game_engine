//! Behaviour tests for the generators. Bit-for-bit agreement with the C code
//! is checked by `tests/parity/mesh_primitives_parity_test.c`.

use super::*;
use core::ffi::CStr;

/// Releases a mesh the way `mesh_destroy` does.
unsafe fn destroy(mesh: *mut Mesh) {
    // SAFETY: `mesh` came from a generator; all four blocks are C allocations.
    unsafe {
        c::free((*mesh).vertices.cast());
        c::free((*mesh).indices.cast());
        c::free((*mesh).submeshes.cast());
        c::free(mesh.cast());
    }
}

/// Checks the common mesh invariants and returns (vertices, indices, name).
unsafe fn view<'a>(mesh: *mut Mesh) -> (&'a [GeometryVertex], &'a [u32], &'a str) {
    assert!(!mesh.is_null());
    // SAFETY: `mesh` is a live generator result.
    unsafe {
        let m = &*mesh;
        assert_eq!(m.vertex_capacity, m.vertex_count);
        assert_eq!(m.index_capacity, m.index_count);
        assert_eq!(m.submesh_count, 1);
        assert_eq!((*m.submeshes).index_count, m.index_count);
        assert_eq!((*m.submeshes).vertex_count, m.vertex_count);
        assert_eq!((*m.submeshes).index_start, 0);
        let v = core::slice::from_raw_parts(m.vertices, m.vertex_count as usize);
        let i = core::slice::from_raw_parts(m.indices, m.index_count as usize);
        for &idx in i {
            assert!(idx < m.vertex_count);
        }
        let name = CStr::from_ptr(m.name.as_ptr()).to_str().unwrap();
        (v, i, name)
    }
}

fn len3(v: &CVec) -> f32 {
    (v.e[0] * v.e[0] + v.e[1] * v.e[1] + v.e[2] * v.e[2]).sqrt()
}

#[test]
fn rejects_bad_arguments() {
    // SAFETY: plain value arguments; no mesh is returned.
    unsafe {
        assert!(mesh_create_sphere(1.0, 2).is_null());
        assert!(mesh_create_sphere(0.0, 8).is_null());
        assert!(mesh_create_sphere(-1.0, 8).is_null());
        assert!(mesh_create_cylinder(1.0, 1.0, 2).is_null());
        assert!(mesh_create_cylinder(0.0, 1.0, 4).is_null());
        assert!(mesh_create_cylinder(1.0, 0.0, 4).is_null());
        assert!(mesh_create_plane(0.0, 1.0, 1).is_null());
        assert!(mesh_create_plane(1.0, -1.0, 1).is_null());
        assert!(mesh_create_plane(1.0, 1.0, 0).is_null());
        assert!(mesh_create_cone(1.0, 1.0, 2).is_null());
        assert!(mesh_create_cone(-1.0, 1.0, 4).is_null());
        assert!(mesh_create_cone(1.0, 0.0, 4).is_null());
        assert!(mesh_create_torus(1.0, 0.25, 2, 4).is_null());
        assert!(mesh_create_torus(1.0, 0.25, 4, 2).is_null());
        assert!(mesh_create_torus(0.0, 0.25, 4, 4).is_null());
        assert!(mesh_create_torus(1.0, -0.25, 4, 4).is_null());
    }
}

#[test]
fn counts_that_overflow_u32_return_null() {
    // C wraps these counts and writes out of bounds; the port refuses them.
    // SAFETY: plain value arguments; no mesh is returned.
    unsafe {
        assert!(mesh_create_sphere(1.0, 1 << 31).is_null());
        assert!(mesh_create_sphere(1.0, 70_000).is_null());
        assert!(mesh_create_cylinder(1.0, 1.0, u32::MAX / 6 + 1).is_null());
        assert!(mesh_create_plane(1.0, 1.0, u32::MAX).is_null());
        assert!(mesh_create_plane(1.0, 1.0, 70_000).is_null());
        assert!(mesh_create_cone(1.0, 1.0, u32::MAX).is_null());
        assert!(mesh_create_torus(1.0, 0.5, u32::MAX, 3).is_null());
        assert!(mesh_create_torus(1.0, 0.5, 70_000, 70_000).is_null());
    }
}

#[test]
fn cube_layout_and_tangents() {
    // SAFETY: the mesh is viewed while live and destroyed once.
    unsafe {
        let mesh = mesh_create_cube(2.0);
        let (v, i, name) = view(mesh);
        assert_eq!(name, "Cube");
        assert_eq!((v.len(), i.len()), (24, 36));
        for face in 0..6 {
            let quad = &v[face * 4..face * 4 + 4];
            for vert in quad {
                for q in &vert.position.e[..3] {
                    assert_eq!(q.abs(), 1.0);
                }
                assert_eq!(vert.position.e[3], 0.0);
                let t = &vert.tangent;
                assert!((len3(t) - 1.0).abs() < 1e-6);
                let dot = t.e[0] * vert.normal.e[0]
                    + t.e[1] * vert.normal.e[1]
                    + t.e[2] * vert.normal.e[2];
                assert_eq!(dot, 0.0);
                assert_eq!(t.e[3], 1.0);
            }
            // The tangent runs along +U: from the BL corner to the BR corner.
            let along = vec3_sub(
                [
                    quad[1].position.e[0],
                    quad[1].position.e[1],
                    quad[1].position.e[2],
                ],
                [
                    quad[0].position.e[0],
                    quad[0].position.e[1],
                    quad[0].position.e[2],
                ],
            );
            assert_eq!(
                vec3_mul(along, 0.5),
                [
                    quad[0].tangent.e[0],
                    quad[0].tangent.e[1],
                    quad[0].tangent.e[2]
                ]
            );
        }
        assert_eq!(&i[..6], &[0, 1, 2, 0, 2, 3]);
        assert_eq!(&i[30..], &[20, 21, 22, 20, 22, 23]);
        destroy(mesh);

        // A zero-sized cube has degenerate edges: every face falls back to a
        // tangent perpendicular to its normal.
        let mesh = mesh_create_cube(0.0);
        let (v, _, _) = view(mesh);
        assert_eq!(v[0].tangent.e, [0.0, 1.0, 0.0, 1.0]);
        destroy(mesh);
    }
}

#[test]
fn sphere_vertices_lie_on_the_sphere() {
    // SAFETY: the mesh is viewed while live and destroyed once.
    unsafe {
        let mesh = mesh_create_sphere(2.0, 8);
        let (v, i, name) = view(mesh);
        assert_eq!(name, "Sphere");
        assert_eq!((v.len(), i.len()), (9 * 17, 8 * 16 * 6));
        for vert in v {
            assert!((len3(&vert.position) - 2.0).abs() < 1e-5);
            assert!((len3(&vert.normal) - 1.0).abs() < 1e-5);
            assert!((len3(&vert.tangent) - 1.0).abs() < 1e-5);
        }
        assert_eq!(v[0].texcoord.e, [0.0, 0.0, 0.0, 0.0]);
        destroy(mesh);
    }
}

#[test]
fn cylinder_plane_cone_torus_shapes() {
    // SAFETY: each mesh is viewed while live and destroyed once.
    unsafe {
        let mesh = mesh_create_cylinder(1.0, 2.0, 6);
        let (v, i, name) = view(mesh);
        assert_eq!(name, "Cylinder");
        assert_eq!((v.len(), i.len()), (14, 72));
        assert_eq!(v[12].position.e, [0.0, -1.0, 0.0, 0.0]);
        assert_eq!(v[13].position.e, [0.0, 1.0, 0.0, 0.0]);
        assert_eq!(&i[36..39], &[13, 3, 1]);
        assert_eq!(&i[54..57], &[12, 0, 2]);
        destroy(mesh);

        let mesh = mesh_create_plane(4.0, 2.0, 2);
        let (v, i, name) = view(mesh);
        assert_eq!(name, "Plane");
        assert_eq!((v.len(), i.len()), (9, 24));
        assert_eq!(v[0].position.e, [-2.0, 0.0, -1.0, 0.0]);
        assert_eq!(v[8].position.e, [2.0, 0.0, 1.0, 0.0]);
        assert_eq!(v[4].texcoord.e[..2], [0.5, 0.5]);
        assert_eq!(&i[..6], &[0, 3, 1, 1, 3, 4]);
        destroy(mesh);

        let mesh = mesh_create_cone(1.0, 3.0, 4);
        let (v, i, name) = view(mesh);
        assert_eq!(name, "Cone");
        assert_eq!((v.len(), i.len()), (6, 24));
        for vert in &v[..4] {
            assert!((len3(&vert.normal) - 1.0).abs() < 1e-6);
            assert!((vert.normal.e[1] - core::f32::consts::FRAC_1_SQRT_2).abs() < 1e-6);
        }
        assert_eq!(v[4].position.e, [0.0, 3.0, 0.0, 0.0]);
        assert_eq!(&i[..3], &[0, 1, 4]);
        assert_eq!(&i[12..15], &[5, 1, 0]);
        destroy(mesh);

        let mesh = mesh_create_torus(1.0, 0.25, 8, 6);
        let (v, i, name) = view(mesh);
        assert_eq!(name, "Torus");
        assert_eq!((v.len(), i.len()), (9 * 7, 8 * 6 * 6));
        for vert in v {
            let p = &vert.position.e;
            let ring = (p[0] * p[0] + p[2] * p[2]).sqrt() - 1.0;
            assert!(((ring * ring + p[1] * p[1]).sqrt() - 0.25).abs() < 1e-5);
            assert!((len3(&vert.normal) - 1.0).abs() < 1e-5);
        }
        destroy(mesh);
    }
}

#[test]
fn nan_radius_passes_the_guard_like_c() {
    // `radius <= 0.0f` is false for NaN, so C builds a NaN sphere.
    // SAFETY: the mesh is viewed while live and destroyed once.
    unsafe {
        let mesh = mesh_create_sphere(f32::NAN, 3);
        let (v, _, _) = view(mesh);
        assert!(v[0].position.e[0].is_nan());
        destroy(mesh);
    }
}
