//! `src/engine/gameplay/combat/status_effects.c`, ported to Rust.
//!
//! The C module keeps up to 1024 entities, each with 16 effect slots, in one
//! global. Here the entity list is a `Vec` (same order, same swap-with-last
//! removal) behind a mutex; the slots stay a fixed array, because the C code
//! reuses inactive slots anywhere in it.
//!
//! The C behaviour is kept, including its quirks: the query functions create
//! an empty entry for an unknown entity, `clear_all_effects` only drops an
//! entity that has no active effects, and `apply_effect_with_source` sets the
//! source even when the system is not initialised (creating the entry).

use core::ffi::{CStr, c_char, c_uint};
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::c::{clog, damage_event_create};

/// `StatusEffectType`: a C enum, so 4 bytes and unsigned (no negative
/// values). Callers may pass any value; unknown types are named "Unknown"
/// and have no tick effect.
pub type StatusEffectType = c_uint;
/// `EFFECT_BURNING`.
pub const EFFECT_BURNING: StatusEffectType = 0;
/// `EFFECT_POISON`.
pub const EFFECT_POISON: StatusEffectType = 1;
/// `EFFECT_FREEZING`.
pub const EFFECT_FREEZING: StatusEffectType = 2;
/// `EFFECT_HEALING`.
pub const EFFECT_HEALING: StatusEffectType = 3;
/// `EFFECT_SHIELD`.
pub const EFFECT_SHIELD: StatusEffectType = 4;
/// `EFFECT_SPEED`.
pub const EFFECT_SPEED: StatusEffectType = 5;

/// `DAMAGE_TYPE_FIRE`.
pub const DAMAGE_TYPE_FIRE: c_uint = 3;
/// `DAMAGE_TYPE_POISON`.
pub const DAMAGE_TYPE_POISON: c_uint = 5;
/// `DAMAGE_TYPE_TRUE`.
pub const DAMAGE_TYPE_TRUE: c_uint = 10;
/// `DAMAGE_FLAG_HEAL`.
pub const DAMAGE_FLAG_HEAL: u32 = 1 << 8;

const MAX_ACTIVE_EFFECTS: usize = 16;
const MAX_STATUS_EFFECTS: usize = 1024;
const EFFECT_UPDATE_INTERVAL: f32 = 0.1;
const EFFECT_STACK_LIMIT: u32 = 10;

/// `struct Entity { u32 id : 24; u32 generation : 8; }`: one 32-bit word,
/// the id in the low 24 bits.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entity {
    /// The whole word.
    pub bits: u32,
}

impl Entity {
    /// `(Entity){.id = id}`: the id truncated to 24 bits, generation 0.
    #[allow(clippy::cast_possible_truncation, reason = "a 24-bit bitfield")]
    const fn from_id(id: u64) -> Self {
        Self {
            bits: (id as u32) & 0x00FF_FFFF,
        }
    }
}

/// The leading fields of `DamageEvent` (`gameplay/combat/damage.h`), up to
/// the flags this module sets on a heal.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
#[allow(missing_docs, reason = "fields mirror the C header one for one")]
pub struct DamageEventHead {
    pub source: Entity,
    pub target: Entity,
    pub base_amount: f32,
    pub final_amount: f32,
    pub damage_type: c_uint,
    pub flags: u32,
}

/// `ActiveEffectInfo`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[allow(missing_docs, reason = "fields mirror the C header one for one")]
pub struct ActiveEffectInfo {
    pub effect_type: StatusEffectType,
    pub duration_remaining: f32,
    pub magnitude: f32,
}

/// `StatusEffectInstance`.
#[derive(Clone, Copy, Debug, Default)]
struct Instance {
    effect_type: StatusEffectType,
    duration: f32,
    duration_remaining: f32,
    magnitude: f32,
    tick_timer: f32,
    stack_count: u32,
    source_entity_id: u64,
    is_permanent: bool,
    is_active: bool,
}

/// `EntityStatusEffects`.
#[derive(Clone, Copy, Debug)]
struct EntityEffects {
    entity_id: u64,
    effects: [Instance; MAX_ACTIVE_EFFECTS],
    effect_count: u32,
    is_dirty: bool,
}

impl EntityEffects {
    fn new(entity_id: u64) -> Self {
        Self {
            entity_id,
            effects: [Instance::default(); MAX_ACTIVE_EFFECTS],
            effect_count: 0,
            is_dirty: true,
        }
    }

    fn live(&self) -> &[Instance] {
        &self.effects[..self.effect_count as usize]
    }

    /// `find_effect`: the first active effect of this type.
    fn find(&mut self, effect_type: StatusEffectType) -> Option<&mut Instance> {
        let n = self.effect_count as usize;
        self.effects[..n]
            .iter_mut()
            .find(|e| e.effect_type == effect_type && e.is_active)
    }

    fn has_active(&self) -> bool {
        self.live().iter().any(|e| e.is_active)
    }
}

/// `StatusEffectSystem`.
struct System {
    entities: Vec<EntityEffects>,
    is_initialized: bool,
    current_time: f32,
    update_timer: f32,
}

static SYSTEM: Mutex<System> = Mutex::new(System {
    entities: Vec::new(),
    is_initialized: false,
    current_time: 0.0,
    update_timer: 0.0,
});

fn system() -> MutexGuard<'static, System> {
    SYSTEM.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `memset(&g_status_system, 0, ...)`.
fn reset(s: &mut System) {
    s.entities = Vec::new();
    s.is_initialized = false;
    s.current_time = 0.0;
    s.update_timer = 0.0;
}

/// `fmaxf` from the C library, so ±0 and NaN come out the way the C build
/// gets them (glibc returns the first of two equal values; arm64's `fmaxnm`
/// prefers +0).
#[cfg(unix)]
fn c_fmaxf(x: f32, y: f32) -> f32 {
    unsafe extern "C" {
        fn fmaxf(x: f32, y: f32) -> f32;
    }
    // SAFETY: a pure libm function.
    unsafe { fmaxf(x, y) }
}

/// `fmaxf` where there is no C build to match.
#[cfg(not(unix))]
fn c_fmaxf(x: f32, y: f32) -> f32 {
    x.max(y)
}

/// `get_effect_name`.
const fn effect_name(effect_type: StatusEffectType) -> &'static CStr {
    match effect_type {
        EFFECT_BURNING => c"Burning",
        EFFECT_POISON => c"Poison",
        EFFECT_FREEZING => c"Freezing",
        EFFECT_HEALING => c"Healing",
        EFFECT_SHIELD => c"Shield",
        EFFECT_SPEED => c"Speed",
        _ => c"Unknown",
    }
}

fn name_ptr(effect_type: StatusEffectType) -> *const c_char {
    effect_name(effect_type).as_ptr()
}

/// `can_stack_with`: burning excludes freezing and healing excludes poison,
/// both ways.
const fn can_stack_with(effect_type: StatusEffectType, existing: StatusEffectType) -> bool {
    if effect_type == existing {
        return true;
    }
    match effect_type {
        EFFECT_BURNING => existing != EFFECT_FREEZING,
        EFFECT_FREEZING => existing != EFFECT_BURNING,
        EFFECT_HEALING => existing != EFFECT_POISON,
        EFFECT_POISON => existing != EFFECT_HEALING,
        _ => true,
    }
}

/// `apply_effect_logic`: counts the effect down, expires it, and every
/// 0.1 s of accumulated time applies its tick.
fn apply_effect_logic(effect: &mut Instance, entity_id: u64, delta_time: f32) {
    if !effect.is_active {
        return;
    }
    effect.duration_remaining -= delta_time;
    effect.tick_timer += delta_time;

    if !effect.is_permanent && effect.duration_remaining <= 0.0 {
        effect.is_active = false;
        clog!(
            DEBUG,
            c"Effect %s expired for entity %llu",
            name_ptr(effect.effect_type),
            entity_id
        );
        return;
    }

    // Tick only when the timer is at least the interval, as the C code does.
    // A NaN timer must not tick: `tick_timer < INTERVAL` is false for NaN, so
    // an early return on that test would let NaN through.
    let due = effect.tick_timer >= EFFECT_UPDATE_INTERVAL;
    if !due {
        return;
    }
    effect.tick_timer = 0.0;

    let source = Entity::from_id(effect.source_entity_id);
    let target = Entity::from_id(entity_id);
    let magnitude = effect.magnitude;
    match effect.effect_type {
        EFFECT_BURNING => {
            // SAFETY: the damage system takes entities by value.
            unsafe { damage_event_create(source, target, magnitude, DAMAGE_TYPE_FIRE) };
            clog!(
                DEBUG,
                c"Burning: Applied %.1f fire damage to entity %llu",
                f64::from(magnitude),
                entity_id
            );
        }
        EFFECT_POISON => {
            // SAFETY: as above.
            unsafe { damage_event_create(source, target, magnitude, DAMAGE_TYPE_POISON) };
            clog!(
                DEBUG,
                c"Poison: Applied %.1f poison damage to entity %llu",
                f64::from(magnitude),
                entity_id
            );
        }
        EFFECT_FREEZING => {
            clog!(
                DEBUG,
                c"Freezing: Slowed entity %llu by %.1f%%",
                entity_id,
                f64::from((1.0 - magnitude) * 100.0)
            );
        }
        EFFECT_HEALING => {
            // SAFETY: as above; the event is NULL or a live queue entry.
            unsafe {
                let heal = damage_event_create(source, target, magnitude, DAMAGE_TYPE_TRUE);
                if let Some(heal) = heal.as_mut() {
                    heal.flags |= DAMAGE_FLAG_HEAL;
                }
            }
            clog!(
                DEBUG,
                c"Healing: Healed entity %llu for %.1f HP",
                entity_id,
                f64::from(magnitude)
            );
        }
        EFFECT_SHIELD => {
            clog!(
                DEBUG,
                c"Shield: Entity %llu has %.1f shield points",
                entity_id,
                f64::from(magnitude)
            );
        }
        EFFECT_SPEED => {
            clog!(
                DEBUG,
                c"Speed: Entity %llu speed increased by %.1f%%",
                entity_id,
                f64::from((magnitude - 1.0) * 100.0)
            );
        }
        _ => {}
    }
}

/// `find_or_create_entity_effects`: the entity's index, appending an empty
/// entry if there is room.
fn find_or_create(s: &mut System, entity_id: u64) -> Option<usize> {
    if let Some(i) = s.entities.iter().position(|e| e.entity_id == entity_id) {
        return Some(i);
    }
    if s.entities.len() < MAX_STATUS_EFFECTS {
        s.entities.push(EntityEffects::new(entity_id));
        return Some(s.entities.len() - 1);
    }
    None
}

/// `add_effect`: a fresh slot (the first inactive one of all 16), unless a
/// mutually exclusive effect is active or the entity is full.
fn add_effect(e: &mut EntityEffects, effect_type: StatusEffectType) -> Option<&mut Instance> {
    if e.effect_count as usize >= MAX_ACTIVE_EFFECTS {
        return None;
    }
    if e.live()
        .iter()
        .any(|x| x.is_active && !can_stack_with(effect_type, x.effect_type))
    {
        return None;
    }
    let i = e.effects.iter().position(|x| !x.is_active)?;
    e.effects[i] = Instance {
        effect_type,
        is_active: true,
        stack_count: 1,
        ..Instance::default()
    };
    #[allow(clippy::cast_possible_truncation, reason = "i < 16")]
    if i as u32 >= e.effect_count {
        e.effect_count = i as u32 + 1;
    }
    e.is_dirty = true;
    Some(&mut e.effects[i])
}

/// `remove_effect`: deactivates the first slot of this type (active or not)
/// and trims inactive slots off the end.
fn remove_effect(e: &mut EntityEffects, effect_type: StatusEffectType) {
    let n = e.effect_count as usize;
    let Some(i) = e.effects[..n]
        .iter()
        .position(|x| x.effect_type == effect_type)
    else {
        return;
    };
    e.effects[i].is_active = false;
    e.is_dirty = true;
    while e.effect_count > 0 && !e.effects[e.effect_count as usize - 1].is_active {
        e.effect_count -= 1;
    }
    clog!(
        DEBUG,
        c"Removed effect %s from entity %llu",
        name_ptr(effect_type),
        e.entity_id
    );
}

/// `cleanup_entity_effects`: drops the entity (moving the last one into its
/// place) if none of its effects is active.
fn cleanup(s: &mut System, index: usize) {
    if index >= s.entities.len() {
        return;
    }
    if !s.entities[index].has_active() {
        s.entities.swap_remove(index);
    }
}

/// `status_sys_init`.
#[unsafe(no_mangle)]
pub extern "C" fn status_sys_init() {
    let mut s = system();
    if s.is_initialized {
        clog!(WARN, c"Status effects system already initialized");
        return;
    }
    reset(&mut s);
    s.is_initialized = true;
    clog!(INFO, c"Status effects system initialized");
}

/// `status_sys_shutdown`.
#[unsafe(no_mangle)]
pub extern "C" fn status_sys_shutdown() {
    let mut s = system();
    if !s.is_initialized {
        return;
    }
    reset(&mut s);
    clog!(INFO, c"Status effects system shutdown");
}

/// `status_sys_update`: ticks every active effect, then drops entities that
/// had none active at the start of the tick.
#[unsafe(no_mangle)]
pub extern "C" fn status_sys_update(delta_time: f32) {
    let mut s = system();
    if !s.is_initialized {
        return;
    }
    s.current_time += delta_time;
    s.update_timer += delta_time;

    let mut i = 0;
    while i < s.entities.len() {
        let e = &mut s.entities[i];
        let entity_id = e.entity_id;
        let n = e.effect_count as usize;
        let mut has_active = false;
        for effect in &mut e.effects[..n] {
            if effect.is_active {
                has_active = true;
                apply_effect_logic(effect, entity_id, delta_time);
            }
        }
        if has_active {
            i += 1;
        } else {
            // The C loop removes the entity and visits the one moved into
            // its place next.
            cleanup(&mut s, i);
        }
    }
}

/// `status_sys_apply_effect`: stacks onto an active effect of the same type
/// (up to 10: magnitudes add, the longer duration wins) or adds a new one; a
/// duration of 0 or less is permanent.
#[unsafe(no_mangle)]
pub extern "C" fn status_sys_apply_effect(
    entity_id: u64,
    effect_type: StatusEffectType,
    duration: f32,
    magnitude: f32,
) {
    let mut s = system();
    if !s.is_initialized {
        return;
    }
    apply_locked(&mut s, entity_id, effect_type, duration, magnitude);
}

fn apply_locked(
    s: &mut System,
    entity_id: u64,
    effect_type: StatusEffectType,
    duration: f32,
    magnitude: f32,
) {
    let Some(index) = find_or_create(s, entity_id) else {
        clog!(
            WARN,
            c"Failed to apply effect %s to entity %llu - system full",
            name_ptr(effect_type),
            entity_id
        );
        return;
    };
    let e = &mut s.entities[index];

    if let Some(existing) = e.find(effect_type) {
        if existing.stack_count < EFFECT_STACK_LIMIT {
            existing.stack_count += 1;
            existing.magnitude += magnitude;
            existing.duration_remaining = c_fmaxf(existing.duration_remaining, duration);
            clog!(
                DEBUG,
                c"Stacked effect %s on entity %llu (stack count: %u, magnitude: %.1f)",
                name_ptr(effect_type),
                entity_id,
                existing.stack_count,
                f64::from(existing.magnitude)
            );
        } else {
            clog!(
                DEBUG,
                c"Effect %s on entity %llu reached stack limit",
                name_ptr(effect_type),
                entity_id
            );
        }
        return;
    }

    let Some(effect) = add_effect(e, effect_type) else {
        clog!(
            WARN,
            c"Failed to add effect %s to entity %llu - entity full",
            name_ptr(effect_type),
            entity_id
        );
        return;
    };
    effect.duration = duration;
    effect.duration_remaining = duration;
    effect.magnitude = magnitude;
    effect.tick_timer = 0.0;
    effect.is_permanent = duration <= 0.0;
    clog!(
        DEBUG,
        c"Applied effect %s to entity %llu (duration: %.1f, magnitude: %.1f)",
        name_ptr(effect_type),
        entity_id,
        f64::from(duration),
        f64::from(magnitude)
    );
}

/// `status_sys_apply_effect_with_source`: applies the effect, then records
/// the source on the active effect of that type. Like the C code, the second
/// half runs even when the system is not initialised.
#[unsafe(no_mangle)]
pub extern "C" fn status_sys_apply_effect_with_source(
    entity_id: u64,
    effect_type: StatusEffectType,
    duration: f32,
    magnitude: f32,
    source_entity_id: u64,
) {
    let mut s = system();
    if s.is_initialized {
        apply_locked(&mut s, entity_id, effect_type, duration, magnitude);
    }
    if let Some(index) = find_or_create(&mut s, entity_id) {
        if let Some(effect) = s.entities[index].find(effect_type) {
            effect.source_entity_id = source_entity_id;
            clog!(
                DEBUG,
                c"Set effect %s source to entity %llu",
                name_ptr(effect_type),
                source_entity_id
            );
        }
    }
}

/// `status_sys_remove_effect`.
#[unsafe(no_mangle)]
pub extern "C" fn status_sys_remove_effect(entity_id: u64, effect_type: StatusEffectType) {
    let mut s = system();
    if !s.is_initialized {
        return;
    }
    if let Some(index) = find_or_create(&mut s, entity_id) {
        remove_effect(&mut s.entities[index], effect_type);
    }
}

/// `status_sys_clear_all_effects`: as in C, this only drops the entity when
/// none of its effects is active.
#[unsafe(no_mangle)]
pub extern "C" fn status_sys_clear_all_effects(entity_id: u64) {
    let mut s = system();
    if !s.is_initialized {
        return;
    }
    if let Some(i) = s.entities.iter().position(|e| e.entity_id == entity_id) {
        clog!(DEBUG, c"Cleared all effects from entity %llu", entity_id);
        cleanup(&mut s, i);
    }
}

/// Runs `f` on the entity's active effect of this type, creating an empty
/// entry for an unknown entity the way the C queries do.
fn query<T>(
    entity_id: u64,
    effect_type: StatusEffectType,
    none: T,
    f: impl FnOnce(&Instance) -> T,
) -> T {
    let mut s = system();
    if !s.is_initialized {
        return none;
    }
    let Some(index) = find_or_create(&mut s, entity_id) else {
        return none;
    };
    s.entities[index].find(effect_type).map_or(none, |e| f(e))
}

/// `status_sys_has_effect`.
#[unsafe(no_mangle)]
pub extern "C" fn status_sys_has_effect(entity_id: u64, effect_type: StatusEffectType) -> bool {
    query(entity_id, effect_type, false, |_| true)
}

/// `status_sys_get_effect_magnitude`.
#[unsafe(no_mangle)]
pub extern "C" fn status_sys_get_effect_magnitude(
    entity_id: u64,
    effect_type: StatusEffectType,
) -> f32 {
    query(entity_id, effect_type, 0.0, |e| e.magnitude)
}

/// `status_sys_get_effect_remaining_time`.
#[unsafe(no_mangle)]
pub extern "C" fn status_sys_get_effect_remaining_time(
    entity_id: u64,
    effect_type: StatusEffectType,
) -> f32 {
    query(entity_id, effect_type, 0.0, |e| e.duration_remaining)
}

/// `status_sys_get_effect_stack_count`.
#[unsafe(no_mangle)]
pub extern "C" fn status_sys_get_effect_stack_count(
    entity_id: u64,
    effect_type: StatusEffectType,
) -> u32 {
    query(entity_id, effect_type, 0, |e| e.stack_count)
}

/// `status_sys_get_active_effects`: writes up to `max_count` active effects
/// and returns how many.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn status_sys_get_active_effects(
    entity_id: u64,
    out_effects: *mut ActiveEffectInfo,
    max_count: u32,
) -> u32 {
    let mut s = system();
    if !s.is_initialized || out_effects.is_null() {
        return 0;
    }
    let Some(index) = find_or_create(&mut s, entity_id) else {
        return 0;
    };
    let mut written = 0_u32;
    for effect in s.entities[index].live() {
        if written >= max_count {
            break;
        }
        if effect.is_active {
            // SAFETY: the caller provides room for `max_count` entries.
            unsafe {
                out_effects.add(written as usize).write(ActiveEffectInfo {
                    effect_type: effect.effect_type,
                    duration_remaining: effect.duration_remaining,
                    magnitude: effect.magnitude,
                });
            }
            written += 1;
        }
    }
    written
}

/// (entities, slots in use, active effects).
fn statistics(s: &System) -> (u32, u32, u32) {
    let mut total = 0_u32;
    let mut active = 0_u32;
    for e in &s.entities {
        for effect in e.live() {
            total += 1;
            if effect.is_active {
                active += 1;
            }
        }
    }
    #[allow(clippy::cast_possible_truncation, reason = "at most 1024 entities")]
    (s.entities.len() as u32, total, active)
}

/// `status_sys_get_statistics`. Unlike the other functions it does not check
/// that the system is initialised.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn status_sys_get_statistics(
    out_total_entities: *mut u32,
    out_total_effects: *mut u32,
    out_active_effects: *mut u32,
) {
    if out_total_entities.is_null() || out_total_effects.is_null() || out_active_effects.is_null() {
        return;
    }
    let (entities, total, active) = statistics(&system());
    // SAFETY: checked non-NULL; the caller passes valid pointers.
    unsafe {
        *out_total_entities = entities;
        *out_total_effects = total;
        *out_active_effects = active;
    }
}

fn debug_print_entity_locked(s: &mut System, entity_id: u64) {
    let Some(index) = find_or_create(s, entity_id) else {
        clog!(DEBUG, c"Entity %llu has no status effects", entity_id);
        return;
    };
    let e = &s.entities[index];
    clog!(DEBUG, c"=== Status Effects for Entity %llu ===", entity_id);
    clog!(DEBUG, c"Total effects: %u", e.effect_count);
    for effect in e.live() {
        if effect.is_active {
            clog!(
                DEBUG,
                c"  %s: magnitude=%.1f, remaining=%.1fs, stacks=%u, source=%llu",
                name_ptr(effect.effect_type),
                f64::from(effect.magnitude),
                f64::from(effect.duration_remaining),
                effect.stack_count,
                effect.source_entity_id
            );
        }
    }
    clog!(DEBUG, c"=================================");
}

/// `status_sys_debug_print_entity`: logs the entity's active effects.
#[unsafe(no_mangle)]
pub extern "C" fn status_sys_debug_print_entity(entity_id: u64) {
    let mut s = system();
    if !s.is_initialized {
        return;
    }
    debug_print_entity_locked(&mut s, entity_id);
}

/// `status_sys_debug_print_all`. The C code asks for statistics with a NULL
/// entity counter, which returns early, so the effect totals it logs are
/// always 0; that is kept.
#[unsafe(no_mangle)]
pub extern "C" fn status_sys_debug_print_all() {
    let mut s = system();
    if !s.is_initialized {
        return;
    }
    clog!(DEBUG, c"=== Status Effects System Status ===");
    #[allow(clippy::cast_possible_truncation, reason = "at most 1024 entities")]
    let count = s.entities.len() as u32;
    clog!(DEBUG, c"Total entities with effects: %u", count);
    clog!(DEBUG, c"Current time: %.2f", f64::from(s.current_time));
    clog!(DEBUG, c"Total effects: %u", 0_u32);
    clog!(DEBUG, c"Active effects: %u", 0_u32);
    // The C loop re-reads the count, and printing never adds entities here
    // (every printed id is already present).
    let mut i = 0;
    while i < s.entities.len() {
        let id = s.entities[i].entity_id;
        debug_print_entity_locked(&mut s, id);
        i += 1;
    }
    clog!(DEBUG, c"==================================");
}

/// `status_sys_is_initialized`.
#[unsafe(no_mangle)]
pub extern "C" fn status_sys_is_initialized() -> bool {
    system().is_initialized
}

#[cfg(test)]
mod tests;
