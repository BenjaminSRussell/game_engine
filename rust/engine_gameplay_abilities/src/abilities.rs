//! The structs and functions of `gameplay/gameplay_abilities.h` and
//! `src/engine/gameplay/gameplay_abilities.c`.

use core::ffi::{c_char, c_void};
use core::mem::size_of;
use core::ptr;

use crate::c::{calloc, clog, free, strcmp, strlen, strncpy};

/// `MAX_ATTRIBUTES`.
pub const MAX_ATTRIBUTES: usize = 32;
/// `MAX_TAGS`.
pub const MAX_TAGS: usize = 64;
/// `MAX_ACTIVE_EFFECTS`.
pub const MAX_ACTIVE_EFFECTS: usize = 128;
/// `EFFECT_INSTANT` (`EffectDurationType`).
pub const EFFECT_INSTANT: u32 = 0;

/// `GameplayTag`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct GameplayTag {
    /// Hashed string.
    pub id: u32,
    /// Debug string.
    pub debug_string: [c_char; 64],
}

/// `GameplayAttribute`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct GameplayAttribute {
    /// Name, NUL-terminated within 32 bytes.
    pub name: [c_char; 32],
    /// Base value.
    pub base_value: f32,
    /// Current value: base plus modifiers.
    pub current_value: f32,
    /// Lower clamp.
    pub min_value: f32,
    /// Upper clamp.
    pub max_value: f32,
}

/// `AttributeSet`.
#[repr(C)]
pub struct AttributeSet {
    /// The attributes.
    pub attributes: [GameplayAttribute; MAX_ATTRIBUTES],
    /// How many are in use.
    pub attribute_count: u32,
}

/// `GameplayEffect`.
#[repr(C)]
pub struct GameplayEffect {
    /// Name, NUL-terminated within 64 bytes.
    pub name: [c_char; 64],
    /// `EffectDurationType`: 0 is instant.
    pub duration_type: u32,
    /// Duration in seconds.
    pub duration: f32,
    /// Tick rate.
    pub period: f32,
    /// The attribute the effect changes, NUL-terminated within 32 bytes.
    pub target_attribute: [c_char; 32],
    /// The change applied to the attribute.
    pub magnitude: f32,
    /// Granted tags.
    pub granted_tags: [GameplayTag; 8],
    /// Tags that block the effect.
    pub blocked_by_tags: [GameplayTag; 8],
}

/// `ActiveGameplayEffect`.
#[repr(C)]
pub struct ActiveGameplayEffect {
    /// The effect, by reference.
    pub effect: *mut GameplayEffect,
    /// Start time.
    pub start_time: f32,
    /// Time left.
    pub time_remaining: f32,
    /// Stack count.
    pub stack_count: u32,
    /// Who applied the effect.
    pub source_actor: *mut c_void,
}

/// `AbilityStats`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct AbilityStats {
    /// How many times the ability was activated.
    pub activation_count: u32,
    /// Total time active.
    pub total_active_time: f32,
}

/// `AbilitySpec`.
#[repr(C)]
pub struct AbilitySpec {
    /// The ability, by reference.
    pub ability: *mut GameplayAbility,
    /// Whether the ability is active.
    pub is_active: bool,
    /// Cooldown left.
    pub cooldown_remaining: f32,
    /// Statistics.
    pub stats: AbilityStats,
}

/// `bool (*can_activate)(void *owner, const AbilitySpec *spec)`.
pub type CanActivateFn = unsafe extern "C" fn(*mut c_void, *const AbilitySpec) -> bool;
/// `void (*on_activate)(void *owner, AbilitySpec *spec)` and `on_end`.
pub type AbilityHookFn = unsafe extern "C" fn(*mut c_void, *mut AbilitySpec);

/// `GameplayAbility`.
#[repr(C)]
pub struct GameplayAbility {
    /// Name, NUL-terminated within 64 bytes.
    pub name: [c_char; 64],
    /// Tags that block the ability.
    pub activation_blocked_tags: [GameplayTag; 4],
    /// Tags the ability requires.
    pub activation_required_tags: [GameplayTag; 4],
    /// Cost effect, or NULL.
    pub cost_effect: *mut GameplayEffect,
    /// Cooldown effect, or NULL.
    pub cooldown_effect: *mut GameplayEffect,
    /// The activation check. Required.
    pub can_activate: CanActivateFn,
    /// Called on activation. Required.
    pub on_activate: AbilityHookFn,
    /// Called when a running ability is cancelled, or NULL.
    pub on_end: Option<AbilityHookFn>,
}

/// `AbilitySystemComponent`.
#[repr(C)]
pub struct AbilitySystemComponent {
    /// The attributes.
    pub attribute_set: *mut AttributeSet,
    /// The abilities.
    pub abilities: [AbilitySpec; 32],
    /// How many are in use.
    pub ability_count: u32,
    /// The active effects.
    pub active_effects: [ActiveGameplayEffect; MAX_ACTIVE_EFFECTS],
    /// How many are in use.
    pub active_effect_count: u32,
    /// The active tags.
    pub active_tags: [GameplayTag; MAX_TAGS],
    /// How many are in use.
    pub active_tag_count: u32,
    /// The owning actor.
    pub owner_actor: *mut c_void,
}

/// `AbilitySystemComponent *gas_create_component(void *owner)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gas_create_component(owner: *mut c_void) -> *mut AbilitySystemComponent {
    // SAFETY: calloc returns zeroed memory of the struct's size, or NULL.
    let comp =
        unsafe { calloc(1, size_of::<AbilitySystemComponent>()) }.cast::<AbilitySystemComponent>();
    if comp.is_null() {
        return comp;
    }
    // SAFETY: `comp` is a fresh, zeroed allocation of the right size.
    unsafe {
        (*comp).owner_actor = owner;
        (*comp).attribute_set = calloc(1, size_of::<AttributeSet>()).cast::<AttributeSet>();
    }
    clog!(INFO, c"GAS Component created");
    comp
}

/// `void gas_give_ability(AbilitySystemComponent *comp, GameplayAbility *ability)`.
///
/// # Safety
///
/// `comp` must be a live component; `ability` must outlive it.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gas_give_ability(
    comp: *mut AbilitySystemComponent,
    ability: *mut GameplayAbility,
) {
    // SAFETY: `comp` is live, per the caller.
    unsafe {
        if (*comp).ability_count >= 32 {
            return;
        }
        let spec = &mut (*comp).abilities[(*comp).ability_count as usize];
        spec.ability = ability;
        spec.is_active = false;
        spec.cooldown_remaining = 0.0;
        spec.stats.activation_count = 0;
        spec.stats.total_active_time = 0.0;
        (*comp).ability_count += 1;
    }
}

/// `strcmp(name_field, name) == 0` for a NUL-terminated field.
///
/// # Safety
///
/// Both pointers must be NUL-terminated strings.
unsafe fn same_name(field: *const c_char, name: *const c_char) -> bool {
    // SAFETY: both are NUL-terminated, per the caller.
    unsafe { strcmp(field, name) == 0 }
}

/// Clamps `value` to the attribute's range, as the C code does.
fn clamp_attribute(attr: &mut GameplayAttribute) {
    if attr.current_value > attr.max_value {
        attr.current_value = attr.max_value;
    }
    if attr.current_value < attr.min_value {
        attr.current_value = attr.min_value;
    }
}

/// `void gas_apply_effect_to_self(comp, effect, source)`.
///
/// # Safety
///
/// `comp` and `effect` must be NULL or live; `effect` must outlive the component.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gas_apply_effect_to_self(
    comp: *mut AbilitySystemComponent,
    effect: *mut GameplayEffect,
    source: *mut c_void,
) {
    if comp.is_null() || effect.is_null() {
        return;
    }
    // SAFETY: both are live, per the caller.
    unsafe {
        let set = (*comp).attribute_set;
        if set.is_null() {
            return;
        }

        if (*effect).duration_type == EFFECT_INSTANT {
            if strlen((*effect).target_attribute.as_ptr()) > 0 {
                for i in 0..(*set).attribute_count as usize {
                    let attr = &mut (*set).attributes[i];
                    if same_name(attr.name.as_ptr(), (*effect).target_attribute.as_ptr()) {
                        attr.current_value += (*effect).magnitude;
                        clamp_attribute(attr);
                        clog!(
                            DEBUG,
                            c"Applied instant effect '%s' to '%s': %.2f",
                            (*effect).name.as_ptr(),
                            (*effect).target_attribute.as_ptr(),
                            f64::from((*effect).magnitude)
                        );
                    }
                }
            }
        } else if ((*comp).active_effect_count as usize) < MAX_ACTIVE_EFFECTS {
            let slot = &mut (*comp).active_effects[(*comp).active_effect_count as usize];
            (*comp).active_effect_count += 1;
            slot.effect = effect;
            slot.time_remaining = (*effect).duration;
            slot.start_time = 0.0;
            slot.source_actor = source;
            slot.stack_count = 1;
            clog!(
                DEBUG,
                c"Applied duration effect '%s' for %.2fs",
                (*effect).name.as_ptr(),
                f64::from((*effect).duration)
            );
        }
    }
}

/// `bool gas_try_activate_ability(comp, ability_name)`.
///
/// # Safety
///
/// `comp` must be live; `ability_name` must be NUL-terminated.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gas_try_activate_ability(
    comp: *mut AbilitySystemComponent,
    ability_name: *const c_char,
) -> bool {
    // SAFETY: `comp` is live and `ability_name` NUL-terminated, per the caller.
    unsafe {
        for i in 0..(*comp).ability_count as usize {
            let spec: *mut AbilitySpec = &mut (*comp).abilities[i];
            let ability = (*spec).ability;
            if !same_name((*ability).name.as_ptr(), ability_name) {
                continue;
            }
            let owner = (*comp).owner_actor;
            if ((*ability).can_activate)(owner, spec) {
                if (*spec).cooldown_remaining > 0.0 {
                    return false;
                }
                if !(*ability).cost_effect.is_null() {
                    gas_apply_effect_to_self(comp, (*ability).cost_effect, owner);
                }
                if !(*ability).cooldown_effect.is_null() {
                    gas_apply_effect_to_self(comp, (*ability).cooldown_effect, owner);
                    (*spec).cooldown_remaining = (*(*ability).cooldown_effect).duration;
                }
                (*spec).is_active = true;
                (*spec).stats.activation_count += 1;
                ((*ability).on_activate)(owner, spec);
                return true;
            }
        }
    }
    false
}

/// `void gas_cancel_ability(comp, ability_name)`.
///
/// # Safety
///
/// `comp` must be live; `ability_name` must be NUL-terminated.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gas_cancel_ability(
    comp: *mut AbilitySystemComponent,
    ability_name: *const c_char,
) {
    // SAFETY: as for `gas_try_activate_ability`.
    unsafe {
        for i in 0..(*comp).ability_count as usize {
            let spec: *mut AbilitySpec = &mut (*comp).abilities[i];
            let ability = (*spec).ability;
            if !same_name((*ability).name.as_ptr(), ability_name) {
                continue;
            }
            if (*spec).is_active {
                (*spec).is_active = false;
                if let Some(on_end) = (*ability).on_end {
                    on_end((*comp).owner_actor, spec);
                }
            }
            return;
        }
    }
}

/// `void gas_destroy_component(comp)`.
///
/// # Safety
///
/// `comp` must be NULL or a component from `gas_create_component`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gas_destroy_component(comp: *mut AbilitySystemComponent) {
    if comp.is_null() {
        return;
    }
    // SAFETY: `comp` came from `gas_create_component`, per the caller.
    unsafe {
        if !(*comp).attribute_set.is_null() {
            free((*comp).attribute_set.cast());
        }
        free(comp.cast());
    }
    clog!(INFO, c"GAS Component destroyed");
}

/// `void gas_update(comp, delta_time)`.
///
/// # Safety
///
/// `comp` must be NULL or live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gas_update(comp: *mut AbilitySystemComponent, delta_time: f32) {
    if comp.is_null() {
        return;
    }
    // SAFETY: `comp` is live, per the caller.
    unsafe {
        for i in 0..(*comp).ability_count as usize {
            let spec = &mut (*comp).abilities[i];
            if spec.is_active {
                spec.stats.total_active_time += delta_time;
            }
            if spec.cooldown_remaining > 0.0 {
                spec.cooldown_remaining -= delta_time;
                if spec.cooldown_remaining < 0.0 {
                    spec.cooldown_remaining = 0.0;
                }
            }
        }

        // Expired effects are removed by swapping in the last one, and that
        // slot is checked again, as in C (`i--` on an unsigned index).
        let mut i: u32 = 0;
        while i < (*comp).active_effect_count {
            let ae = &mut (*comp).active_effects[i as usize];
            if ae.time_remaining > 0.0 {
                ae.time_remaining -= delta_time;
                if ae.time_remaining <= 0.0 {
                    let last = (*comp).active_effect_count - 1;
                    (*comp).active_effects[i as usize] =
                        ptr::read(&(*comp).active_effects[last as usize]);
                    (*comp).active_effect_count -= 1;
                    i = i.wrapping_sub(1);
                }
            }
            i = i.wrapping_add(1);
        }
    }
}

/// `void gas_add_attribute(comp, attribute_name, value, max)`.
///
/// # Safety
///
/// `comp` must be NULL or live; `attribute_name` must be NULL or NUL-terminated.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gas_add_attribute(
    comp: *mut AbilitySystemComponent,
    attribute_name: *const c_char,
    value: f32,
    max: f32,
) {
    if comp.is_null() || attribute_name.is_null() {
        return;
    }
    // SAFETY: `comp` is live and its attribute set allocated, per the caller.
    unsafe {
        let set = (*comp).attribute_set;
        if set.is_null() {
            return;
        }
        if (*set).attribute_count as usize >= MAX_ATTRIBUTES {
            return;
        }
        let index = (*set).attribute_count as usize;
        let attr = &mut (*set).attributes[index];
        strncpy(attr.name.as_mut_ptr(), attribute_name, 31);
        attr.name[31] = 0;
        attr.base_value = value;
        attr.current_value = value;
        attr.max_value = max;
        attr.min_value = 0.0;
        (*set).attribute_count += 1;
        clog!(
            DEBUG,
            c"Added attribute '%s' with value %.2f/%.2f",
            attribute_name,
            f64::from(value),
            f64::from(max)
        );
    }
}

/// `void gas_set_attribute_value(comp, attribute_name, value)`.
///
/// # Safety
///
/// As for `gas_add_attribute`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gas_set_attribute_value(
    comp: *mut AbilitySystemComponent,
    attribute_name: *const c_char,
    value: f32,
) {
    if comp.is_null() || attribute_name.is_null() {
        return;
    }
    // SAFETY: as for `gas_add_attribute`.
    unsafe {
        let set = (*comp).attribute_set;
        if set.is_null() {
            return;
        }
        for i in 0..(*set).attribute_count as usize {
            let attr = &mut (*set).attributes[i];
            if same_name(attr.name.as_ptr(), attribute_name) {
                attr.current_value = value;
                clamp_attribute(attr);
                clog!(
                    DEBUG,
                    c"Set attribute '%s' to %.2f",
                    attribute_name,
                    f64::from(attr.current_value)
                );
                return;
            }
        }
    }
}

/// `f32 gas_get_attribute_value(comp, attribute_name)`: 0 when unknown.
///
/// # Safety
///
/// As for `gas_add_attribute`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gas_get_attribute_value(
    comp: *mut AbilitySystemComponent,
    attribute_name: *const c_char,
) -> f32 {
    if comp.is_null() || attribute_name.is_null() {
        return 0.0;
    }
    // SAFETY: as for `gas_add_attribute`.
    unsafe {
        let set = (*comp).attribute_set;
        if set.is_null() {
            return 0.0;
        }
        for i in 0..(*set).attribute_count as usize {
            let attr = &(*set).attributes[i];
            if same_name(attr.name.as_ptr(), attribute_name) {
                return attr.current_value;
            }
        }
    }
    0.0
}

/// `void gas_remove_effect(comp, effect_name)`.
///
/// # Safety
///
/// `comp` must be NULL or live; `effect_name` must be NUL-terminated.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gas_remove_effect(
    comp: *mut AbilitySystemComponent,
    effect_name: *const c_char,
) {
    if comp.is_null() {
        return;
    }
    // SAFETY: `comp` is live, and each active effect points at a live effect.
    unsafe {
        let mut i: u32 = 0;
        while i < (*comp).active_effect_count {
            if same_name(
                (*(*comp).active_effects[i as usize].effect).name.as_ptr(),
                effect_name,
            ) {
                let last = (*comp).active_effect_count - 1;
                (*comp).active_effects[i as usize] =
                    ptr::read(&(*comp).active_effects[last as usize]);
                (*comp).active_effect_count -= 1;
                i = i.wrapping_sub(1);
            }
            i = i.wrapping_add(1);
        }
    }
}

/// `bool gas_has_tag(comp, tag_string)`: always false, as in C.
#[unsafe(no_mangle)]
pub extern "C" fn gas_has_tag(
    comp: *mut AbilitySystemComponent,
    _tag_string: *const c_char,
) -> bool {
    let _ = comp;
    false
}

/// `void gas_grant_ability(comp, ability)`.
///
/// # Safety
///
/// As for `gas_give_ability`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gas_grant_ability(
    comp: *mut AbilitySystemComponent,
    ability: *mut GameplayAbility,
) {
    if comp.is_null() || ability.is_null() {
        return;
    }
    // SAFETY: as for `gas_give_ability`.
    unsafe {
        gas_give_ability(comp, ability);
        clog!(
            INFO,
            c"Granted ability '%s' to entity",
            (*ability).name.as_ptr()
        );
    }
}

/// `bool gas_activate_ability(comp, ability_name)`.
///
/// # Safety
///
/// As for `gas_try_activate_ability`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gas_activate_ability(
    comp: *mut AbilitySystemComponent,
    ability_name: *const c_char,
) -> bool {
    if comp.is_null() || ability_name.is_null() {
        return false;
    }
    // SAFETY: as for `gas_try_activate_ability`.
    unsafe {
        if !gas_can_activate(comp, ability_name) {
            clog!(
                WARN,
                c"Cannot activate ability '%s' - prerequisites not met",
                ability_name
            );
            return false;
        }
        gas_try_activate_ability(comp, ability_name)
    }
}

/// `bool gas_can_activate(comp, ability_name)`.
///
/// # Safety
///
/// As for `gas_try_activate_ability`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gas_can_activate(
    comp: *mut AbilitySystemComponent,
    ability_name: *const c_char,
) -> bool {
    if comp.is_null() || ability_name.is_null() {
        return false;
    }
    // SAFETY: as for `gas_try_activate_ability`.
    unsafe {
        for i in 0..(*comp).ability_count as usize {
            let spec = &(*comp).abilities[i];
            if !same_name((*spec.ability).name.as_ptr(), ability_name) {
                continue;
            }
            if spec.cooldown_remaining > 0.0 {
                clog!(
                    DEBUG,
                    c"Ability '%s' on cooldown for %.2f seconds",
                    ability_name,
                    f64::from(spec.cooldown_remaining)
                );
                return false;
            }
            if spec.is_active {
                clog!(DEBUG, c"Ability '%s' already active", ability_name);
                return false;
            }
            let cost = (*spec.ability).cost_effect;
            if !cost.is_null() && strlen((*cost).target_attribute.as_ptr()) > 0 {
                let value = gas_get_attribute_value(comp, (*cost).target_attribute.as_ptr());
                if value + (*cost).magnitude < 0.0 {
                    clog!(
                        DEBUG,
                        c"Not enough resource '%s' for ability '%s'",
                        (*cost).target_attribute.as_ptr(),
                        ability_name
                    );
                    return false;
                }
            }
            return true;
        }
    }
    clog!(WARN, c"Ability '%s' not found", ability_name);
    false
}

/// `bool gas_get_ability_stats(comp, ability_name, out_stats)`.
///
/// # Safety
///
/// `out_stats` must be NULL or writable; as for `gas_try_activate_ability`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gas_get_ability_stats(
    comp: *mut AbilitySystemComponent,
    ability_name: *const c_char,
    out_stats: *mut AbilityStats,
) -> bool {
    if comp.is_null() || ability_name.is_null() || out_stats.is_null() {
        return false;
    }
    // SAFETY: as stated above.
    unsafe {
        for i in 0..(*comp).ability_count as usize {
            let spec = &(*comp).abilities[i];
            if !spec.ability.is_null() && same_name((*spec.ability).name.as_ptr(), ability_name) {
                *out_stats = spec.stats;
                return true;
            }
        }
    }
    false
}
