use super::*;
use std::ffi::CStr;
use std::sync::Mutex;

/// The tests share the C library's `rand` state (global in glibc), so the
/// ones that simulate run one at a time.
static RAND_LOCK: Mutex<()> = Mutex::new(());

struct Instance {
    mesh: String,
    pos: [f32; 4],
    scale: [f32; 4],
    rot: f32,
}

static CAPTURED: Mutex<Vec<Instance>> = Mutex::new(Vec::new());

unsafe extern "C" fn capture(mesh: *const c_char, pos: Vec3, scale: Vec3, rot: f32) {
    // SAFETY: the spawner passes its NUL-terminated mesh path; the union
    // members are plain floats.
    let inst = unsafe {
        Instance {
            mesh: CStr::from_ptr(mesh).to_string_lossy().into_owned(),
            pos: pos.e,
            scale: scale.e,
            rot,
        }
    };
    CAPTURED.lock().unwrap().push(inst);
}

fn make_type(mesh: &str, density: f32) -> FoliageType {
    // SAFETY: all-zero is a valid FoliageType.
    let mut t: FoliageType = unsafe { core::mem::zeroed() };
    for (d, s) in t.mesh_path.iter_mut().zip(mesh.bytes()) {
        *d = s as c_char;
    }
    t.density = density;
    t.min_scale = 1.0;
    t.max_scale = 1.0;
    t.lock_scale_xy = true;
    t.max_slope = 90.0;
    t.min_height = -1000.0;
    t.max_height = 1000.0;
    t
}

fn run(spawner: *mut ProceduralFoliageSpawner) -> Vec<Instance> {
    CAPTURED.lock().unwrap().clear();
    // SAFETY: live spawner, valid callback.
    unsafe { foliage_spawner_simulate(spawner, 0, Some(capture)) };
    core::mem::take(&mut *CAPTURED.lock().unwrap())
}

fn free(spawner: *mut ProceduralFoliageSpawner) {
    unsafe extern "C" {
        fn free(p: *mut c_void);
    }
    // SAFETY: `spawner` came from `calloc`.
    unsafe { free(spawner.cast()) };
}

#[test]
fn create_sets_defaults() {
    // SAFETY: plain calls on a fresh spawner.
    unsafe {
        let s = foliage_spawner_create();
        assert!(!s.is_null());
        assert_eq!((*s).type_count, 0);
        assert_eq!((*s).random_seed, 12345);
        assert_eq!((*s).tile_size, 64);
        assert_eq!((*s).width, 100.0);
        assert_eq!((*s).length, 100.0);
        assert!((*s).get_height.is_none() && (*s).get_normal.is_none());
        free(s);
    }
}

#[test]
fn add_type_caps_at_max_and_ignores_null() {
    // SAFETY: plain calls on a fresh spawner.
    unsafe {
        foliage_spawner_add_type(ptr::null_mut(), make_type("x", 1.0));
        let s = foliage_spawner_create();
        for i in 0..MAX_FOLIAGE_TYPES + 3 {
            foliage_spawner_add_type(s, make_type(&format!("t{i}"), 1.0));
        }
        assert_eq!((*s).type_count as usize, MAX_FOLIAGE_TYPES);
        assert_eq!((*s).types[31].mesh_path[1] as u8, b'3');
        free(s);
    }
}

#[test]
fn flat_plane_places_density_times_area_inside_rect() {
    let _g = RAND_LOCK.lock().unwrap();
    // SAFETY: plain calls on a fresh spawner.
    unsafe {
        let s = foliage_spawner_create();
        (*s).width = 8.0;
        (*s).length = 4.0;
        (*s).origin = vec3(10.0, 0.0, -5.0);
        let mut t = make_type("grass", 0.5);
        t.random_yaw = true;
        t.lock_scale_xy = false;
        t.min_scale = 0.5;
        t.max_scale = 2.0;
        foliage_spawner_add_type(s, t);
        let out = run(s);
        assert_eq!(out.len(), 16);
        for i in &out {
            assert_eq!(i.mesh, "grass");
            assert!(i.pos[0] >= 10.0 && i.pos[0] <= 18.0);
            assert!(i.pos[2] >= -5.0 && i.pos[2] <= -1.0);
            assert_eq!(i.pos[1], 0.0);
            assert_eq!(i.pos[3], 0.0);
            assert!(i.scale[0] >= 0.5 && i.scale[0] <= 2.0);
            assert!(i.scale[1] >= 0.5 && i.scale[1] <= 2.0);
            assert_eq!(i.scale[0], i.scale[2]);
            assert!(i.rot >= 0.0 && i.rot <= 360.0);
        }
        // Same seed, same placements.
        let again = run(s);
        assert!(
            out.iter()
                .zip(&again)
                .all(|(a, b)| a.pos == b.pos && a.rot == b.rot)
        );
        free(s);
    }
}

#[test]
fn flat_plane_rejects_when_zero_is_outside_height_range() {
    let _g = RAND_LOCK.lock().unwrap();
    // SAFETY: plain calls on a fresh spawner.
    unsafe {
        let s = foliage_spawner_create();
        let mut t = make_type("rock", 0.01);
        t.min_height = 1.0;
        foliage_spawner_add_type(s, t);
        assert!(run(s).is_empty());
        free(s);
    }
}

unsafe extern "C" fn height_x(x: f32, _z: f32, _ud: *mut c_void) -> f32 {
    x
}

unsafe extern "C" fn normal_steep_left(x: f32, _z: f32, out: *mut Vec3, _ud: *mut c_void) {
    // Flat for x >= 50, 60 degrees for x < 50.
    let y = if x >= 50.0 { 1.0 } else { 0.5 };
    // SAFETY: the spawner passes a writable normal.
    unsafe { *out = vec3(0.0, y, 0.0) };
}

#[test]
fn terrain_height_and_slope_constraints() {
    let _g = RAND_LOCK.lock().unwrap();
    // SAFETY: plain calls on a fresh spawner.
    unsafe {
        let s = foliage_spawner_create();
        (*s).get_height = Some(height_x);
        (*s).get_normal = Some(normal_steep_left);
        let mut t = make_type("tree", 0.002);
        t.max_slope = 30.0;
        t.max_height = 90.0;
        foliage_spawner_add_type(s, t);
        let out = run(s);
        assert_eq!(out.len(), 20);
        for i in &out {
            assert!(i.pos[0] >= 50.0 && i.pos[0] <= 90.0);
            assert_eq!(i.pos[1], i.pos[0]);
        }
        // Only one provider set: flat-plane fallback, any x.
        (*s).get_normal = None;
        let out = run(s);
        assert_eq!(out.len(), 20);
        assert!(out.iter().all(|i| i.pos[1] == 0.0));
        free(s);
    }
}

#[test]
fn null_arguments_do_nothing() {
    // SAFETY: NULL spawner and NULL callback are both early returns.
    unsafe {
        foliage_spawner_simulate(ptr::null_mut(), 0, Some(capture));
        let s = foliage_spawner_create();
        foliage_spawner_simulate(s, 0, None);
        free(s);
    }
}
