//! Player melee attacks (`src/engine/gameplay/combat/player_combat.c`), ported
//! to Rust. `player_attack_entity` keeps its C name and ABI. The ECS and the
//! melee attack constructor stay in C or in their own crates, and are called
//! through `c.rs`. The logger is stubbed for `cargo test`.

#![allow(
    clippy::missing_safety_doc,
    reason = "every export mirrors a C function; the C header is the contract"
)]
#![allow(
    improper_ctypes,
    improper_ctypes_definitions,
    reason = "Vec3 carries the C union's SIMD member so it is passed by value as C passes it; rustc calls that member not FFI-safe"
)]

mod c;
#[cfg(test)]
mod golden_tests;
pub mod player_combat;
#[cfg(test)]
mod tests;

/// The C functions the tests need, backed by a small in-test world.
#[cfg(test)]
mod test_stubs {
    use core::ffi::{c_char, c_int, c_void};
    use std::sync::{Mutex, MutexGuard, PoisonError};

    use crate::player_combat::{Entity, HealthComponent, TransformComponent, Vec3, World};

    /// Serialises tests: the fake world is process-wide.
    pub(crate) static SERIAL: Mutex<()> = Mutex::new(());

    pub(crate) fn serial() -> MutexGuard<'static, ()> {
        SERIAL.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The fake world: per-entity components, plus the attack calls seen.
    pub(crate) struct Fake {
        pub player: [bool; 4],
        pub health: [HealthComponent; 4],
        pub transform: [TransformComponent; 4],
        pub attack_ok: bool,
        pub attacks: u32,
    }

    pub(crate) static FAKE: Mutex<Fake> = Mutex::new(Fake {
        player: [false; 4],
        health: [HealthComponent::ZERO; 4],
        transform: [TransformComponent::ZERO; 4],
        attack_ok: true,
        attacks: 0,
    });

    /// Switches and records the golden test needs; all off by default, so the
    /// unit tests see the plain fake world.
    pub(crate) struct Extra {
        pub no_health: [bool; 4],
        pub no_transform: [bool; 4],
        pub last_attacker: u32,
        pub last_position: Vec3,
        pub last_direction: Vec3,
        pub last_damage: f32,
        pub last_range: f32,
    }

    impl Extra {
        pub(crate) const OFF: Self = Self {
            no_health: [false; 4],
            no_transform: [false; 4],
            last_attacker: 0,
            last_position: Vec3::ZERO,
            last_direction: Vec3::ZERO,
            last_damage: 0.0,
            last_range: 0.0,
        };
    }

    pub(crate) static EXTRA: Mutex<Extra> = Mutex::new(Extra::OFF);

    fn index(e: Entity) -> Option<usize> {
        let i = e.id() as usize;
        (i < 4).then_some(i)
    }

    #[unsafe(no_mangle)]
    extern "C" fn unified_logger_log(
        _level: c_int,
        _category: c_int,
        _file: *const c_char,
        _line: c_int,
        _function: *const c_char,
        _format: *const c_char,
    ) {
    }

    #[unsafe(no_mangle)]
    extern "C" fn ecs_has_component(_world: *mut World, e: Entity, id: u32) -> bool {
        let f = FAKE.lock().unwrap_or_else(PoisonError::into_inner);
        match (index(e), id) {
            (Some(i), crate::c::PLAYER_COMPONENT_ID) => f.player[i],
            _ => false,
        }
    }

    #[unsafe(no_mangle)]
    extern "C" fn ecs_get_component(_world: *mut World, e: Entity, id: u32) -> *mut c_void {
        let mut f = FAKE.lock().unwrap_or_else(PoisonError::into_inner);
        let x = EXTRA.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(i) = index(e) else {
            return core::ptr::null_mut();
        };
        match id {
            crate::c::HEALTH_COMPONENT_ID if !x.no_health[i] => {
                (&mut f.health[i] as *mut HealthComponent).cast()
            }
            crate::c::TRANSFORM_COMPONENT_ID if !x.no_transform[i] => {
                (&mut f.transform[i] as *mut TransformComponent).cast()
            }
            _ => core::ptr::null_mut(),
        }
    }

    #[unsafe(no_mangle)]
    extern "C" fn combat_create_melee_attack(
        _world: *mut World,
        attacker: Entity,
        position: Vec3,
        direction: Vec3,
        damage: f32,
        range: f32,
    ) -> Entity {
        let mut f = FAKE.lock().unwrap_or_else(PoisonError::into_inner);
        f.attacks += 1;
        let mut x = EXTRA.lock().unwrap_or_else(PoisonError::into_inner);
        x.last_attacker = attacker.id();
        x.last_position = position;
        x.last_direction = direction;
        x.last_damage = damage;
        x.last_range = range;
        if f.attack_ok {
            Entity::new(attacker.id() + 100, 0)
        } else {
            Entity::new(0, 0)
        }
    }
}
