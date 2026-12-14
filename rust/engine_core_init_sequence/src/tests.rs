//! Ordering and return-value tests against the recording stubs in `lib.rs`.

use crate::test_stubs::{CALLS, LAST_CONFIG, PLATFORM_OK, SUBSYSTEMS_OK};
use crate::*;
use core::ptr;
use core::sync::atomic::Ordering;
use std::sync::{Mutex, MutexGuard};

/// The sequence is process-global, so tests run one at a time.
static SERIAL: Mutex<()> = Mutex::new(());

const INIT_LOG: &str = "log 2 0 engine_init Initializing Engine...";
const DONE_LOG: &str = "log 2 0 engine_init Engine Initialization Complete.";
const SHUTDOWN_LOG: &str = "log 2 0 engine_shutdown Shutting down Engine...";

fn config() -> EngineConfig {
    EngineConfig {
        platform: 0,
        renderer_backend: 2,
        window: WindowConfig {
            title: c"test".as_ptr(),
            width: 1280,
            height: 720,
            fullscreen: false,
            resizable: true,
            vsync: true,
        },
        main_memory_size: 1 << 28,
        temp_memory_size: 1 << 24,
        thread_count: 4,
        enable_validation_layers: false,
        enable_debug_logging: true,
    }
}

/// Takes the test lock, stops the engine, and clears the stub state.
fn fresh() -> MutexGuard<'static, ()> {
    let guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    // SAFETY: the stubs are plain Rust functions.
    unsafe { engine_shutdown() };
    take();
    PLATFORM_OK.store(true, Ordering::Relaxed);
    SUBSYSTEMS_OK.store(true, Ordering::Relaxed);
    guard
}

fn take() -> Vec<String> {
    core::mem::take(&mut *CALLS.lock().unwrap_or_else(|e| e.into_inner()))
}

#[test]
fn null_config_fails_without_any_call() {
    let _g = fresh();
    // SAFETY: NULL is handled.
    assert_eq!(
        unsafe { engine_init(ptr::null()) },
        ENGINE_INIT_FAILURE_UNKNOWN
    );
    assert!(take().is_empty());
    assert!(!engine_is_running());
}

#[test]
fn success_runs_in_order_and_passes_the_config_through() {
    let _g = fresh();
    let cfg = config();
    // SAFETY: valid config; stubs.
    assert_eq!(unsafe { engine_init(&cfg) }, ENGINE_INIT_SUCCESS);
    assert_eq!(
        take(),
        [
            INIT_LOG,
            "error_recovery_init",
            "platform_init",
            "subsystem_registry_initialize_all",
            DONE_LOG
        ]
    );
    assert_eq!(
        *LAST_CONFIG.lock().unwrap(),
        &cfg as *const EngineConfig as usize
    );
    assert!(engine_is_running());
}

#[test]
fn platform_failure_stops_before_subsystems() {
    let _g = fresh();
    PLATFORM_OK.store(false, Ordering::Relaxed);
    let cfg = config();
    // SAFETY: valid config; stubs.
    assert_eq!(unsafe { engine_init(&cfg) }, ENGINE_INIT_FAILURE_WINDOW);
    assert_eq!(
        take(),
        [
            INIT_LOG,
            "error_recovery_init",
            "platform_init",
            "log 5 0 engine_init Platform initialization failed"
        ]
    );
    assert!(!engine_is_running());
}

#[test]
fn subsystem_failure_shuts_the_platform_down() {
    let _g = fresh();
    SUBSYSTEMS_OK.store(false, Ordering::Relaxed);
    let cfg = config();
    // SAFETY: valid config; stubs.
    assert_eq!(unsafe { engine_init(&cfg) }, ENGINE_INIT_FAILURE_SUBSYSTEM);
    assert_eq!(
        take(),
        [
            INIT_LOG,
            "error_recovery_init",
            "platform_init",
            "subsystem_registry_initialize_all",
            "log 5 0 engine_init Subsystem initialization failed",
            "platform_shutdown"
        ]
    );
    assert!(!engine_is_running());
}

#[test]
fn shutdown_clears_the_flag_first_and_runs_once() {
    let _g = fresh();
    let cfg = config();
    // SAFETY: valid config; stubs.
    unsafe {
        assert_eq!(engine_init(&cfg), ENGINE_INIT_SUCCESS);
        take();
        engine_shutdown();
    }
    assert_eq!(
        take(),
        [
            SHUTDOWN_LOG,
            "subsystem_registry_shutdown_all running=false",
            "platform_shutdown"
        ]
    );
    assert!(!engine_is_running());
    // SAFETY: stubs.
    unsafe { engine_shutdown() };
    assert!(take().is_empty());
}

#[test]
fn init_while_running_runs_the_sequence_again() {
    let _g = fresh();
    let cfg = config();
    // SAFETY: valid config; stubs.
    unsafe {
        assert_eq!(engine_init(&cfg), ENGINE_INIT_SUCCESS);
        take();
        // A failing second init leaves the flag set, as in C.
        PLATFORM_OK.store(false, Ordering::Relaxed);
        assert_eq!(engine_init(&cfg), ENGINE_INIT_FAILURE_WINDOW);
    }
    assert_eq!(take().len(), 4);
    assert!(engine_is_running());
}

#[test]
fn error_handler_is_ignored() {
    let _g = fresh();
    unsafe extern "C" fn handler(_message: *const core::ffi::c_char) {
        panic!("never called");
    }
    engine_register_error_handler(Some(handler));
    engine_register_error_handler(None);
    assert!(take().is_empty());
    assert!(!engine_is_running());
}
