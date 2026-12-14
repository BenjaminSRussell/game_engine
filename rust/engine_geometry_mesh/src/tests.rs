//! Behaviour tests. Bit-for-bit agreement with the C code is checked by
//! `tests/parity/geometry_mesh_parity_test.c`.

use super::*;
use core::ffi::CStr;

fn vtx(p: [f32; 3], uv: [f32; 2]) -> GeometryVertex {
    GeometryVertex {
        position: CVec {
            e: [p[0], p[1], p[2], 0.0],
        },
        texcoord: CVec {
            e: [uv[0], uv[1], 0.0, 0.0],
        },
        ..GeometryVertex::default()
    }
}

/// A unit quad in the XY plane (two CCW triangles seen from +Z).
unsafe fn quad() -> *mut Mesh {
    let v = [
        vtx([0.0, 0.0, 0.0], [0.0, 0.0]),
        vtx([1.0, 0.0, 0.0], [1.0, 0.0]),
        vtx([1.0, 1.0, 0.0], [1.0, 1.0]),
        vtx([0.0, 1.0, 0.0], [0.0, 1.0]),
    ];
    let i = [0u32, 1, 2, 0, 2, 3];
    // SAFETY: fresh mesh, arrays sized for the copies.
    unsafe {
        let m = mesh_create(c"quad".as_ptr());
        mesh_allocate_buffers(m, 4, 6);
        mesh_set_vertices(m, v.as_ptr(), 4, 0);
        mesh_set_indices(m, i.as_ptr(), 6, 0);
        m
    }
}

#[test]
fn create_names_ids_and_refcount() {
    // SAFETY: meshes are created and destroyed here.
    unsafe {
        let long = c"0123456789012345678901234567890123456789012345678901234567890123456789";
        let a = mesh_create(long.as_ptr());
        let b = mesh_create(ptr::null());
        assert_eq!(CStr::from_ptr((*a).name.as_ptr()).to_bytes().len(), 63);
        assert_eq!((*b).name[0], 0);
        assert_eq!((*b).id, (*a).id.wrapping_add(1));
        assert_eq!((*a).ref_count, 1);

        (*a).ref_count = 2;
        mesh_destroy(a);
        assert_eq!((*a).ref_count, 1);
        mesh_destroy(a);
        mesh_destroy(b);
        mesh_destroy(ptr::null_mut());
    }
}

#[test]
fn buffers_respect_capacity() {
    // SAFETY: the mesh lives for the whole test.
    unsafe {
        let m = quad();
        assert_eq!(((*m).vertex_count, (*m).index_count), (4, 6));
        let extra = [7u32; 2];
        mesh_set_indices(m, extra.as_ptr(), 2, 5); // 5 + 2 > 6
        assert_eq!((*m).index_count, 6);
        mesh_set_indices(m, extra.as_ptr(), 1, u32::MAX); // wraps in C
        assert_eq!((*m).index_count, 6);
        mesh_set_indices(m, extra.as_ptr(), 1, 1);
        assert_eq!(*(*m).indices.add(1), 7);
        assert_eq!((*m).index_count, 6);

        mesh_allocate_buffers(m, 2, 0);
        assert_eq!(
            ((*m).vertex_count, (*m).vertex_capacity, (*m).index_count),
            (0, 2, 0)
        );
        mesh_destroy(m);
    }
}

#[test]
fn submeshes_and_materials() {
    // SAFETY: the mesh lives for the whole test.
    unsafe {
        let m = quad();
        let s = Submesh {
            index_count: 6,
            vertex_count: 4,
            material_index: 3,
            ..Submesh::default()
        };
        mesh_add_submesh(m, s);
        mesh_add_submesh(
            m,
            Submesh {
                index_start: 3,
                index_count: 3,
                ..s
            },
        );
        assert_eq!((*m).submesh_count, 2);
        assert_eq!((*(*m).submeshes.add(1)).index_start, 3);
        assert!(mesh_validate(m));

        mesh_add_submesh(
            m,
            Submesh {
                material_index: 16,
                ..s
            },
        );
        assert!(!mesh_validate(m));
        mesh_clear_submeshes(m);
        assert!((*m).submeshes.is_null());
        assert!(mesh_validate(m));

        mesh_set_material(m, 5, 42);
        mesh_set_material(m, 16, 1);
        assert_eq!((*m).material_ids[5], 42);
        assert_eq!((*m).material_count, 6);
        mesh_set_material(m, 2, 9);
        assert_eq!((*m).material_count, 6);
        mesh_destroy(m);
    }
}

#[test]
fn validate_catches_bad_indices() {
    // SAFETY: the mesh lives for the whole test.
    unsafe {
        let m = quad();
        assert!(mesh_validate(m));
        *(*m).indices.add(4) = 4;
        assert!(!mesh_validate(m));
        assert!(!mesh_validate(ptr::null()));
        let e = mesh_create(c"empty".as_ptr());
        assert!(mesh_validate(e));
        mesh_print_stats(m);
        mesh_print_stats(ptr::null());
        assert!(!mesh_upload(m));
        mesh_unload(m);
        mesh_destroy(e);
        mesh_destroy(m);
    }
}

#[test]
fn bounds_normals_tangents() {
    // SAFETY: the mesh lives for the whole test.
    unsafe {
        let m = quad();
        mesh_calculate_bounds(m);
        let b = (*m).bounds;
        assert_eq!(b.min.e[..3], [0.0, 0.0, 0.0]);
        assert_eq!(b.max.e[..3], [1.0, 1.0, 0.0]);
        assert_eq!(b.sphere_center.e[..3], [0.5, 0.5, 0.0]);
        assert_eq!(b.sphere_radius, 0.5f32.sqrt());

        mesh_calculate_normals(m);
        mesh_calculate_tangents(m);
        for i in 0..4 {
            let v = *(*m).vertices.add(i);
            assert_eq!(v.normal.e, [0.0, 0.0, 1.0, 0.0]);
            // n x t and t x n are opposite, so C's handedness test is -1.
            assert_eq!(v.tangent.e, [1.0, 0.0, 0.0, -1.0]);
        }

        // An isolated vertex gets the default normal (0, 1, 0).
        mesh_allocate_buffers(m, 4, 3);
        let v = [vtx([0.0; 3], [0.0; 2]); 4];
        mesh_set_vertices(m, v.as_ptr(), 4, 0);
        let i = [0u32, 1, 2];
        mesh_set_indices(m, i.as_ptr(), 3, 0);
        mesh_calculate_normals(m);
        assert_eq!((*(*m).vertices.add(3)).normal.e, [0.0, 1.0, 0.0, 0.0]);
        mesh_destroy(m);
    }
}
