//! Behaviour tests. Bit-for-bit agreement with the C code is checked by
//! `tests/parity/rendering_mesh_parity_test.c`.

use super::*;

fn empty_mesh() -> Mesh {
    Mesh {
        vertices: ptr::null_mut(),
        vertex_count: 7,
        vertex_capacity: 7,
        indices: ptr::null_mut(),
        index_count: 7,
        index_capacity: 7,
        vao: 1,
        vbo: 2,
        ebo: 3,
        material: ptr::null_mut(),
        is_uploaded: true,
    }
}

#[test]
fn init_allocates_zeroed_arrays_and_free_resets() {
    let mut m = empty_mesh();
    // SAFETY: m is a live Mesh; arrays come from mesh_init.
    unsafe {
        mesh_init(&mut m, 5, 9);
        assert_eq!((m.vertex_count, m.vertex_capacity), (0, 5));
        assert_eq!((m.index_count, m.index_capacity), (0, 9));
        assert_eq!((m.vao, m.vbo, m.ebo), (0, 0, 0));
        assert!(!m.is_uploaded);
        assert!(!m.vertices.is_null() && !m.indices.is_null());
        let v = core::slice::from_raw_parts(m.vertices, 5);
        assert!(v.iter().all(|x| *x == Vertex::default()));
        let i = core::slice::from_raw_parts(m.indices, 9);
        assert!(i.iter().all(|&x| x == 0));

        m.vao = 4;
        m.vertex_count = 2;
        m.is_uploaded = true;
        mesh_free(&mut m);
        assert!(m.vertices.is_null() && m.indices.is_null());
        assert_eq!((m.vertex_count, m.vertex_capacity), (0, 0));
        assert_eq!((m.index_count, m.index_capacity), (0, 0));
        assert!(!m.is_uploaded);
        assert_eq!(m.vao, 4, "mesh_free leaves the GPU handles alone");
    }
}

#[test]
fn init_with_zero_capacity_leaves_arrays_null() {
    let mut m = empty_mesh();
    // SAFETY: m is a live Mesh.
    unsafe {
        mesh_init(&mut m, 0, 0);
        assert!(m.vertices.is_null() && m.indices.is_null());
        mesh_free(&mut m);
        mesh_init(ptr::null_mut(), 1, 1);
        mesh_free(ptr::null_mut());
        mesh_optimize_vertex_cache(ptr::null_mut());
    }
}

/// Runs the optimiser on a mesh with these indices.
fn optimize(vertex_count: u32, indices: &[u32]) -> Vec<u32> {
    let mut idx = indices.to_vec();
    let mut m = empty_mesh();
    m.vertex_count = vertex_count;
    m.indices = idx.as_mut_ptr();
    m.index_count = idx.len() as u32;
    // SAFETY: m points at idx, which outlives the call.
    unsafe { mesh_optimize_vertex_cache(&mut m) };
    idx
}

fn triangles(indices: &[u32]) -> Vec<[u32; 3]> {
    let mut t: Vec<[u32; 3]> = indices.chunks(3).map(|c| [c[0], c[1], c[2]]).collect();
    t.sort_unstable();
    t
}

/// A `n` x `n` quad grid, triangles listed in a scrambled order.
fn scrambled_grid(n: u32) -> (u32, Vec<u32>) {
    let mut tris = Vec::new();
    for y in 0..n {
        for x in 0..n {
            let a = y * (n + 1) + x;
            let b = a + 1;
            let c = a + n + 1;
            let d = c + 1;
            tris.push([a, b, d]);
            tris.push([a, d, c]);
        }
    }
    let len = tris.len();
    for i in 0..len {
        tris.swap(i, (i * 7919 + 13) % len);
    }
    ((n + 1) * (n + 1), tris.concat())
}

/// Average cache misses per triangle with a FIFO cache of `size` entries.
fn acmr(indices: &[u32], size: usize) -> f32 {
    let mut fifo: Vec<u32> = Vec::new();
    let mut misses = 0u32;
    for &v in indices {
        if !fifo.contains(&v) {
            misses += 1;
            fifo.push(v);
            if fifo.len() > size {
                fifo.remove(0);
            }
        }
    }
    misses as f32 / (indices.len() / 3) as f32
}

#[test]
fn reorder_keeps_every_triangle_and_its_winding() {
    let (vc, idx) = scrambled_grid(12);
    let out = optimize(vc, &idx);
    assert_ne!(out, idx);
    assert_eq!(triangles(&out), triangles(&idx));
    assert!(
        acmr(&out, 16) < acmr(&idx, 16),
        "the reorder improves cache use"
    );
}

#[test]
fn single_triangle_and_degenerate_triangles() {
    assert_eq!(optimize(3, &[2, 0, 1]), [2, 0, 1]);
    let idx = [0, 0, 0, 1, 1, 2, 2, 1, 0, 3, 3, 3];
    let out = optimize(4, &idx);
    assert_eq!(triangles(&out), triangles(&idx));
}

#[test]
fn invalid_meshes_are_left_unchanged() {
    // Not whole triangles, an index out of range, no vertices, too few indices.
    assert_eq!(optimize(4, &[0, 1, 2, 3]), [0, 1, 2, 3]);
    assert_eq!(optimize(3, &[0, 1, 2, 2, 1, 3]), [0, 1, 2, 2, 1, 3]);
    assert_eq!(optimize(0, &[0, 0, 0]), [0, 0, 0]);
    assert_eq!(optimize(2, &[0, 1]), [0, 1]);
    let mut m = empty_mesh();
    // SAFETY: indices is NULL, which the function checks first.
    unsafe { mesh_optimize_vertex_cache(&mut m) };
    assert_eq!(m.index_count, 7);
}

#[test]
fn vertex_score_matches_forsyth_constants() {
    assert_eq!(vertex_score(5, 0), -1.0);
    assert_eq!(vertex_score(-1, 4), 1.0);
    assert_eq!(vertex_score(0, 1), 2.75);
    assert_eq!(vertex_score(3, 1), 4.0);
}
