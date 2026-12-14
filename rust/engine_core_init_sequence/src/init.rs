//! `engine_init`, `engine_shutdown`, `engine_is_running` and
//! `engine_register_error_handler`
//! (`core/initialization/public/engine_init.h`).

use crate::c::{self, clog};
use core::ffi::{c_char, c_int};
use core::sync::atomic::{AtomicBool, Ordering};

/// `EnginePlatform`.
pub type EnginePlatform = c_int;
/// `RendererBackend`.
pub type RendererBackend = c_int;

/// `WindowConfig` from `engine_init.h`.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct WindowConfig {
    /// Window title (NUL-terminated, may be NULL).
    pub title: *const c_char,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Start fullscreen.
    pub fullscreen: bool,
    /// Window can be resized.
    pub resizable: bool,
    /// Vertical sync.
    pub vsync: bool,
}

/// `EngineConfig` from `engine_init.h`. The sequence only passes the pointer
/// on; the layout is mirrored for callers on the Rust side.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct EngineConfig {
    /// `EnginePlatform`.
    pub platform: EnginePlatform,
    /// `RendererBackend`.
    pub renderer_backend: RendererBackend,
    /// Window settings.
    pub window: WindowConfig,
    /// Main memory budget in bytes.
    pub main_memory_size: u64,
    /// Temporary memory budget in bytes.
    pub temp_memory_size: u64,
    /// Worker thread count.
    pub thread_count: u32,
    /// Enable graphics API validation layers.
    pub enable_validation_layers: bool,
    /// Enable debug logging.
    pub enable_debug_logging: bool,
}

/// `EngineInitResult`: the C enum, returned as `int`.
pub type EngineInitResult = c_int;
/// `ENGINE_INIT_SUCCESS`.
pub const ENGINE_INIT_SUCCESS: EngineInitResult = 0;
/// `ENGINE_INIT_FAILURE_UNKNOWN`.
pub const ENGINE_INIT_FAILURE_UNKNOWN: EngineInitResult = -1;
/// `ENGINE_INIT_FAILURE_WINDOW`.
pub const ENGINE_INIT_FAILURE_WINDOW: EngineInitResult = -3;
/// `ENGINE_INIT_FAILURE_SUBSYSTEM`.
pub const ENGINE_INIT_FAILURE_SUBSYSTEM: EngineInitResult = -6;

/// C's `static bool g_engine_running`. The C code is single-threaded; relaxed
/// atomics keep the same plain load/store semantics without `static mut`.
static ENGINE_RUNNING: AtomicBool = AtomicBool::new(false);

/// Runs the start-up sequence: error recovery, then the platform layer, then
/// every registered subsystem. On a subsystem failure the platform is shut
/// down again (error recovery is not undone, as in C).
///
/// Like C, it does not check whether the engine is already running: a second
/// call runs the whole sequence again.
///
/// # Safety
///
/// `config` is NULL or valid for whatever the platform layer and the
/// subsystem registry read through it; this function never dereferences it.
/// The C functions it calls must be linked in.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn engine_init(config: *const EngineConfig) -> EngineInitResult {
    if config.is_null() {
        return ENGINE_INIT_FAILURE_UNKNOWN;
    }

    clog!(INFO, c"engine_init", c"Initializing Engine...");

    // SAFETY: plain C calls; `config` is the caller's non-NULL pointer,
    // passed through untouched.
    unsafe {
        c::error_recovery_init();

        if !c::platform_init(config) {
            clog!(FATAL, c"engine_init", c"Platform initialization failed");
            return ENGINE_INIT_FAILURE_WINDOW;
        }

        if !c::subsystem_registry_initialize_all(config) {
            clog!(FATAL, c"engine_init", c"Subsystem initialization failed");
            c::platform_shutdown();
            return ENGINE_INIT_FAILURE_SUBSYSTEM;
        }
    }

    ENGINE_RUNNING.store(true, Ordering::Relaxed);
    clog!(INFO, c"engine_init", c"Engine Initialization Complete.");
    ENGINE_INIT_SUCCESS
}

/// Shuts the engine down if it is running: clears the running flag first,
/// then shuts down the subsystems, then the platform.
///
/// # Safety
///
/// The C functions it calls must be linked in.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn engine_shutdown() {
    if !ENGINE_RUNNING.load(Ordering::Relaxed) {
        return;
    }

    clog!(INFO, c"engine_shutdown", c"Shutting down Engine...");
    ENGINE_RUNNING.store(false, Ordering::Relaxed);

    // SAFETY: plain C calls with no arguments.
    unsafe {
        c::subsystem_registry_shutdown_all();
        c::platform_shutdown();
    }
}

/// Whether the last `engine_init` succeeded and no `engine_shutdown` has run
/// since.
#[unsafe(no_mangle)]
pub extern "C" fn engine_is_running() -> bool {
    ENGINE_RUNNING.load(Ordering::Relaxed)
}

/// A stub in C: the handler is ignored and never called.
#[unsafe(no_mangle)]
pub extern "C" fn engine_register_error_handler(
    _handler: Option<unsafe extern "C" fn(message: *const c_char)>,
) {
}
