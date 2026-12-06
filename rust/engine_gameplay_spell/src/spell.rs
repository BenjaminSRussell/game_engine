//! Spell definitions and the element-combination registry, ported from
//! `src/engine/gameplay/magic/spell_system.c`.

use core::ffi::c_char;
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::c::clog;

/// `MAX_SPELL_ELEMENTS` (`gameplay/magic/spell_types.h`).
pub const MAX_SPELL_ELEMENTS: u32 = 5;

/// `MAX_REGISTERED_SPELLS`.
const MAX_REGISTERED_SPELLS: usize = 1024;
/// `MAX_COMBINATIONS`.
const MAX_COMBINATIONS: usize = 2048;

/// `SpellDefinition` (`gameplay/magic/spell_types.h`).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct SpellDefinition {
    /// Unique identifier.
    pub id: u32,
    /// Display name, NUL-terminated within 64 bytes.
    pub name: [c_char; 64],
    /// Description, NUL-terminated within 256 bytes.
    pub description: [c_char; 256],
    /// `SpellType`.
    pub spell_type: u32,
    /// `MagicElement` of the dominant element.
    pub primary_element: u32,
    /// Cost to cast.
    pub mana_cost: f32,
    /// Cooldown in seconds.
    pub cooldown: f32,
    /// Time to cast.
    pub cast_time: f32,
    /// Base damage value.
    pub base_damage: f32,
    /// Range in metres.
    pub range: f32,
    /// AOE radius, if applicable.
    pub radius: f32,
    /// Duration, if applicable.
    pub duration: f32,
    /// Name of the GAS ability to trigger, NUL-terminated within 64 bytes.
    pub ability_name: [c_char; 64],
}

/// `SpellCombination`: a set of elements, normalised by sorting.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct SpellCombination {
    /// `MagicElement` values; only the first `element_count` are meaningful.
    pub elements: [u32; MAX_SPELL_ELEMENTS as usize],
    /// Number of elements in use.
    pub element_count: u32,
}

#[derive(Clone, Copy)]
struct RegisteredCombination {
    combination: SpellCombination,
    spell_id: u32,
}

/// The registry. The vectors reserve their C-array capacity in `init`, so a
/// `SpellDefinition` pointer from `spell_system_get_spell` stays valid until
/// the next shutdown, as in C.
struct State {
    spells: Vec<SpellDefinition>,
    combinations: Vec<RegisteredCombination>,
    initialized: bool,
}

static STATE: Mutex<State> = Mutex::new(State {
    spells: Vec::new(),
    combinations: Vec::new(),
    initialized: false,
});

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `bool spell_system_init(void)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spell_system_init() -> bool {
    let mut s = state();
    if s.initialized {
        clog!(WARN, c"Spell system already initialized");
        return true;
    }
    s.spells.clear();
    s.combinations.clear();
    s.spells.reserve_exact(MAX_REGISTERED_SPELLS);
    s.combinations.reserve_exact(MAX_COMBINATIONS);
    s.initialized = true;
    clog!(INFO, c"Spell system initialized");
    true
}

/// `void spell_system_shutdown(void)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spell_system_shutdown() {
    let mut s = state();
    s.initialized = false;
    s.spells.clear();
    s.combinations.clear();
    clog!(INFO, c"Spell system shutdown");
}

/// `bool spell_system_register_spell(SpellDefinition spell)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spell_system_register_spell(spell: SpellDefinition) -> bool {
    let mut s = state();
    if !s.initialized {
        return false;
    }
    if s.spells.len() >= MAX_REGISTERED_SPELLS {
        clog!(ERROR, c"Cannot register spell: Max spells reached");
        return false;
    }
    if s.spells.iter().any(|existing| existing.id == spell.id) {
        clog!(
            ERROR,
            c"Cannot register spell: ID %u already exists",
            spell.id
        );
        return false;
    }
    s.spells.push(spell);
    clog!(
        INFO,
        c"Registered spell: %s (ID: %u)",
        spell.name.as_ptr(),
        spell.id
    );
    true
}

/// `bool spell_system_register_combination(const MagicElement *elements, u32
/// count, u32 spell_id)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spell_system_register_combination(
    elements: *const u32,
    count: u32,
    spell_id: u32,
) -> bool {
    let mut s = state();
    if !s.initialized {
        return false;
    }
    if count == 0 || count > MAX_SPELL_ELEMENTS {
        clog!(ERROR, c"Invalid element count for combination: %u", count);
        return false;
    }
    if s.combinations.len() >= MAX_COMBINATIONS {
        clog!(
            ERROR,
            c"Cannot register combination: Max combinations reached"
        );
        return false;
    }
    if !s.spells.iter().any(|spell| spell.id == spell_id) {
        clog!(
            ERROR,
            c"Cannot register combination for non-existent spell ID: %u",
            spell_id
        );
        return false;
    }

    let mut normalised = [0_u32; MAX_SPELL_ELEMENTS as usize];
    // SAFETY: the caller guarantees `count` readable elements at `elements`,
    // and `count <= MAX_SPELL_ELEMENTS` was checked above.
    unsafe {
        core::ptr::copy_nonoverlapping(elements, normalised.as_mut_ptr(), count as usize);
    }
    normalised[..count as usize].sort_unstable();

    s.combinations.push(RegisteredCombination {
        combination: SpellCombination {
            elements: normalised,
            element_count: count,
        },
        spell_id,
    });
    true
}

/// `u32 spell_system_combine(const MagicElement *elements, u32 count)`: the
/// spell of the first registered combination that matches, or 0.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spell_system_combine(elements: *const u32, count: u32) -> u32 {
    let s = state();
    if !s.initialized || count == 0 || count > MAX_SPELL_ELEMENTS {
        return 0;
    }

    let mut sorted = [0_u32; MAX_SPELL_ELEMENTS as usize];
    // SAFETY: as in `spell_system_register_combination`.
    unsafe {
        core::ptr::copy_nonoverlapping(elements, sorted.as_mut_ptr(), count as usize);
    }
    sorted[..count as usize].sort_unstable();

    let n = count as usize;
    for reg in &s.combinations {
        if reg.combination.element_count == count && reg.combination.elements[..n] == sorted[..n] {
            return reg.spell_id;
        }
    }
    0
}

/// `const SpellDefinition *spell_system_get_spell(u32 spell_id)`: NULL when
/// the spell is unknown or the system is not initialised.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spell_system_get_spell(spell_id: u32) -> *const SpellDefinition {
    let s = state();
    if !s.initialized {
        return core::ptr::null();
    }
    match s.spells.iter().find(|spell| spell.id == spell_id) {
        Some(spell) => core::ptr::from_ref(spell),
        None => core::ptr::null(),
    }
}

/// `const char *spell_system_get_element_name(MagicElement element)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spell_system_get_element_name(element: u32) -> *const c_char {
    let name: &core::ffi::CStr = match element {
        0 => c"None",
        1 => c"Fire",
        2 => c"Water",
        3 => c"Earth",
        4 => c"Air",
        5 => c"Lightning",
        6 => c"Ice",
        7 => c"Arcane",
        8 => c"Life",
        9 => c"Death",
        _ => c"Unknown",
    };
    name.as_ptr()
}
