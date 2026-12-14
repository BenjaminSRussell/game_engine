//! Port of `tests/unit/ecs/ecs_world_state_test.c`, plus checks for queries,
//! component removal and id reuse.
//!
//! The ECS calls the C logger, which this test binary does not link, so a
//! stub stands in for it and counts calls by level. The stub reads only the
//! fixed arguments, so declaring it without the variadic tail is safe on
//! every platform this runs on.

use core::ffi::{c_char, c_int, c_void};
use std::ffi::CString;
use std::ptr;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};

use super::*;

static LOG_INFO_CALLS: AtomicU32 = AtomicU32::new(0);
static LOG_ERROR_CALLS: AtomicU32 = AtomicU32::new(0);

#[unsafe(no_mangle)]
extern "C" fn unified_logger_log(
    level: c_int,
    _category: c_int,
    _file: *const c_char,
    _line: c_int,
    _function: *const c_char,
    _format: *const c_char,
) {
    match level {
        2 => LOG_INFO_CALLS.fetch_add(1, Ordering::SeqCst),
        4 => LOG_ERROR_CALLS.fetch_add(1, Ordering::SeqCst),
        _ => 0,
    };
}

/// `g_ecs_world` and the logger counters are process-wide, so the tests run
/// one at a time.
static SERIAL: Mutex<()> = Mutex::new(());

fn serial() -> std::sync::MutexGuard<'static, ()> {
    SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
struct Position {
    x: f32,
    y: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
struct Health {
    hp: i32,
}

fn cstr(s: &str) -> CString {
    CString::new(s).unwrap()
}

/// A file path under the system temp directory, removed on drop.
struct TempPath(std::path::PathBuf, CString);

impl TempPath {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("engine_ecs_{}_{name}", std::process::id()));
        let c = cstr(path.to_str().unwrap());
        Self(path, c)
    }
}

impl Drop for TempPath {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

unsafe fn register(world: *mut World) -> (ECSComponentID, ECSComponentID) {
    let p = cstr("Position");
    let h = cstr("Health");
    // SAFETY: live world; names are copied by the registry.
    unsafe {
        (
            ecs_register_component_simple(world, p.as_ptr(), size_of::<Position>() as u32),
            ecs_register_component_simple(world, h.as_ptr(), size_of::<Health>() as u32),
        )
    }
}

unsafe fn add<T>(world: *mut World, e: Entity, id: ECSComponentID, value: &T) -> bool {
    // SAFETY: `value` is a live T of the registered size.
    unsafe { ecs_add_component(world, e, id, ptr::from_ref(value).cast()) }
}

unsafe fn get<T: Copy>(world: *mut World, e: Entity, id: ECSComponentID) -> Option<T> {
    // SAFETY: the component was registered with size_of::<T>().
    unsafe {
        let p = ecs_get_component(world, e, id).cast::<T>();
        (!p.is_null()).then(|| p.read_unaligned())
    }
}

#[test]
fn archetype_count_tracks_component_sets() {
    let _g = serial();
    // SAFETY: one world, used and destroyed here.
    unsafe {
        let world = ecs_world_create(ptr::null());
        let (position, health) = register(world);
        assert_eq!(ecs_world_get_stats(world).archetype_count, 1);

        let a = ecs_create_entity(world);
        let pa = Position { x: 1.0, y: 1.0 };
        assert!(add(world, a, position, &pa));
        assert_eq!(ecs_world_get_stats(world).archetype_count, 2);

        let b = ecs_create_entity(world);
        assert!(add(world, b, position, &pa));
        assert_eq!(
            ecs_world_get_stats(world).archetype_count,
            2,
            "same set reuses its archetype"
        );

        assert!(add(world, a, health, &Health { hp: 10 }));
        assert_eq!(ecs_world_get_stats(world).archetype_count, 3);
        ecs_world_destroy(world);
    }
}

#[test]
fn save_load_round_trip_restores_entities() {
    let _g = serial();
    let path = TempPath::new("round_trip.bin");
    // SAFETY: worlds created and destroyed here.
    unsafe {
        let source = ecs_world_create(ptr::null());
        let (position, health) = register(source);
        let e1 = ecs_create_entity(source);
        assert!(add(source, e1, position, &Position { x: 1.0, y: 2.0 }));
        assert!(add(source, e1, health, &Health { hp: 50 }));
        let e2 = ecs_create_entity(source);
        assert!(add(source, e2, position, &Position { x: 3.0, y: 4.0 }));
        let e3 = ecs_create_entity(source);
        let e4 = ecs_create_entity(source);
        assert!(add(source, e4, health, &Health { hp: 9 }));
        ecs_destroy_entity(source, e4);

        assert!(ecs_world_save(source, path.1.as_ptr()));
        ecs_world_destroy(source);

        let loaded = ecs_world_create(ptr::null());
        let (position, health) = register(loaded);
        ecs_create_entity(loaded); // load must replace this, not merge with it
        assert!(ecs_world_load(loaded, path.1.as_ptr()));
        assert_eq!(ecs_world_get_stats(loaded).entity_count, 3);
        assert!(ecs_is_valid(loaded, e1) && ecs_is_valid(loaded, e2) && ecs_is_valid(loaded, e3));
        assert!(!ecs_is_valid(loaded, e4));

        assert_eq!(
            get::<Position>(loaded, e1, position),
            Some(Position { x: 1.0, y: 2.0 })
        );
        assert_eq!(get::<Health>(loaded, e1, health), Some(Health { hp: 50 }));
        assert_eq!(
            get::<Position>(loaded, e2, position),
            Some(Position { x: 3.0, y: 4.0 })
        );
        assert_eq!(get::<Health>(loaded, e2, health), None);
        assert_eq!(get::<Position>(loaded, e3, position), None);

        let fresh = ecs_create_entity(loaded);
        assert!(ecs_is_valid(loaded, fresh));
        assert!(ecs_is_valid(loaded, e1) && ecs_is_valid(loaded, e2) && ecs_is_valid(loaded, e3));
        assert!(
            !ecs_is_valid(loaded, e4),
            "old handle stays invalid after its id is reused"
        );
        ecs_world_destroy(loaded);
    }
}

#[test]
fn load_missing_file_fails() {
    let _g = serial();
    let missing = cstr("ecs_world_state_missing/none.bin");
    // SAFETY: world created and destroyed here.
    unsafe {
        let world = ecs_world_create(ptr::null());
        let before = LOG_ERROR_CALLS.load(Ordering::SeqCst);
        assert!(!ecs_world_load(world, missing.as_ptr()));
        assert!(
            LOG_ERROR_CALLS.load(Ordering::SeqCst) > before,
            "failure is logged"
        );
        ecs_world_destroy(world);
    }
}

#[test]
fn load_rejects_different_registry() {
    let _g = serial();
    let path = TempPath::new("registry.bin");
    // SAFETY: worlds created and destroyed here.
    unsafe {
        let source = ecs_world_create(ptr::null());
        let (position, _) = register(source);
        let e = ecs_create_entity(source);
        assert!(add(source, e, position, &Position { x: 5.0, y: 6.0 }));
        assert!(ecs_world_save(source, path.1.as_ptr()));
        ecs_world_destroy(source);

        // Component 0 is Position in the file but Velocity here.
        let other = ecs_world_create(ptr::null());
        let v = cstr("Velocity");
        let p = cstr("Position");
        ecs_register_component_simple(other, v.as_ptr(), size_of::<Position>() as u32);
        ecs_register_component_simple(other, p.as_ptr(), size_of::<Position>() as u32);
        assert!(!ecs_world_load(other, path.1.as_ptr()));
        assert_eq!(ecs_world_get_stats(other).entity_count, 0);
        ecs_world_destroy(other);
    }
}

#[test]
fn load_truncated_file_leaves_world_unchanged() {
    let _g = serial();
    let path = TempPath::new("truncated.bin");
    // SAFETY: worlds created and destroyed here.
    unsafe {
        let source = ecs_world_create(ptr::null());
        let (position, _) = register(source);
        let e = ecs_create_entity(source);
        assert!(add(source, e, position, &Position { x: 7.0, y: 8.0 }));
        assert!(ecs_world_save(source, path.1.as_ptr()));
        ecs_world_destroy(source);

        let mut bytes = std::fs::read(&path.0).unwrap();
        bytes.pop();
        std::fs::write(&path.0, &bytes).unwrap();

        let loaded = ecs_world_create(ptr::null());
        register(loaded);
        let kept = ecs_create_entity(loaded);
        assert!(!ecs_world_load(loaded, path.1.as_ptr()));
        assert_eq!(ecs_world_get_stats(loaded).entity_count, 1);
        assert!(ecs_is_valid(loaded, kept));
        ecs_world_destroy(loaded);
    }
}

#[test]
fn save_to_missing_directory_fails() {
    let _g = serial();
    let missing = cstr("ecs_world_state_missing/out.bin");
    // SAFETY: world created and destroyed here.
    unsafe {
        let world = ecs_world_create(ptr::null());
        assert!(!ecs_world_save(world, missing.as_ptr()));
        ecs_world_destroy(world);
    }
}

static RUNS: [AtomicU32; 4] = [const { AtomicU32::new(0) }; 4];

unsafe extern "C" fn run_first(_: *mut SystemContext) {
    RUNS[0].fetch_add(1, Ordering::SeqCst);
}
unsafe extern "C" fn run_second(_: *mut SystemContext) {
    RUNS[1].fetch_add(1, Ordering::SeqCst);
}
unsafe extern "C" fn run_third(_: *mut SystemContext) {
    RUNS[2].fetch_add(1, Ordering::SeqCst);
}
unsafe extern "C" fn run_fourth(_: *mut SystemContext) {
    RUNS[3].fetch_add(1, Ordering::SeqCst);
}

fn runs() -> [u32; 4] {
    RUNS.each_ref().map(|r| r.load(Ordering::SeqCst))
}

#[test]
fn system_destroy_stops_execution_and_frees_slot() {
    let _g = serial();
    for r in &RUNS {
        r.store(0, Ordering::SeqCst);
    }
    let names = [cstr("first"), cstr("second"), cstr("third"), cstr("fourth")];
    // SAFETY: world and systems created and destroyed here.
    unsafe {
        let world = ecs_world_create(ptr::null());
        let first = ecs_system_create(world, names[0].as_ptr(), Some(run_first), ptr::null());
        let second = ecs_system_create(world, names[1].as_ptr(), Some(run_second), ptr::null());
        let third = ecs_system_create(world, names[2].as_ptr(), Some(run_third), ptr::null());
        assert!(!first.is_null() && !second.is_null() && !third.is_null());

        ecs_system_destroy(world, second);
        ecs_system_destroy(world, second);
        ecs_system_destroy(world, ptr::null_mut());
        assert_eq!(ecs_world_get_stats(world).system_count, 2);

        ecs_world_update(world, 0.016);
        assert_eq!(runs(), [1, 0, 1, 0]);

        ecs_system_set_enabled(world, third, false);
        ecs_world_update(world, 0.016);
        assert_eq!(runs()[2], 1, "disabled system stays skipped");
        ecs_system_set_enabled(world, third, true);

        let fourth = ecs_system_create(world, names[3].as_ptr(), Some(run_fourth), ptr::null());
        assert!(!fourth.is_null());
        ecs_world_update(world, 0.016);
        assert_eq!(runs()[1], 0);
        assert_eq!(runs()[3], 1);
        assert_eq!(ecs_world_get_stats(world).system_count, 3);
        ecs_world_destroy(world);
    }
}

#[test]
fn query_visits_matching_entities_with_their_components() {
    let _g = serial();
    // SAFETY: world created and destroyed here; query freed before it.
    unsafe {
        let world = ecs_world_create(ptr::null());
        let (position, health) = register(world);
        let mut want = Vec::new();
        for i in 0..5 {
            let e = ecs_create_entity(world);
            assert!(add(
                world,
                e,
                position,
                &Position {
                    x: i as f32,
                    y: 0.0
                }
            ));
            if i % 2 == 0 {
                assert!(add(world, e, health, &Health { hp: i }));
                want.push((e.id(), i));
            }
        }

        let mut all = [position, health];
        let desc = QueryDesc {
            all_components: all.as_mut_ptr(),
            all_count: 2,
            ..QueryDesc::ZERO
        };
        let query = ecs_query_create(world, &raw const desc);
        assert!(!query.is_null());
        let mut got = Vec::new();
        let mut entity = Entity::default();
        let mut comps: [*mut c_void; 2] = [ptr::null_mut(); 2];
        while ecs_query_next(query, &raw mut entity, comps.as_mut_ptr()) {
            let p = comps[0].cast::<Position>().read_unaligned();
            let h = comps[1].cast::<Health>().read_unaligned();
            assert_eq!(p.x as i32, h.hp);
            got.push((entity.id(), h.hp));
        }
        got.sort_unstable();
        assert_eq!(got, want);
        ecs_query_destroy(world, query);
        ecs_world_destroy(world);
    }
}

#[test]
fn remove_component_keeps_the_others() {
    let _g = serial();
    // SAFETY: world created and destroyed here.
    unsafe {
        let world = ecs_world_create(ptr::null());
        let (position, health) = register(world);
        let e = ecs_create_entity(world);
        assert!(add(world, e, position, &Position { x: 1.5, y: -2.0 }));
        assert!(add(world, e, health, &Health { hp: 77 }));
        assert!(ecs_remove_component(world, e, position));
        assert!(!ecs_has_component(world, e, position));
        assert_eq!(get::<Health>(world, e, health), Some(Health { hp: 77 }));
        assert!(ecs_set_component(
            world,
            e,
            health,
            ptr::from_ref(&Health { hp: 3 }).cast()
        ));
        assert_eq!(get::<Health>(world, e, health), Some(Health { hp: 3 }));
        ecs_world_destroy(world);
    }
}

#[test]
fn destroyed_id_is_reused_with_a_new_generation() {
    let _g = serial();
    // SAFETY: world created and destroyed here.
    unsafe {
        let world = ecs_world_create(ptr::null());
        let a = ecs_create_entity(world);
        ecs_destroy_entity(world, a);
        assert!(!ecs_is_valid(world, a));
        let b = ecs_create_entity(world);
        assert_eq!(b.id(), a.id());
        assert_ne!(b.generation(), a.generation());
        assert!(ecs_is_valid(world, b));
        assert_eq!(ecs_get_entity_by_id(world, b.id()), b);
        ecs_world_destroy(world);
    }
}

#[test]
fn component_ids_are_looked_up_by_name() {
    let _g = serial();
    // SAFETY: world created and destroyed here.
    unsafe {
        let world = ecs_world_create(ptr::null());
        let (position, health) = register(world);
        let p = cstr("Position");
        let h = cstr("Health");
        assert_eq!(ecs_get_component_id(world, p.as_ptr()), position);
        assert_eq!(ecs_get_component_id(world, h.as_ptr()), health);
        let info = ecs_get_component_info(world, health);
        assert!(!info.is_null());
        assert_eq!((*info).size, size_of::<Health>() as u32);
        ecs_world_destroy(world);
    }
}

#[test]
fn mass_ecb_records_then_plays_back_in_order() {
    use crate::mass_ecb::*;
    let _g = serial();
    // SAFETY: one world and one buffer, used and destroyed here.
    unsafe {
        let world = ecs_world_create(ptr::null());
        let (position, health) = register(world);
        let b = mass_ecb_create(world);
        assert_eq!(mass_ecb_create_entity(b), Entity::new(0, 0));
        mass_ecb_create_entity(b);
        assert_eq!((*world).entity_count, 0, "nothing applies before playback");
        mass_ecb_playback(b);
        assert_eq!((*world).entity_count, 2);
        assert!(b.as_ref().unwrap().commands.is_empty(), "playback clears");

        let e = ecs_create_entity(world);
        let mut p = Position { x: 1.0, y: 2.0 };
        mass_ecb_add_component(b, e, position, ptr::from_ref(&p).cast());
        p.x = 9.0; // the value was copied when recorded
        mass_ecb_playback(b);
        assert_eq!(
            get::<Position>(world, e, position),
            Some(Position { x: 1.0, y: 2.0 })
        );
        mass_ecb_set_component(b, e, position, ptr::from_ref(&p).cast());
        mass_ecb_add_component(b, e, health, ptr::from_ref(&Health { hp: 4 }).cast());
        mass_ecb_playback(b);
        assert_eq!(get::<Position>(world, e, position), Some(p));
        assert_eq!(get::<Health>(world, e, health), Some(Health { hp: 4 }));
        mass_ecb_remove_component(b, e, health);
        mass_ecb_playback(b);
        assert_eq!(get::<Health>(world, e, health), None);

        // Cleared commands never apply; played-back ones do.
        mass_ecb_destroy_entity(b, e);
        mass_ecb_clear(b);
        mass_ecb_playback(b);
        assert!(ecs_is_valid(world, e));
        mass_ecb_destroy_entity(b, e);
        mass_ecb_playback(b);
        assert!(!ecs_is_valid(world, e));

        // Past the initial 1024 slots, then destroyed with commands pending.
        let before = (*world).entity_count;
        for _ in 0..3000 {
            mass_ecb_create_entity(b);
            mass_ecb_add_component(b, e, position, ptr::null());
        }
        mass_ecb_destroy(b);
        assert_eq!((*world).entity_count, before);
        ecs_world_destroy(world);
    }
}

#[test]
fn mass_ecb_null_buffers_and_uncopied_data() {
    use crate::mass_ecb::*;
    let _g = serial();
    // SAFETY: NULL buffers are ignored; the world and buffer are live.
    unsafe {
        let n = ptr::null_mut();
        let e1 = Entity::new(1, 1);
        assert_eq!(mass_ecb_create_entity(n), Entity::new(0, 0));
        mass_ecb_destroy_entity(n, e1);
        mass_ecb_add_component(n, e1, 0, ptr::null());
        mass_ecb_set_component(n, e1, 0, ptr::null());
        mass_ecb_remove_component(n, e1, 0);
        mass_ecb_playback(n);
        mass_ecb_clear(n);
        mass_ecb_destroy(n);

        let world = ecs_world_create(ptr::null());
        let (position, _) = register(world);
        let b = mass_ecb_create(world);
        let e = ecs_create_entity(world);
        // NULL data, and an unregistered component, record no copy.
        mass_ecb_add_component(b, e, position, ptr::null());
        let junk = [7u8; 64];
        mass_ecb_add_component(b, e, 999, junk.as_ptr().cast());
        let p = Position { x: 3.0, y: 4.0 };
        mass_ecb_set_component(b, e, position, ptr::from_ref(&p).cast());
        let datas: Vec<Option<usize>> = b
            .as_ref()
            .unwrap()
            .commands
            .iter()
            .map(|c| c.data.as_ref().map(|d| d.len()))
            .collect();
        assert_eq!(datas, [None, None, Some(size_of::<Position>())]);
        // The ECS itself does not support unregistered ids, so drop those
        // commands and play back only the set.
        mass_ecb_clear(b);
        mass_ecb_set_component(b, e, position, ptr::from_ref(&p).cast());
        mass_ecb_add_component(b, e, position, ptr::from_ref(&p).cast());
        mass_ecb_playback(b);
        assert_eq!(get::<Position>(world, e, position), Some(p));
        mass_ecb_destroy(b);
        ecs_world_destroy(world);
    }
}
