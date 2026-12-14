//! The scenarios of `tests/lod_generator_test.c`, run against the port.
//! `src/engine/geometry/mesh.c` is not linked here, so this module defines
//! test copies of the mesh functions the generator calls (same behaviour for
//! everything the generator relies on).

use super::*;
use core::sync::atomic::{AtomicU32, Ordering};

static NEXT_ID: AtomicU32 = AtomicU32::new(1);

#[unsafe(no_mangle)]
unsafe extern "C" fn mesh_create(name: *const c_char) -> *mut Mesh {
    // SAFETY: zeroed C allocation of one mesh; `name` is a C string or NULL.
    unsafe {
        let mesh = c::calloc(1, size_of::<Mesh>()).cast::<Mesh>();
        if mesh.is_null() {
            return mesh;
        }
        if !name.is_null() {
            let mut i = 0;
            while i < 63 && *name.add(i) != 0 {
                (*mesh).name[i] = *name.add(i);
                i += 1;
            }
        }
        (*mesh).id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        (*mesh).ref_count = 1;
        mesh
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn mesh_destroy(mesh: *mut Mesh) {
    // SAFETY: a mesh from `mesh_create`.
    unsafe {
        if mesh.is_null() {
            return;
        }
        if (*mesh).ref_count > 0 {
            (*mesh).ref_count -= 1;
            if (*mesh).ref_count > 0 {
                return;
            }
        }
        c::free((*mesh).vertices.cast());
        c::free((*mesh).indices.cast());
        c::free((*mesh).submeshes.cast());
        c::free(mesh.cast());
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn mesh_allocate_buffers(mesh: *mut Mesh, vertex_count: u32, index_count: u32) {
    // SAFETY: a mesh from `mesh_create`.
    unsafe {
        let m = &mut *mesh;
        c::free(m.vertices.cast());
        c::free(m.indices.cast());
        m.vertices = c::calloc(vertex_count as usize, size_of::<GeometryVertex>()).cast();
        m.indices = c::calloc(index_count as usize, 4).cast();
        m.vertex_capacity = vertex_count;
        m.vertex_count = 0;
        m.index_capacity = index_count;
        m.index_count = 0;
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn mesh_set_vertices(
    mesh: *mut Mesh,
    vertices: *const GeometryVertex,
    count: u32,
    offset: u32,
) {
    if vertices.is_null() || count == 0 {
        return;
    }
    // SAFETY: capacity checked; `vertices` holds `count` values.
    unsafe {
        let m = &mut *mesh;
        assert!(offset + count <= m.vertex_capacity);
        ptr::copy_nonoverlapping(vertices, m.vertices.add(offset as usize), count as usize);
        m.vertex_count = m.vertex_count.max(offset + count);
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn mesh_set_indices(
    mesh: *mut Mesh,
    indices: *const u32,
    count: u32,
    offset: u32,
) {
    if indices.is_null() || count == 0 {
        return;
    }
    // SAFETY: capacity checked; `indices` holds `count` values.
    unsafe {
        let m = &mut *mesh;
        assert!(offset + count <= m.index_capacity);
        ptr::copy_nonoverlapping(indices, m.indices.add(offset as usize), count as usize);
        m.index_count = m.index_count.max(offset + count);
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn mesh_calculate_bounds(mesh: *mut Mesh) {
    // SAFETY: a mesh with `vertex_count` vertices.
    unsafe {
        let m = &mut *mesh;
        if m.vertex_count == 0 {
            return;
        }
        let verts = core::slice::from_raw_parts(m.vertices, m.vertex_count as usize);
        m.bounds.min = verts[0].position;
        m.bounds.max = verts[0].position;
        for v in &verts[1..] {
            for k in 0..3 {
                if v.position.e[k] < m.bounds.min.e[k] {
                    m.bounds.min.e[k] = v.position.e[k];
                }
                if v.position.e[k] > m.bounds.max.e[k] {
                    m.bounds.max.e[k] = v.position.e[k];
                }
            }
        }
    }
}

/// A geometry vertex.
#[allow(clippy::too_many_arguments, reason = "mirrors the C test's vtx()")]
fn vtx(x: f32, y: f32, z: f32, nx: f32, ny: f32, nz: f32, u: f32, v: f32) -> GeometryVertex {
    GeometryVertex {
        position: vec3(x, y, z),
        normal: vec3(nx, ny, nz),
        texcoord: CVec {
            e: [u, v, 0.0, 0.0],
        },
        tangent: CVec::default(),
    }
}

fn make_mesh(verts: &[GeometryVertex], indices: &[u32]) -> *mut Mesh {
    // SAFETY: the test mesh functions above.
    unsafe {
        let mesh = mesh_create(c"lod_src".as_ptr());
        mesh_allocate_buffers(mesh, verts.len() as u32, indices.len() as u32);
        mesh_set_vertices(mesh, verts.as_ptr(), verts.len() as u32, 0);
        mesh_set_indices(mesh, indices.as_ptr(), indices.len() as u32, 0);
        mesh
    }
}

fn verts_of(mesh: *const Mesh) -> &'static [GeometryVertex] {
    // SAFETY: a live test mesh.
    unsafe { core::slice::from_raw_parts((*mesh).vertices, (*mesh).vertex_count as usize) }
}

fn indices_of(mesh: *const Mesh) -> &'static [u32] {
    // SAFETY: a live test mesh.
    unsafe {
        if (*mesh).index_count == 0 {
            return &[];
        }
        core::slice::from_raw_parts((*mesh).indices, (*mesh).index_count as usize)
    }
}

fn near(p: CVec, x: f32, y: f32, z: f32) -> bool {
    (p.e[0] - x).abs() <= 1e-3 && (p.e[1] - y).abs() <= 1e-3 && (p.e[2] - z).abs() <= 1e-3
}

fn has_position(mesh: *const Mesh, x: f32, y: f32, z: f32) -> bool {
    verts_of(mesh).iter().any(|v| near(v.position, x, y, z))
}

fn triangle_uses_position(mesh: *const Mesh, x: f32, y: f32, z: f32) -> bool {
    let verts = verts_of(mesh);
    indices_of(mesh)
        .iter()
        .any(|&i| near(verts[i as usize].position, x, y, z))
}

fn expect_clean(mesh: *const Mesh) {
    let verts = verts_of(mesh);
    let idx = indices_of(mesh);
    assert_eq!(idx.len() % 3, 0);
    for t in idx.chunks_exact(3) {
        assert!(t.iter().all(|&i| (i as usize) < verts.len()));
        assert!(t[0] != t[1] && t[1] != t[2] && t[0] != t[2]);
    }
}

fn make_strip() -> *mut Mesh {
    let verts = [
        vtx(0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 1.0),
        vtx(1.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.5, 1.0),
        vtx(2.0, 1.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0),
        vtx(0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0),
        vtx(1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.5, 0.0),
        vtx(2.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0),
    ];
    let mesh = make_mesh(&verts, &[0, 3, 1, 1, 3, 4, 1, 4, 2, 2, 4, 5]);
    // SAFETY: a live test mesh; the submesh comes from the C allocator.
    unsafe {
        let sub = c::calloc(1, size_of::<Submesh>()).cast::<Submesh>();
        (*sub).index_count = 12;
        (*sub).vertex_count = 6;
        (*mesh).submeshes = sub;
        (*mesh).submesh_count = 1;
        (*mesh).material_ids[0] = 7;
        (*mesh).material_count = 1;
    }
    mesh
}

#[allow(clippy::too_many_arguments, reason = "mirrors the C test")]
fn make_two_islands(
    short_len: f32,
    long_len: f32,
    bnx: f32,
    bny: f32,
    bnz: f32,
    bu: f32,
    bv: f32,
) -> *mut Mesh {
    let verts = [
        vtx(0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0),
        vtx(short_len, 0.0, 0.0, bnx, bny, bnz, bu, bv),
        vtx(0.0, 3.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0),
        vtx(10.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0),
        vtx(10.0 + long_len, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0),
        vtx(10.0, 3.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0),
    ];
    make_mesh(&verts, &[0, 1, 2, 3, 4, 5])
}

fn open_config() -> LodGenerationConfig {
    let mut config = lod_get_default_config();
    config.preserve_boundaries = false;
    config.preserve_seams = false;
    config.preserve_features = false;
    config.quality_weights = [1.0, 0.0, 0.0];
    config.normal_smoothing = 1.0;
    config
}

#[test]
fn layout_matches_c() {
    assert_eq!(size_of::<LodGenerationConfig>(), 44);
    assert_eq!(size_of::<EdgeCollapse>(), 48);
}

#[test]
fn null_and_range() {
    let strip = make_strip();
    let ratios = [0.5f32];
    let mut err = 42.0f32;
    let config = lod_get_default_config();
    assert_eq!(config.reduction_ratios, [0.75, 0.5, 0.25, 0.1]);
    assert!(config.preserve_boundaries);
    assert_eq!(config.quality_weights[0], 1.0);
    // SAFETY: valid or NULL arguments throughout.
    unsafe {
        assert!(lod_generate_chain(ptr::null(), ratios.as_ptr(), 1).is_null());
        assert!(lod_generate_chain(strip, ptr::null(), 1).is_null());
        assert!(lod_generate_chain(strip, ratios.as_ptr(), 0).is_null());
        assert!(lod_generate_chain_advanced(ptr::null(), &config).is_null());
        assert!(qem_simplify(ptr::null(), 0.5).is_null());
        for r in [0.0, 1.0, -0.2, 1.5] {
            assert!(qem_simplify(strip, r).is_null());
        }
        assert!(qem_simplify_advanced(ptr::null(), 0.5, &config, &mut err).is_null());
        assert_eq!(err, 0.0);
        lod_chain_destroy(ptr::null_mut());
        mesh_destroy(strip);
    }
}

#[test]
fn collapse_remaps_incident_triangle() {
    let strip = make_strip();
    let config = lod_get_default_config();
    let mut err = -1.0f32;
    // SAFETY: live meshes.
    unsafe {
        let lod = qem_simplify_advanced(strip, 0.8, &config, &mut err);
        assert!(!lod.is_null());
        assert_eq!((*strip).index_count, 12);
        assert_eq!((*lod).index_count / 3, 2);
        assert_eq!((*lod).vertex_count, 5);
        assert!(has_position(lod, 1.0, 0.5, 0.0));
        assert!(triangle_uses_position(lod, 2.0, 0.0, 0.0));
        assert!(!triangle_uses_position(lod, 1.0, 0.0, 0.0));
        assert!(err > 0.15 && err < 0.18);
        assert_eq!((*lod).material_count, 1);
        assert_eq!((*lod).material_ids[0], 7);
        assert_eq!((*lod).submesh_count, 1);
        assert_eq!((*(*lod).submeshes).index_start, 0);
        assert_eq!((*(*lod).submeshes).index_count, (*lod).index_count);
        assert!((*lod).bounds.max.e[0] >= 1.9);
        expect_clean(lod);
        mesh_destroy(lod);
        mesh_destroy(strip);
    }
}

#[test]
fn chain_uses_only_requested_ratios() {
    let strip = make_strip();
    // SAFETY: live meshes and chains.
    unsafe {
        let chain = lod_generate_chain(strip, [0.8f32].as_ptr(), 1);
        assert!(!chain.is_null());
        let ch = &*chain;
        assert_eq!(ch.lod_count, 2);
        assert_eq!(ch.lods[0], strip);
        assert_eq!(ch.geometric_errors[0], 0.0);
        assert_eq!(ch.switch_distances[0], 1.0);
        assert_eq!(ch.switch_distances[1], 0.8);
        assert!(triangle_uses_position(ch.lods[1], 2.0, 0.0, 0.0));
        assert!(ch.geometric_errors[1] > 0.0);
        lod_chain_destroy(chain);
        assert_eq!((*strip).index_count, 12);

        let chain = lod_generate_chain(strip, [0.8f32, 0.5].as_ptr(), 2);
        assert_eq!((*chain).lod_count, 3);
        lod_chain_destroy(chain);

        let chain = lod_generate_chain(strip, [0.8f32, 0.0, 2.0].as_ptr(), 3);
        assert_eq!((*chain).lod_count, 2);
        lod_chain_destroy(chain);

        let chain = lod_generate_chain_advanced(strip, ptr::null());
        assert_eq!((*chain).lod_count, 5);
        assert_eq!((*chain).config, lod_get_default_config());
        lod_chain_destroy(chain);
        mesh_destroy(strip);
    }
}

#[test]
fn quality_weights_and_features() {
    let mut config = open_config();
    let mut err = -1.0f32;
    // SAFETY: live meshes.
    unsafe {
        let islands = make_two_islands(0.05, 0.5, 1.0, 0.0, 0.0, 0.0, 0.0);
        let lod = qem_simplify_advanced(islands, 0.5, &config, &mut err);
        assert!(!has_position(lod, 0.05, 0.0, 0.0));
        assert!(has_position(lod, 10.5, 0.0, 0.0));
        assert!(err > 0.0);
        mesh_destroy(lod);
        mesh_destroy(islands);

        config.quality_weights[1] = 10.0;
        let islands = make_two_islands(0.05, 0.5, 1.0, 0.0, 0.0, 0.0, 0.0);
        let lod = qem_simplify_advanced(islands, 0.5, &config, ptr::null_mut());
        assert!(has_position(lod, 0.05, 0.0, 0.0));
        assert!(has_position(lod, 10.25, 0.0, 0.0));
        assert!(!has_position(lod, 10.5, 0.0, 0.0));
        mesh_destroy(lod);
        mesh_destroy(islands);

        let mut config = open_config();
        config.preserve_features = true;
        config.feature_angle = 30.0;
        let islands = make_two_islands(0.05, 0.5, 1.0, 0.0, 0.0, 0.0, 0.0);
        let lod = qem_simplify_advanced(islands, 0.5, &config, ptr::null_mut());
        assert!(has_position(lod, 0.05, 0.0, 0.0));
        assert!(!has_position(lod, 10.5, 0.0, 0.0));
        mesh_destroy(lod);
        mesh_destroy(islands);
    }
}

#[test]
fn seams_and_normal_smoothing() {
    let mut config = open_config();
    config.preserve_seams = true;
    config.weld_distance = 0.001;
    // SAFETY: live meshes.
    unsafe {
        let islands = make_two_islands(0.0001, 0.4, 0.0, 1.0, 0.0, 0.8, 0.2);
        let lod = qem_simplify_advanced(islands, 0.5, &config, ptr::null_mut());
        assert!(has_position(lod, 0.0001, 0.0, 0.0));
        assert!(has_position(lod, 10.2, 0.0, 0.0));
        assert!(!has_position(lod, 10.4, 0.0, 0.0));
        mesh_destroy(lod);
        mesh_destroy(islands);

        for (smooth, ny, nz) in [
            (0.0f32, 1.0f32, 0.0f32),
            (
                1.0,
                core::f32::consts::FRAC_1_SQRT_2,
                core::f32::consts::FRAC_1_SQRT_2,
            ),
        ] {
            let mut config = open_config();
            config.normal_smoothing = smooth;
            let islands = make_two_islands(0.1, 2.0, 0.0, 0.0, 1.0, 0.0, 0.0);
            let lod = qem_simplify_advanced(islands, 0.5, &config, ptr::null_mut());
            let survivor = verts_of(lod)
                .iter()
                .find(|v| near(v.position, 0.05, 0.0, 0.0))
                .expect("survivor present");
            assert!(near(survivor.normal, 0.0, ny, nz));
            mesh_destroy(lod);
            mesh_destroy(islands);
        }
    }
}

#[test]
fn out_of_range_index_is_skipped() {
    let mesh = make_mesh(&[vtx(0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0)], &[9, 9, 9]);
    // SAFETY: live meshes.
    unsafe {
        let lod = qem_simplify(mesh, 0.5);
        assert!(!lod.is_null());
        assert_eq!((*lod).index_count, 0);
        assert_eq!((*lod).vertex_count, 1);
        expect_clean(lod);
        mesh_destroy(lod);
        mesh_destroy(mesh);
    }
}

#[test]
fn equal_errors_keep_qsort_order() {
    // A 4x4 grid has many edges with the same error; whatever order qsort
    // leaves them in, the result must still be a clean mesh.
    let mut verts = Vec::new();
    for y in 0..4 {
        for x in 0..4 {
            verts.push(vtx(x as f32, y as f32, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0));
        }
    }
    let mut idx = Vec::new();
    for y in 0..3u32 {
        for x in 0..3u32 {
            let a = y * 4 + x;
            idx.extend_from_slice(&[a, a + 4, a + 1, a + 1, a + 4, a + 5]);
        }
    }
    let mesh = make_mesh(&verts, &idx);
    // SAFETY: live meshes.
    unsafe {
        let lod = qem_simplify_advanced(mesh, 0.5, ptr::null(), ptr::null_mut());
        assert!(!lod.is_null());
        assert!((*lod).vertex_count < 16);
        expect_clean(lod);
        mesh_destroy(lod);
        mesh_destroy(mesh);
    }
}
