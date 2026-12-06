//! The C functions this crate calls (the unified logger, the ECS queries and
//! the melee attack constructor), and the log levels and categories from
//! `core/logging/unified_logger.h`.

use core::ffi::{c_char, c_int, c_void};

use crate::player_combat::{Entity, Vec3, World};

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
    /// `ecs/ecs.h`: whether the entity has the component.
    pub(crate) fn ecs_has_component(world: *mut World, entity: Entity, component_id: u32) -> bool;
    /// `ecs/ecs.h`: the component data, or NULL.
    pub(crate) fn ecs_get_component(
        world: *mut World,
        entity: Entity,
        component_id: u32,
    ) -> *mut c_void;
    /// `gameplay/combat/combat_system.h`: spawns a melee hitbox.
    pub(crate) fn combat_create_melee_attack(
        world: *mut World,
        attacker: Entity,
        position: Vec3,
        direction: Vec3,
        damage: f32,
        range: f32,
    ) -> Entity;
}

/// `LOG_LEVEL_DEBUG`.
pub(crate) const DEBUG: c_int = 1;
/// `LOG_LEVEL_INFO`.
pub(crate) const INFO: c_int = 2;
/// `LOG_LEVEL_WARN`.
pub(crate) const WARN: c_int = 3;
/// `LOG_LEVEL_ERROR`.
pub(crate) const ERROR: c_int = 4;
/// `LOG_CAT_GAME`: the `LOG_*_CAT(LOG_CAT_GAME, ...)` calls.
pub(crate) const LOG_CAT_GAME: c_int = 1;

/// `ECSComponentID` values from `ecs/component_ids.h`.
pub(crate) const TRANSFORM_COMPONENT_ID: u32 = 0;
pub(crate) const HEALTH_COMPONENT_ID: u32 = 3;
pub(crate) const PLAYER_COMPONENT_ID: u32 = 4;

/// Logs through the C unified logger with `LOG_CAT_GAME`.
macro_rules! clog_game {
    ($level:ident, $fmt:literal $(, $arg:expr)* $(,)?) => {{
        // SAFETY: the format and file strings are NUL-terminated, and the
        // arguments match the format's conversions.
        #[allow(unused_unsafe)]
        unsafe {
            $crate::c::unified_logger_log(
                $crate::c::$level,
                $crate::c::LOG_CAT_GAME,
                concat!(file!(), "\0").as_ptr().cast(),
                line!() as core::ffi::c_int,
                c"engine_gameplay_player_combat".as_ptr(),
                $fmt.as_ptr()
                $(, $arg)*
            )
        }
    }};
}
pub(crate) use clog_game;
