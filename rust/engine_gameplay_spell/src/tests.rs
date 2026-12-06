//! Unit tests for the spell registry. They port the behaviour of the original
//! `tests/spell_combination_test.c`: Fire+Fire and Fire+Water resolve to their
//! spells in either order, and an unknown pair invents no spell. The logger is
//! the stub in `lib.rs`.

use core::ffi::CStr;

use crate::spell::{
    SpellDefinition, spell_system_combine, spell_system_get_element_name, spell_system_get_spell,
    spell_system_init, spell_system_register_combination, spell_system_register_spell,
    spell_system_shutdown,
};
use crate::test_stubs::serial;

const FIRE: u32 = 1;
const WATER: u32 = 2;
const EARTH: u32 = 3;

/// A zeroed definition with the given id and name.
fn spell(id: u32, name: &str) -> SpellDefinition {
    // SAFETY: every field of `SpellDefinition` is an integer, a float or an
    // array of `c_char`, for which all-zero bytes are valid.
    let mut s: SpellDefinition = unsafe { core::mem::zeroed() };
    s.id = id;
    for (dst, b) in s.name.iter_mut().zip(name.bytes()) {
        *dst = b as core::ffi::c_char;
    }
    s
}

fn combine(elements: &[u32]) -> u32 {
    // SAFETY: the slice is valid for `len` reads.
    unsafe { spell_system_combine(elements.as_ptr(), elements.len() as u32) }
}

fn register_combination(elements: &[u32], spell_id: u32) -> bool {
    // SAFETY: the slice is valid for `len` reads.
    unsafe { spell_system_register_combination(elements.as_ptr(), elements.len() as u32, spell_id) }
}

/// Initialises the registry with a Fire spell (1), a Water spell (2), a
/// Fire+Water spell (3) and the Fire+Fire combination.
fn setup() {
    // SAFETY: the registry is process-wide; `serial()` keeps tests apart.
    unsafe {
        spell_system_shutdown();
        assert!(spell_system_init());
        assert!(spell_system_register_spell(spell(10, "Fireball")));
        assert!(spell_system_register_spell(spell(11, "Steam")));
    }
    assert!(register_combination(&[FIRE, FIRE], 10));
    assert!(register_combination(&[FIRE, WATER], 11));
}

#[test]
fn fire_fire_resolves_to_its_spell() {
    let _g = serial();
    setup();
    assert_eq!(combine(&[FIRE, FIRE]), 10);
}

#[test]
fn fire_water_resolves_in_either_order() {
    let _g = serial();
    setup();
    assert_eq!(combine(&[FIRE, WATER]), 11);
    assert_eq!(combine(&[WATER, FIRE]), 11);
}

#[test]
fn an_unknown_pair_invents_no_spell() {
    let _g = serial();
    setup();
    assert_eq!(combine(&[EARTH, EARTH]), 0);
    assert_eq!(combine(&[FIRE, EARTH]), 0);
}

#[test]
fn empty_and_oversized_inputs_resolve_to_nothing() {
    let _g = serial();
    setup();
    assert_eq!(combine(&[]), 0);
    assert_eq!(combine(&[FIRE, FIRE, FIRE, FIRE, FIRE, FIRE]), 0);
}

#[test]
fn duplicate_spell_id_is_refused() {
    let _g = serial();
    setup();
    // SAFETY: serialised registry access.
    assert!(!unsafe { spell_system_register_spell(spell(10, "Again")) });
}

#[test]
fn combination_needs_a_registered_spell() {
    let _g = serial();
    setup();
    assert!(!register_combination(&[EARTH], 99));
    assert!(!register_combination(&[], 10));
}

#[test]
fn registration_fails_before_init() {
    let _g = serial();
    // SAFETY: serialised registry access.
    unsafe {
        spell_system_shutdown();
        assert!(!spell_system_register_spell(spell(1, "x")));
        assert!(spell_system_get_spell(1).is_null());
        assert_eq!(combine(&[FIRE]), 0);
    }
}

#[test]
fn get_spell_returns_the_registered_definition() {
    let _g = serial();
    setup();
    // SAFETY: the pointer is valid until shutdown, and it is read here.
    unsafe {
        let p = spell_system_get_spell(11);
        assert!(!p.is_null());
        let name = CStr::from_ptr((*p).name.as_ptr());
        assert_eq!(name.to_str().unwrap(), "Steam");
        assert!(spell_system_get_spell(404).is_null());
    }
}

#[test]
fn element_names_match_the_c_table() {
    let _g = serial();
    let name = |e: u32| {
        // SAFETY: the function returns a static NUL-terminated string.
        unsafe { CStr::from_ptr(spell_system_get_element_name(e)) }
            .to_str()
            .unwrap()
            .to_owned()
    };
    assert_eq!(name(0), "None");
    assert_eq!(name(9), "Death");
    assert_eq!(name(10), "Unknown");
}
