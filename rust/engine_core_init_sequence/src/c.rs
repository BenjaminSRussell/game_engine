//! The C functions this crate calls: the unified logger, error recovery, the
//! platform layer and the subsystem registry.

use crate::init::EngineConfig;
use core::ffi::{c_char, c_int};

unsafe extern "C" {
    /// `core/logging/unified_logger.h`.
    pub(crate) fn unified_logger_log(
        level: c_int,
        category: c_int,
        file: *const c_char,
        line: c_int,
        function: *const c_char,
        format: *const c_char,
        ...
    );
    /// `core/initialization/private/error_recovery.c`.
    pub(crate) fn error_recovery_init();
    /// `core/initialization/platform/desktop/desktop_init.c`.
    pub(crate) fn platform_init(config: *const EngineConfig) -> bool;
    /// `core/initialization/platform/desktop/desktop_init.c`.
    pub(crate) fn platform_shutdown();
    /// `core/initialization/public/subsystem_registry.h`.
    pub(crate) fn subsystem_registry_initialize_all(config: *const EngineConfig) -> bool;
    /// `core/initialization/public/subsystem_registry.h`.
    pub(crate) fn subsystem_registry_shutdown_all();
}

/// `LOG_LEVEL_INFO`.
pub(crate) const INFO: c_int = 2;
/// `LOG_LEVEL_FATAL`.
pub(crate) const FATAL: c_int = 5;
/// `LOG_CAT_GENERAL`: the plain `LOG_INFO` / `LOG_FATAL` macros.
pub(crate) const LOG_CAT_GENERAL: c_int = 0;

/// Logs a fixed message (no conversions) through the C unified logger with
/// `LOG_CAT_GENERAL`, passing the C function name `__func__` would give.
macro_rules! clog {
    ($level:ident, $func:literal, $msg:literal) => {{
        // SAFETY: the message, file and function strings are NUL-terminated
        // literals, and the message has no conversions, so no variadic
        // argument is read.
        #[allow(unused_unsafe)]
        unsafe {
            $crate::c::unified_logger_log(
                $crate::c::$level,
                $crate::c::LOG_CAT_GENERAL,
                concat!(file!(), "\0").as_ptr().cast(),
                line!() as core::ffi::c_int,
                $func.as_ptr(),
                $msg.as_ptr(),
            )
        }
    }};
}
pub(crate) use clog;
