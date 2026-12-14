//! Hitboxes (`src/engine/gameplay/combat/hitbox.c`) and projectiles
//! (`src/engine/gameplay/combat/projectile.c`), ported to Rust. Every exported
//! function keeps its C name and ABI, and every C-visible struct is
//! `#[repr(C)]` with the C field order, so the C engine can keep calling them.
//!
//! The crate calls back into C for the logger and the damage system's
//! `damage_event_create`. Those are stubbed for `cargo test`.

#![allow(
    clippy::missing_safety_doc,
    reason = "every export mirrors a C function; the C header is the contract"
)]
#![allow(
    improper_ctypes_definitions,
    reason = "Vec3 carries the C union's SIMD member so it is passed by value as C passes it; rustc calls that member not FFI-safe"
)]

mod c;
#[cfg(test)]
mod golden_tests;
pub mod hitbox;
pub mod projectile;
#[cfg(test)]
mod tests;
pub mod vec;

/// The logger and the damage system, stubbed for `cargo test`. The stubs
/// count log lines per level and record every damage event.
#[cfg(test)]
mod test_stubs {
    use core::ffi::{c_char, c_int, c_uint, c_void};
    use engine_ecs::Entity;
    use std::sync::{Mutex, MutexGuard, PoisonError};

    /// One `damage_event_create` call.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub(crate) struct Damage {
        pub(crate) source: u32,
        pub(crate) target: u32,
        pub(crate) amount: f32,
        pub(crate) damage_type: c_uint,
    }

    pub(crate) struct Stubs {
        pub(crate) damage: Vec<Damage>,
        pub(crate) logs: [u32; 6],
    }

    static STUBS: Mutex<Stubs> = Mutex::new(Stubs {
        damage: Vec::new(),
        logs: [0; 6],
    });
    /// Serialises tests: the module state is process-wide.
    static SERIAL: Mutex<()> = Mutex::new(());

    pub(crate) fn serial() -> MutexGuard<'static, ()> {
        SERIAL.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn stubs() -> MutexGuard<'static, Stubs> {
        STUBS.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Clears the stubs before a test.
    pub(crate) fn reset() {
        let mut s = stubs();
        s.damage.clear();
        s.logs = [0; 6];
    }

    /// Non-variadic stand-in: the tests only count lines per level.
    #[unsafe(no_mangle)]
    extern "C" fn unified_logger_log(
        level: c_int,
        _category: c_int,
        _file: *const c_char,
        _line: c_int,
        _function: *const c_char,
        _format: *const c_char,
    ) {
        if let Ok(i) = usize::try_from(level) {
            if i < 6 {
                stubs().logs[i] += 1;
            }
        }
    }

    #[unsafe(no_mangle)]
    extern "C" fn damage_event_create(
        source: Entity,
        target: Entity,
        amount: f32,
        damage_type: c_uint,
    ) -> *mut c_void {
        stubs().damage.push(Damage {
            source: source.id(),
            target: target.id(),
            amount,
            damage_type,
        });
        core::ptr::null_mut()
    }
}
