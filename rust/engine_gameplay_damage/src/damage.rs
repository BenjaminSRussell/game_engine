//! Damage events, resistances and the process-wide damage queue, ported from
//! `src/engine/gameplay/combat/damage_system.c`.

use core::ffi::{c_char, c_int, c_void};
use core::ptr::null_mut;
use std::sync::{Mutex, MutexGuard, PoisonError};

use engine_ecs::{Entity, World, ecs_destroy_entity, ecs_get_component, ecs_get_entity_by_id};
use engine_gameplay_health::health::HealthComponent;

use crate::c::clog;

/// `TRANSFORM_COMPONENT_ID` (`ecs/component_ids.h`, first entry).
const TRANSFORM_COMPONENT_ID: u32 = 0;
/// `HEALTH_COMPONENT_ID` (`ecs/component_ids.h`, fourth entry).
const HEALTH_COMPONENT_ID: u32 = 3;
/// damage_system.c defines this as 50 because `RESISTANCE_COMPONENT_ID` is an
/// enum constant in `component_ids.h` (value 12), not a macro, so its
/// `#ifndef` is true. The port keeps 50 so the lookup is identical. The
/// mismatch is logged in DECISIONS_FOR_REVIEW.md.
const RESISTANCE_COMPONENT_ID: u32 = 50;

/// `DAMAGE_TYPE_PHYSICAL`.
pub const DAMAGE_TYPE_PHYSICAL: u32 = 0;
/// `DAMAGE_TYPE_COUNT`: one past `DAMAGE_TYPE_TRUE`.
pub const DAMAGE_TYPE_COUNT: u32 = 11;
/// `DAMAGE_FLAG_HEAL`: heals `base_amount` instead of damaging.
pub const DAMAGE_FLAG_HEAL: u32 = 1 << 8;

/// `max_events_per_frame` when the caller passes 0.
const DEFAULT_MAX_EVENTS: u32 = 1024;

/// `vec3` from `math/vec3.h`: a union aligned to 16 bytes, so it is 16 bytes
/// with the `_w` pad.
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec3 {
    /// `x`.
    pub x: f32,
    /// `y`.
    pub y: f32,
    /// `z`.
    pub z: f32,
    /// Padding word; always zero.
    _w: f32,
}

/// `DamageEvent` (`gameplay/combat/damage.h`).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct DamageEvent {
    /// Entity that dealt the damage.
    pub source: Entity,
    /// Entity receiving the damage.
    pub target: Entity,
    /// Base damage amount.
    pub base_amount: f32,
    /// Final damage after modifiers; starts equal to `base_amount`.
    pub final_amount: f32,
    /// `DamageType`.
    pub damage_type: u32,
    /// `DamageFlag` bitfield.
    pub flags: u32,
    /// World-space contact point.
    pub contact_point: Vec3,
    /// Direction of the damage.
    pub direction: Vec3,
    /// Knockback force magnitude.
    pub knockback_force: f32,
    /// When the damage was dealt.
    pub timestamp: f64,
    /// Custom data for specific damage types.
    pub user_data: *mut c_void,
}

/// `TransformComponent` (`ecs/components/transform.h`). Only `position` is
/// read here; the layout is kept whole so the offsets match.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct TransformComponent {
    /// World position.
    pub position: Vec3,
    /// `Quat`: x, y, z, w.
    pub rotation: [f32; 4],
    /// Scale.
    pub scale: Vec3,
}

/// `ResistanceComponent` (`gameplay/combat/damage.h`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct ResistanceComponent {
    /// Resistance to each damage type, 0..1.
    pub resistances: [f32; DAMAGE_TYPE_COUNT as usize],
    /// Flat physical armor.
    pub armor: f32,
    /// General magic resistance.
    pub magic_resistance: f32,
    /// Immunity to each damage type.
    pub immune_types: [bool; DAMAGE_TYPE_COUNT as usize],
}

/// The queue. `events` holds the events created this frame; `max` is the
/// capacity, and `allocated` mirrors the C code's `g_damage_queue != NULL`.
struct State {
    events: Vec<DamageEvent>,
    max: u32,
    allocated: bool,
}

// SAFETY: the raw `user_data` pointers are opaque to this module and are never
// dereferenced here. The state is only reached through `STATE`'s lock.
unsafe impl Send for State {}

static STATE: Mutex<State> = Mutex::new(State {
    events: Vec::new(),
    max: 0,
    allocated: false,
});

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `void damage_system_init(u32 max_events_per_frame)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn damage_system_init(max_events_per_frame: u32) {
    let max = if max_events_per_frame > 0 {
        max_events_per_frame
    } else {
        DEFAULT_MAX_EVENTS
    };
    let mut s = state();
    // Capacity is fixed up front, so pushes never move earlier events and the
    // pointers handed out by `damage_event_create` stay valid.
    s.events = Vec::with_capacity(max as usize);
    s.max = max;
    s.allocated = true;
    clog!(INFO, c"Damage system initialized with capacity: %u", max);
}

/// `void damage_system_shutdown(void)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn damage_system_shutdown() {
    let mut s = state();
    s.events = Vec::new();
    s.max = 0;
    s.allocated = false;
    clog!(INFO, c"Damage system shutdown");
}

/// `DamageEvent *damage_event_create(Entity source, Entity target, f32 amount,
/// DamageType type)`: queues an event, or returns NULL when the queue is full.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn damage_event_create(
    source: Entity,
    target: Entity,
    amount: f32,
    damage_type: u32,
) -> *mut DamageEvent {
    let mut s = state();
    if s.events.len() as u32 >= s.max {
        clog!(WARN, c"Damage event queue full, skipping event");
        return null_mut();
    }
    let index = s.events.len();
    s.events.push(DamageEvent {
        source,
        target,
        base_amount: amount,
        final_amount: amount,
        damage_type,
        flags: 0,
        contact_point: Vec3::default(),
        direction: Vec3::default(),
        knockback_force: 0.0,
        timestamp: 0.0,
        user_data: null_mut(),
    });
    // SAFETY: `index` is in bounds, and the push did not reallocate because the
    // length was below the capacity fixed in `damage_system_init`.
    unsafe { s.events.as_mut_ptr().add(index) }
}

/// `void damage_event_emit(const DamageEvent *event)`. The C body does nothing
/// observable (events are created through `damage_event_create`), so this
/// keeps the same empty behaviour.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn damage_event_emit(event: *const DamageEvent) {
    let _ = event;
}

/// `void damage_event_emit_simple(Entity source, Entity target, f32 amount)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn damage_event_emit_simple(source: Entity, target: Entity, amount: f32) {
    // SAFETY: `damage_event_create` has no preconditions beyond the queue state.
    unsafe { damage_event_create(source, target, amount, DAMAGE_TYPE_PHYSICAL) };
}

/// `void damage_system_process_events(World *world, f64 delta_time)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn damage_system_process_events(world: *mut World, delta_time: f64) {
    let mut s = state();
    if world.is_null() || !s.allocated {
        return;
    }

    for event in s.events.iter().copied() {
        // Status effects know only the target's id, so their events carry
        // generation 0. Resolve those to the entity's live handle.
        let mut target = event.target;
        if target.generation() == 0 {
            // SAFETY: `world` is non-null, checked above.
            target = unsafe { ecs_get_entity_by_id(world, target.id()) };
        }

        // SAFETY: `world` is non-null and `target` is a handle from the ECS.
        let health = unsafe {
            ecs_get_component(world, target, HEALTH_COMPONENT_ID).cast::<HealthComponent>()
        };
        if health.is_null() {
            clog!(
                WARN,
                c"Target entity %u has no health component",
                event.target.id()
            );
            continue;
        }

        // SAFETY: a non-null `health` is a live HealthComponent owned by the ECS
        // world for this call.
        let health = unsafe { &mut *health };

        // Healing restores health, capped at max, instead of removing it.
        if event.flags & DAMAGE_FLAG_HEAL != 0 {
            health.health += event.base_amount;
            if health.health > health.max_health {
                health.health = health.max_health;
            }
            continue;
        }

        // SAFETY: as for the health lookup above.
        let resistance = unsafe {
            ecs_get_component(world, target, RESISTANCE_COMPONENT_ID).cast::<ResistanceComponent>()
        };
        // SAFETY: non-null resistance is a live ResistanceComponent.
        let resistance = unsafe { resistance.as_ref() };

        let (final_damage, blocked_amount) = calculate(&event, resistance);

        health.health -= final_damage;
        health.last_damage_time = delta_time as f32;

        clog!(
            DEBUG,
            c"Applied damage: entity %u -> %u, base=%.2f final=%.2f blocked=%.2f, type %d",
            event.source.id(),
            event.target.id(),
            f64::from(event.base_amount),
            f64::from(final_damage),
            f64::from(blocked_amount),
            event.damage_type as c_int
        );

        if health.health <= 0.0 {
            health.health = 0.0;
            health.is_alive = false;

            // SAFETY: as for the health lookup above.
            let transform = unsafe {
                ecs_get_component(world, target, TRANSFORM_COMPONENT_ID)
                    .cast::<TransformComponent>()
            };
            // SAFETY: non-null transform is a live TransformComponent.
            let death_pos = match unsafe { transform.as_ref() } {
                Some(t) => t.position,
                None => Vec3::default(),
            };

            clog!(
                INFO,
                c"Entity %u died at (%.1f, %.1f, %.1f) from damage type %d by entity %u",
                event.target.id(),
                f64::from(death_pos.x),
                f64::from(death_pos.y),
                f64::from(death_pos.z),
                event.damage_type as c_int,
                event.source.id()
            );

            // SAFETY: `world` and `target` as above.
            unsafe { ecs_destroy_entity(world, target) };
        }
    }

    s.events.clear();
}

/// `void damage_system_clear_events(void)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn damage_system_clear_events() {
    state().events.clear();
}

/// The damage left after resistance and armor, and the amount blocked.
/// Mirrors `damage_calculate_final`.
fn calculate(event: &DamageEvent, resistance: Option<&ResistanceComponent>) -> (f32, f32) {
    let mut final_damage = event.base_amount;
    let mut blocked = 0.0_f32;

    if let Some(r) = resistance {
        // Type-specific resistance.
        if event.damage_type < DAMAGE_TYPE_COUNT {
            let res = r.resistances[event.damage_type as usize];
            let reduced = final_damage * res;
            final_damage -= reduced;
            blocked += reduced;
        }

        // Flat armor against physical damage.
        if event.damage_type == DAMAGE_TYPE_PHYSICAL {
            let mut reduced = r.armor;
            if reduced > final_damage {
                reduced = final_damage;
            }
            final_damage -= reduced;
            blocked += reduced;
        }
    }

    // `fmaxf(0.0f, final_damage)`: NaN yields 0, as in C.
    (final_damage.max(0.0), blocked)
}

/// `f32 damage_calculate_final(const DamageEvent *event, const
/// ResistanceComponent *resistance, f32 *out_blocked_amount)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn damage_calculate_final(
    event: *const DamageEvent,
    resistance: *const ResistanceComponent,
    out_blocked_amount: *mut f32,
) -> f32 {
    // SAFETY: a non-null `event` is a live DamageEvent for this call.
    let Some(event) = (unsafe { event.as_ref() }) else {
        return 0.0;
    };
    // SAFETY: a non-null `resistance` is a live ResistanceComponent.
    let resistance = unsafe { resistance.as_ref() };
    let (final_damage, blocked) = calculate(event, resistance);
    if !out_blocked_amount.is_null() {
        // SAFETY: checked non-null.
        unsafe { *out_blocked_amount = blocked };
    }
    final_damage
}

/// `const char *damage_type_to_string(DamageType type)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn damage_type_to_string(damage_type: u32) -> *const c_char {
    let name: &core::ffi::CStr = match damage_type {
        0 => c"Physical",
        3 => c"Fire",
        4 => c"Ice",
        5 => c"Poison",
        6 => c"Lightning",
        7 => c"Magic",
        8 => c"Holy",
        9 => c"Dark",
        10 => c"True",
        _ => c"Unknown",
    };
    name.as_ptr()
}

/// `bool damage_can_crit(DamageType type)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn damage_can_crit(damage_type: u32) -> bool {
    damage_type == 0 || damage_type == 7
}
