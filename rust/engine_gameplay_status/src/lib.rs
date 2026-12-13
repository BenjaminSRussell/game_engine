//! Status effects (`src/engine/gameplay/combat/status_effects.c`), ported to
//! Rust: per-entity burning, poison, freezing, healing, shield and speed
//! effects with stacking, exclusions, expiry and damage-over-time ticks.
//!
//! This is its own crate because it calls back into C (the logger and the
//! damage system's `damage_event_create`), so binaries that link `engine_rs`
//! for other modules don't pick up those undefined symbols.

#![allow(
    clippy::missing_safety_doc,
    reason = "every export mirrors a C function; the C header is the contract"
)]

mod c;
#[cfg(test)]
mod golden_tests;
pub mod status;

/// The logger and the damage system, stubbed for `cargo test`: the stubs
/// record every damage event and count log lines.
#[cfg(test)]
mod test_stubs {
    use crate::status::{DamageEventHead, Entity};
    use core::ffi::{c_char, c_int, c_uint};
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
        /// The events handed back, so the heal flag can be checked.
        #[allow(clippy::vec_box, reason = "each event needs a stable address")]
        pub(crate) events: Vec<Box<DamageEventHead>>,
    }

    pub(crate) static STUBS: Mutex<Stubs> = Mutex::new(Stubs {
        damage: Vec::new(),
        logs: [0; 6],
        events: Vec::new(),
    });
    /// Serialises tests (the module state is process-wide).
    pub(crate) static SERIAL: Mutex<()> = Mutex::new(());

    pub(crate) fn serial() -> MutexGuard<'static, ()> {
        SERIAL.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn stubs() -> MutexGuard<'static, Stubs> {
        STUBS.lock().unwrap_or_else(PoisonError::into_inner)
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
    ) -> *mut DamageEventHead {
        let mut s = stubs();
        s.damage.push(Damage {
            source: source.bits,
            target: target.bits,
            amount,
            damage_type,
        });
        let mut event = Box::new(DamageEventHead {
            source,
            target,
            base_amount: amount,
            final_amount: amount,
            damage_type,
            flags: 0,
        });
        let p: *mut DamageEventHead = &raw mut *event;
        s.events.push(event);
        p
    }
}
