//! Unit tests. The registry is one process-wide table, so every test takes
//! `SERIAL` and starts from `registry::reset()`.

use core::ffi::CStr;
use core::ptr;
use std::sync::{Mutex, MutexGuard};

use crate::registry::reset;
use crate::test_stubs::LOGS;
use crate::*;

static SERIAL: Mutex<()> = Mutex::new(());

/// Callback events, in order.
static EVENTS: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Per-tag behaviour: `(initialize succeeds, vtable kind)`. Kind 0 = all
/// callbacks, 1 = NULL vtable, 2 = only `tick`.
static BEHAVIOUR: Mutex<[(bool, u8); 8]> = Mutex::new([(true, 0); 8]);

/// Set by a test to make tag 3's `initialize` register one more subsystem.
static REGISTER_FROM_INIT: Mutex<Option<SubsystemDescriptor>> = Mutex::new(None);

// SAFETY: the raw pointers in the descriptor point at 'static data.
unsafe impl Send for SubsystemDescriptor {}

#[repr(C)]
struct TestSub {
    base: ISubsystem,
    tag: u32,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn ev(s: String) {
    lock(&EVENTS).push(s);
}

fn tag_of(this: *mut ISubsystem) -> u32 {
    // SAFETY: every instance the tests create is a `TestSub`.
    unsafe { (*this.cast::<TestSub>()).tag }
}

fn name_of(this: *mut ISubsystem) -> String {
    // SAFETY: the registry set `name` to a 'static C string literal.
    unsafe { CStr::from_ptr((*this).name) }
        .to_string_lossy()
        .into_owned()
}

unsafe extern "C" fn on_init(this: *mut ISubsystem, config: *const EngineConfig) -> bool {
    let tag = tag_of(this);
    // SAFETY: `this` is a live `TestSub`.
    let id = unsafe { (*this).id };
    ev(format!(
        "init {tag} {} id={id} cfg={}",
        name_of(this),
        !config.is_null()
    ));
    if tag == 3 {
        let extra = lock(&REGISTER_FROM_INIT).take();
        if let Some(d) = extra {
            // SAFETY: `d` points at 'static data.
            unsafe { subsystem_registry_register(&d) };
        }
    }
    lock(&BEHAVIOUR)[tag as usize].0
}

unsafe extern "C" fn on_tick(this: *mut ISubsystem, dt: f32) {
    ev(format!("tick {} {}", tag_of(this), dt));
}

unsafe extern "C" fn on_shutdown(this: *mut ISubsystem) {
    ev(format!("shutdown {}", tag_of(this)));
}

unsafe extern "C" fn on_destroy(this: *mut ISubsystem) {
    ev(format!("destroy {}", tag_of(this)));
    // SAFETY: created by `Box::into_raw` in `make`.
    drop(unsafe { Box::from_raw(this.cast::<TestSub>()) });
}

static VT_FULL: ISubsystemVTable = ISubsystemVTable {
    initialize: Some(on_init),
    tick: Some(on_tick),
    shutdown: Some(on_shutdown),
    destroy: Some(on_destroy),
};
static VT_TICK_ONLY: ISubsystemVTable = ISubsystemVTable {
    initialize: None,
    tick: Some(on_tick),
    shutdown: None,
    destroy: None,
};

fn make(tag: u32) -> *mut ISubsystem {
    ev(format!("create {tag}"));
    if tag == 7 {
        return ptr::null_mut();
    }
    let vtable: *const ISubsystemVTable = match lock(&BEHAVIOUR)[tag as usize].1 {
        0 => &VT_FULL,
        1 => ptr::null(),
        _ => &VT_TICK_ONLY,
    };
    Box::into_raw(Box::new(TestSub {
        base: ISubsystem {
            vtable,
            name: ptr::null(),
            id: 999,
        },
        tag,
    }))
    .cast()
}

macro_rules! creators {
    ($($f:ident = $t:literal),*) => {
        $(unsafe extern "C" fn $f() -> *mut ISubsystem { make($t) })*
    };
}
creators!(c0 = 0, c1 = 1, c2 = 2, c3 = 3, c4 = 4, c7 = 7);

fn desc(
    name: &'static CStr,
    priority: i32,
    create: unsafe extern "C" fn() -> *mut ISubsystem,
) -> SubsystemDescriptor {
    SubsystemDescriptor {
        name: name.as_ptr(),
        dependencies: ptr::null(),
        dependency_count: 0,
        priority,
        create_func: Some(create),
    }
}

fn register(d: SubsystemDescriptor) -> bool {
    // SAFETY: the descriptor points at 'static data.
    unsafe { subsystem_registry_register(&d) }
}

fn get(name: &CStr) -> *mut ISubsystem {
    // SAFETY: `name` is NUL-terminated.
    unsafe { subsystem_registry_get(name.as_ptr()) }
}

fn init() -> bool {
    // SAFETY: every create function returns NULL or a valid `TestSub`.
    unsafe { subsystem_registry_initialize_all(ptr::null()) }
}

fn take_events() -> Vec<String> {
    core::mem::take(&mut *lock(&EVENTS))
}

fn take_logs() -> Vec<(i32, String)> {
    core::mem::take(&mut *lock(&LOGS))
        .into_iter()
        .map(|(level, _, _, format)| (level, format))
        .collect()
}

/// Takes `SERIAL` and resets every piece of shared state.
fn setup() -> MutexGuard<'static, ()> {
    let guard = lock(&SERIAL);
    reset();
    *lock(&BEHAVIOUR) = [(true, 0); 8];
    *lock(&REGISTER_FROM_INIT) = None;
    take_events();
    take_logs();
    guard
}

fn shutdown() {
    // SAFETY: the stored instances are live `TestSub`s.
    unsafe { subsystem_registry_shutdown_all() };
}

fn update(dt: f32) {
    // SAFETY: the stored instances are live `TestSub`s.
    unsafe { subsystem_registry_update_all(dt) };
}

#[test]
fn rejects_invalid_descriptors() {
    let _g = setup();
    // SAFETY: NULL is allowed.
    assert!(!unsafe { subsystem_registry_register(ptr::null()) });
    let mut d = desc(c"a", 0, c0);
    d.name = ptr::null();
    assert!(!register(d));
    let mut d = desc(c"a", 0, c0);
    d.create_func = None;
    assert!(!register(d));
    assert_eq!(
        take_logs(),
        vec![(4, "Invalid subsystem descriptor".to_string()); 3]
    );
    // SAFETY: NULL is allowed.
    assert!(unsafe { subsystem_registry_get(ptr::null()) }.is_null());
}

#[test]
fn sorts_by_priority_keeping_ties_in_order() {
    let _g = setup();
    assert!(register(desc(c"low", -5, c0)));
    assert!(register(desc(c"tie_a", 3, c1)));
    assert!(register(desc(c"high", 9, c2)));
    assert!(register(desc(c"tie_b", 3, c3)));
    assert!(get(c"high").is_null(), "no instance before initialize");
    assert!(init());
    assert_eq!(
        take_events(),
        [
            "create 2",
            "init 2 high id=0 cfg=false",
            "create 1",
            "init 1 tie_a id=1 cfg=false",
            "create 3",
            "init 3 tie_b id=2 cfg=false",
            "create 0",
            "init 0 low id=3 cfg=false",
        ]
        .map(String::from)
    );
    let high = get(c"high");
    assert_eq!(tag_of(high), 2);
    // SAFETY: live instance.
    assert_eq!(unsafe { (*high).id }, 0);
    update(0.5);
    assert_eq!(
        take_events(),
        ["tick 2 0.5", "tick 1 0.5", "tick 3 0.5", "tick 0 0.5"].map(String::from)
    );
    shutdown();
    assert_eq!(
        take_events(),
        [
            "shutdown 0",
            "destroy 0",
            "shutdown 3",
            "destroy 3",
            "shutdown 1",
            "destroy 1",
            "shutdown 2",
            "destroy 2"
        ]
        .map(String::from)
    );
    assert!(get(c"high").is_null(), "instance cleared by shutdown");
    update(1.0);
    assert!(take_events().is_empty());
    let logs = take_logs();
    assert_eq!(logs[4], (2, "Initializing %d subsystems...".to_string()));
    assert_eq!(logs.iter().filter(|l| l.0 == 2).count(), 4 + 1 + 8 + 4);
}

#[test]
fn duplicates_are_only_detected_once_created() {
    let _g = setup();
    assert!(register(desc(c"dup", 0, c0)));
    assert!(register(desc(c"dup", 0, c1)), "second copy takes a slot");
    assert!(init());
    take_events();
    take_logs();
    assert!(register(desc(c"dup", 0, c2)));
    assert_eq!(
        take_logs(),
        vec![(3, "Subsystem %s already registered".to_string())]
    );
    // The first entry with the name wins.
    assert_eq!(tag_of(get(c"dup")), 0);
    shutdown();
}

#[test]
fn stops_at_sixty_four() {
    let _g = setup();
    for _ in 0..MAX_SUBSYSTEMS {
        assert!(register(desc(c"same", 0, c0)));
    }
    take_logs();
    assert!(!register(desc(c"other", 0, c0)));
    assert_eq!(take_logs(), vec![(4, "Max subsystems reached".to_string())]);
}

#[test]
fn create_failure_stops_the_loop() {
    let _g = setup();
    register(desc(c"a", 3, c0));
    register(desc(c"fails", 2, c7));
    register(desc(c"c", 1, c1));
    assert!(!init());
    assert_eq!(
        take_events(),
        ["create 0", "init 0 a id=0 cfg=false", "create 7"].map(String::from)
    );
    assert_eq!(
        take_logs().last().cloned(),
        Some((5, "Failed to create subsystem: %s".to_string()))
    );
    update(2.0);
    assert_eq!(take_events(), ["tick 0 2"].map(String::from));
    shutdown();
    assert_eq!(take_events(), ["shutdown 0", "destroy 0"].map(String::from));
}

#[test]
fn failed_initialize_keeps_the_instance_but_not_the_flag() {
    let _g = setup();
    lock(&BEHAVIOUR)[1].0 = false;
    register(desc(c"ok", 1, c0));
    register(desc(c"bad", 0, c1));
    assert!(!init());
    take_events();
    assert_eq!(
        take_logs().last().cloned(),
        Some((5, "Failed to initialize subsystem: %s".to_string()))
    );
    let bad = get(c"bad");
    assert_eq!(tag_of(bad), 1);
    update(1.0);
    assert_eq!(take_events(), ["tick 0 1"].map(String::from));
    shutdown();
    assert_eq!(take_events(), ["shutdown 0", "destroy 0"].map(String::from));
    // SAFETY: never destroyed by the registry; free it here.
    drop(unsafe { Box::from_raw(bad.cast::<TestSub>()) });
}

#[test]
fn partial_and_null_vtables() {
    let _g = setup();
    lock(&BEHAVIOUR)[1].1 = 1;
    lock(&BEHAVIOUR)[2].1 = 2;
    register(desc(c"novt", 0, c1));
    register(desc(c"tick_only", 0, c2));
    assert!(init());
    assert_eq!(take_events(), ["create 1", "create 2"].map(String::from));
    update(0.25);
    assert_eq!(take_events(), ["tick 2 0.25"].map(String::from));
    let (a, b) = (get(c"novt"), get(c"tick_only"));
    shutdown();
    assert!(take_events().is_empty());
    let logs = take_logs();
    assert_eq!(
        logs.iter()
            .filter(|l| l.1 == "Shutting down subsystem: %s")
            .count(),
        2
    );
    // SAFETY: not destroyed by the registry (no destroy callback).
    unsafe {
        drop(Box::from_raw(a.cast::<TestSub>()));
        drop(Box::from_raw(b.cast::<TestSub>()));
    }
}

#[test]
fn initialize_with_nothing_registered_is_a_no_op() {
    let _g = setup();
    assert!(init());
    assert_eq!(
        take_logs(),
        vec![(2, "Initializing %d subsystems...".to_string())]
    );
    shutdown();
    update(1.0);
    assert!(take_events().is_empty());
}

#[test]
fn registration_during_initialize_joins_the_same_pass_unsorted() {
    let _g = setup();
    *lock(&REGISTER_FROM_INIT) = Some(desc(c"late", 100, c4));
    register(desc(c"first", 5, c3));
    register(desc(c"second", 1, c0));
    assert!(init());
    assert_eq!(
        take_events(),
        [
            "create 3",
            "init 3 first id=0 cfg=false",
            "create 0",
            "init 0 second id=1 cfg=false",
            "create 4",
            "init 4 late id=2 cfg=false",
        ]
        .map(String::from)
    );
    shutdown();
    assert_eq!(
        take_events(),
        [
            "shutdown 4",
            "destroy 4",
            "shutdown 0",
            "destroy 0",
            "shutdown 3",
            "destroy 3"
        ]
        .map(String::from)
    );
    // A second pass sorts the late entry to the front and creates all three
    // again (the old instances were destroyed by the shutdown above).
    assert!(init());
    assert_eq!(
        take_events()
            .iter()
            .filter(|e| e.starts_with("create"))
            .cloned()
            .collect::<Vec<_>>(),
        ["create 4", "create 3", "create 0"].map(String::from)
    );
    shutdown();
}

#[test]
fn passes_the_config_pointer_through() {
    let _g = setup();
    register(desc(c"cfg", 0, c0));
    let fake = 0x10usize as *const EngineConfig;
    // SAFETY: the config is only passed through to the callback.
    assert!(unsafe { subsystem_registry_initialize_all(fake) });
    assert_eq!(
        take_events(),
        ["create 0", "init 0 cfg id=0 cfg=true"].map(String::from)
    );
    shutdown();
}
