//! The C logger the crate calls, and the constants from the C headers this
//! module uses (`ecs/component_ids.h`, `gameplay/combat/damage.h`,
//! `gameplay/combat/combat_components.h`, `core/logging/unified_logger.h`).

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
}

/// `LOG_LEVEL_INFO`.
pub(crate) const INFO: c_int = 2;
/// `LOG_LEVEL_ERROR`.
pub(crate) const ERROR: c_int = 4;
/// `LOG_CAT_GENERAL`: the plain `LOGI`/`LOGE` macros.
pub(crate) const LOG_CAT_GENERAL: c_int = 0;

/// `ECSComponentID` values (`ecs/component_ids.h`).
pub(crate) const TRANSFORM_COMPONENT_ID: u32 = 0;
pub(crate) const DAMAGE_COMPONENT_ID: u32 = 11;
pub(crate) const ABILITY_COMPONENT_ID: u32 = 15;
pub(crate) const COMBO_COMPONENT_ID: u32 = 16;
pub(crate) const AREA_EFFECT_COMPONENT_ID: u32 = 17;

/// `DamageType` values (`gameplay/combat/damage.h`).
pub(crate) const DAMAGE_TYPE_MELEE: u32 = 1;
pub(crate) const DAMAGE_TYPE_PROJECTILE: u32 = 2;
pub(crate) const DAMAGE_TYPE_MAGIC: u32 = 7;

/// `DamageFlag` bits (`gameplay/combat/damage.h`, `combat_components.h`).
pub(crate) const DAMAGE_FLAG_KNOCKBACK: u32 = 1 << 5;
pub(crate) const DAMAGE_FLAG_AREA_OF_EFFECT: u32 = 1 << 8;
pub(crate) const DAMAGE_FLAG_MAGICAL: u32 = 1 << 9;

/// Logs through the C unified logger with `LOG_CAT_GENERAL`.
macro_rules! clog {
    ($level:ident, $fmt:literal $(, $arg:expr)* $(,)?) => {{
        // SAFETY: the format and file strings are NUL-terminated, and the
        // arguments match the format's conversions.
        #[allow(unused_unsafe)]
        unsafe {
            $crate::c::unified_logger_log(
                $crate::c::$level,
                $crate::c::LOG_CAT_GENERAL,
                concat!(file!(), "\0").as_ptr().cast(),
                line!() as core::ffi::c_int,
                c"engine_gameplay_combat_system".as_ptr(),
                $fmt.as_ptr()
                $(, $arg)*
            )
        }
    }};
}
pub(crate) use clog;
