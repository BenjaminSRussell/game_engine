//! The C functions this crate calls (the unified logger and the damage
//! system), the C allocator used by the timer API, and the component IDs and
//! enum values from the C headers.

use core::ffi::{c_char, c_int, c_uint, c_void};
use engine_ecs::Entity;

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
    /// `gameplay/combat/damage.h`: queues a damage event.
    pub(crate) fn damage_event_create(
        source: Entity,
        target: Entity,
        amount: f32,
        damage_type: c_uint,
    ) -> *mut c_void;
    /// C allocator: `hitbox_timer_create` returns memory the caller frees
    /// with `timer_destroy`, so the same allocator is used.
    pub(crate) fn malloc(size: usize) -> *mut c_void;
    /// See `malloc`.
    pub(crate) fn free(ptr: *mut c_void);
}

/// `LOG_LEVEL_DEBUG`.
pub(crate) const DEBUG: c_int = 1;
/// `LOG_LEVEL_INFO`.
pub(crate) const INFO: c_int = 2;
/// `LOG_LEVEL_WARN`.
pub(crate) const WARN: c_int = 3;
/// `LOG_CAT_GENERAL`: the combat sources use the plain `LOGD`/`LOGI`/`LOGW`.
pub(crate) const LOG_CAT_GENERAL: c_int = 0;

/// `ECSComponentID` values from `ecs/component_ids.h`.
pub(crate) const TRANSFORM_COMPONENT_ID: u32 = 0;
/// See `TRANSFORM_COMPONENT_ID`.
pub(crate) const HITBOX_COMPONENT_ID: u32 = 10;
/// See `TRANSFORM_COMPONENT_ID`.
pub(crate) const DAMAGE_COMPONENT_ID: u32 = 11;
/// See `TRANSFORM_COMPONENT_ID`.
pub(crate) const PROJECTILE_COMPONENT_ID: u32 = 13;

/// `DamageType` values from `gameplay/combat/damage.h`.
pub(crate) const DAMAGE_TYPE_PHYSICAL: c_uint = 0;
/// See `DAMAGE_TYPE_PHYSICAL`.
pub(crate) const DAMAGE_TYPE_PROJECTILE: c_uint = 2;
/// See `DAMAGE_TYPE_PHYSICAL`.
pub(crate) const DAMAGE_TYPE_FIRE: c_uint = 3;
/// See `DAMAGE_TYPE_PHYSICAL`.
pub(crate) const DAMAGE_TYPE_ICE: c_uint = 4;
/// See `DAMAGE_TYPE_PHYSICAL`.
pub(crate) const DAMAGE_TYPE_POISON: c_uint = 5;
/// See `DAMAGE_TYPE_PHYSICAL`.
pub(crate) const DAMAGE_TYPE_MAGIC: c_uint = 7;

/// Logs at a C log level with the C format string and its arguments. The
/// format is a `c"..."` literal, and the arguments are the C types its
/// conversions expect: `f64` for `%f` (C promotes `float`), `u32` for `%u`,
/// `c_int` for `%d`, and a NUL-terminated pointer for `%s`.
macro_rules! clog {
    ($level:ident, $fmt:literal $(, $arg:expr)* $(,)?) => {{
        // SAFETY: the format and file strings are NUL-terminated, and the
        // arguments have the types the format's conversions expect.
        #[allow(unused_unsafe)]
        unsafe {
            $crate::c::unified_logger_log(
                $crate::c::$level,
                $crate::c::LOG_CAT_GENERAL,
                concat!(file!(), "\0").as_ptr().cast(),
                line!() as core::ffi::c_int,
                c"engine_gameplay_combat".as_ptr(),
                $fmt.as_ptr()
                $(, $arg)*
            )
        }
    }};
}
pub(crate) use clog;
