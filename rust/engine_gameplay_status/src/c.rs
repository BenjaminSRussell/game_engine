//! The C functions this module calls: the unified logger and the engine
//! damage system.

use core::ffi::{c_char, c_int, c_uint};

use crate::status::{DamageEventHead, Entity};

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
    /// `gameplay/combat/damage.h`: queues a damage (or heal) event.
    pub(crate) fn damage_event_create(
        source: Entity,
        target: Entity,
        amount: f32,
        damage_type: c_uint,
    ) -> *mut DamageEventHead;
}

/// `LOG_LEVEL_DEBUG`.
pub(crate) const DEBUG: c_int = 1;
/// `LOG_LEVEL_INFO`.
pub(crate) const INFO: c_int = 2;
/// `LOG_LEVEL_WARN`.
pub(crate) const WARN: c_int = 3;
/// `LOG_CAT_GENERAL`: status_effects.c uses the plain `LOGD`/`LOGI`/`LOGW`
/// macros.
pub(crate) const LOG_CAT_GENERAL: c_int = 0;

/// `LOG_INFO(...)` / `LOG_WARN(...)` / `LOG_ERROR(...)`: passes the C code's
/// own format string and arguments, so the logged text is the same byte for
/// byte.
macro_rules! clog {
    ($level:ident, $fmt:literal $(, $arg:expr)* $(,)?) => {{
        // Used both inside and outside `unsafe` blocks.
        #[allow(unused_unsafe)]
        // SAFETY: NUL-terminated strings; the arguments have the types the
        // format's conversions expect.
        let () = unsafe {
            $crate::c::unified_logger_log(
                $crate::c::$level,
                $crate::c::LOG_CAT_GENERAL,
                concat!(file!(), "\0").as_ptr().cast(),
                line!() as core::ffi::c_int,
                c"engine_gameplay_status".as_ptr(),
                $fmt.as_ptr()
                $(, $arg)*
            )
        };
    }};
}
pub(crate) use clog;
