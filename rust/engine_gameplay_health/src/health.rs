//! `src/engine/gameplay/combat/health.c`. The comparisons keep the C operators
//! and their order, so NaN and zero inputs take the same branches.

use core::ffi::c_void;
use core::mem::size_of;
use core::ptr::null_mut;
use std::sync::{Mutex, PoisonError};

use crate::c::clog;
use crate::c::{free, malloc};

/// `HealthComponent` from `ecs/components/health.h`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HealthComponent {
    /// Current health, at most `max_health`.
    pub health: f32,
    /// Maximum health.
    pub max_health: f32,
    /// Health per second restored by `health_update`.
    pub regeneration_rate: f32,
    /// Time of the last damage (always 0 in the C code, which has no clock).
    pub last_damage_time: f32,
    /// False once health has reached zero, until revived.
    pub is_alive: bool,
}

/// The world pointer the C code keeps, as an address. It is only stored: the
/// health code never reads it back.
static WORLD: Mutex<usize> = Mutex::new(0);

/// Initialises the health system. Returns false for a NULL world.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn health_system_init(world: *mut c_void) -> bool {
    if world.is_null() {
        clog!(ERROR, c"Health system: NULL world provided");
        return false;
    }
    *WORLD.lock().unwrap_or_else(PoisonError::into_inner) = world as usize;
    clog!(INFO, c"Health system initialized");
    true
}

/// Shuts the health system down.
#[unsafe(no_mangle)]
pub extern "C" fn health_system_shutdown() {
    *WORLD.lock().unwrap_or_else(PoisonError::into_inner) = 0;
    clog!(INFO, c"Health system shutdown");
}

/// Allocates a zeroed component with `max_health` as both current and maximum
/// health, living. Returns NULL when allocation fails.
#[unsafe(no_mangle)]
pub extern "C" fn health_create_component(max_health: f32) -> *mut HealthComponent {
    // SAFETY: malloc returns NULL or a block of the requested size.
    let p = unsafe { malloc(size_of::<HealthComponent>()) }.cast::<HealthComponent>();
    if p.is_null() {
        clog!(ERROR, c"Failed to allocate health component");
        return null_mut();
    }
    // SAFETY: `p` is a fresh block of `HealthComponent` size and alignment.
    unsafe {
        p.write(HealthComponent {
            health: max_health,
            max_health,
            regeneration_rate: 0.0,
            last_damage_time: 0.0,
            is_alive: true,
        });
    }
    p
}

/// Frees a component from `health_create_component`. NULL is ignored.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn health_destroy_component(health: *mut HealthComponent) {
    if !health.is_null() {
        // SAFETY: the caller passes a block from `health_create_component`.
        unsafe { free(health.cast()) };
    }
}

/// Applies damage. Returns false (and changes nothing) for NULL, a dead
/// component, or a damage amount that is not positive.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn health_apply_damage(health: *mut HealthComponent, damage: f32) -> bool {
    if health.is_null() {
        return false;
    }
    // SAFETY: non-NULL, and the caller passes a live component.
    let h = unsafe { &mut *health };
    if !h.is_alive || damage <= 0.0 {
        return false;
    }

    h.health -= damage;
    h.last_damage_time = 0.0; // Would get actual time

    if h.health <= 0.0 {
        h.health = 0.0;
        h.is_alive = false;
        clog!(DEBUG, c"Entity died");
    }

    true
}

/// Heals, capped at the maximum. Returns false for NULL, a dead component, or
/// a healing amount that is not positive.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn health_apply_healing(health: *mut HealthComponent, healing: f32) -> bool {
    if health.is_null() {
        return false;
    }
    // SAFETY: non-NULL, and the caller passes a live component.
    let h = unsafe { &mut *health };
    if !h.is_alive || healing <= 0.0 {
        return false;
    }

    h.health += healing;
    if h.health > h.max_health {
        h.health = h.max_health;
    }

    true
}

/// Advances regeneration by `delta_time` seconds for a living component.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn health_update(health: *mut HealthComponent, delta_time: f32) {
    if health.is_null() {
        return;
    }
    // SAFETY: non-NULL, and the caller passes a live component.
    let (alive, rate) = unsafe { ((*health).is_alive, (*health).regeneration_rate) };
    if !alive {
        return;
    }

    if rate > 0.0 {
        // SAFETY: as above.
        unsafe { health_apply_healing(health, rate * delta_time) };
    }
}

/// Current health as a fraction of the maximum; 0 for NULL or a non-positive
/// maximum.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn health_get_percentage(health: *const HealthComponent) -> f32 {
    if health.is_null() {
        return 0.0;
    }
    // SAFETY: non-NULL, and the caller passes a live component.
    let h = unsafe { &*health };
    if h.max_health <= 0.0 {
        return 0.0;
    }

    h.health / h.max_health
}

/// True for a living component; false for NULL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn health_is_alive(health: *const HealthComponent) -> bool {
    if health.is_null() {
        return false;
    }
    // SAFETY: non-NULL, and the caller passes a live component.
    unsafe { (*health).is_alive }
}

/// True when health is at or above the maximum; false for NULL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn health_is_at_full_health(health: *const HealthComponent) -> bool {
    if health.is_null() {
        return false;
    }
    // SAFETY: non-NULL, and the caller passes a live component.
    let h = unsafe { &*health };
    h.health >= h.max_health
}

/// Restores a component to full health and living.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn health_revive(health: *mut HealthComponent) {
    if health.is_null() {
        return;
    }
    // SAFETY: non-NULL, and the caller passes a live component.
    let h = unsafe { &mut *health };
    h.health = h.max_health;
    h.is_alive = true;
    h.last_damage_time = 0.0;

    clog!(DEBUG, c"Entity revived");
}
