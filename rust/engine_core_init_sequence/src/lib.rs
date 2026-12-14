//! The engine start-up and shutdown sequence
//! (`src/engine/core/initialization/private/init_sequence.c`), ported to
//! Rust. Every exported function keeps its C name and ABI
//! (`core/initialization/public/engine_init.h`).
//!
//! The sequence itself stays in C's hands: the crate calls back into C for
//! the unified logger, `error_recovery_init`, `platform_init` /
//! `platform_shutdown` and the subsystem registry (all stubbed for
//! `cargo test`).
//!
//! There is no intentional divergence from C. C quirks kept on purpose:
//! `engine_init` does not check whether the engine is already running (a
//! second call runs the whole sequence again and logs again); a NULL config
//! returns `ENGINE_INIT_FAILURE_UNKNOWN` without logging; a subsystem failure
//! shuts the platform down but does not undo `error_recovery_init`;
//! `engine_shutdown` clears the running flag before it shuts anything down;
//! and `engine_register_error_handler` ignores its handler.

mod c;
mod init;
pub use init::{
    ENGINE_INIT_FAILURE_SUBSYSTEM, ENGINE_INIT_FAILURE_UNKNOWN, ENGINE_INIT_FAILURE_WINDOW,
    ENGINE_INIT_SUCCESS, EngineConfig, EngineInitResult, EnginePlatform, RendererBackend,
    WindowConfig, engine_init, engine_is_running, engine_register_error_handler, engine_shutdown,
};

#[cfg(test)]
mod tests;

/// The C functions the crate calls, for `cargo test`: each records its call
/// in [`test_stubs::CALLS`].
#[cfg(test)]
mod test_stubs {
    use crate::init::EngineConfig;
    use core::ffi::{CStr, c_char, c_int};
    use core::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Mutex;

    /// Every call, in order: a stub name, or `log <level> <function> <format>`.
    pub(crate) static CALLS: Mutex<Vec<String>> = Mutex::new(Vec::new());
    /// What `platform_init` returns.
    pub(crate) static PLATFORM_OK: AtomicBool = AtomicBool::new(true);
    /// What `subsystem_registry_initialize_all` returns.
    pub(crate) static SUBSYSTEMS_OK: AtomicBool = AtomicBool::new(true);
    /// The config pointer the last stub that takes one received.
    pub(crate) static LAST_CONFIG: Mutex<usize> = Mutex::new(0);

    fn record(call: String) {
        CALLS.lock().unwrap_or_else(|e| e.into_inner()).push(call);
    }

    fn record_config(config: *const EngineConfig) {
        *LAST_CONFIG.lock().unwrap_or_else(|e| e.into_inner()) = config as usize;
    }

    /// Non-variadic stand-in: the crate never passes a variadic argument.
    #[unsafe(no_mangle)]
    extern "C" fn unified_logger_log(
        level: c_int,
        category: c_int,
        _file: *const c_char,
        _line: c_int,
        function: *const c_char,
        format: *const c_char,
    ) {
        // SAFETY: the crate always passes NUL-terminated literals.
        let (function, format) = unsafe {
            (
                CStr::from_ptr(function).to_string_lossy(),
                CStr::from_ptr(format).to_string_lossy(),
            )
        };
        record(format!("log {level} {category} {function} {format}"));
    }

    #[unsafe(no_mangle)]
    extern "C" fn error_recovery_init() {
        record("error_recovery_init".into());
    }

    #[unsafe(no_mangle)]
    extern "C" fn platform_init(config: *const EngineConfig) -> bool {
        record_config(config);
        record("platform_init".into());
        PLATFORM_OK.load(Ordering::Relaxed)
    }

    #[unsafe(no_mangle)]
    extern "C" fn platform_shutdown() {
        record("platform_shutdown".into());
    }

    #[unsafe(no_mangle)]
    extern "C" fn subsystem_registry_initialize_all(config: *const EngineConfig) -> bool {
        record_config(config);
        record("subsystem_registry_initialize_all".into());
        SUBSYSTEMS_OK.load(Ordering::Relaxed)
    }

    #[unsafe(no_mangle)]
    extern "C" fn subsystem_registry_shutdown_all() {
        record(format!(
            "subsystem_registry_shutdown_all running={}",
            crate::engine_is_running()
        ));
    }
}
