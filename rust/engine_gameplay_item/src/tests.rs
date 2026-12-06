//! Unit tests for the item database. They check the behaviour of
//! `src/engine/gameplay/inventory/item_db.c`: explicit ids, duplicate and
//! capacity refusal, name truncation, raw stack limits and the stack created
//! from a template. The logger is the stub in `lib.rs`.

use core::ffi::CStr;
use core::ptr;

use crate::item::{
    Item, ItemData, ItemStack, WeaponData, item_create_stack, item_create_stack_by_name,
    item_database_exists, item_database_get, item_database_get_by_name, item_database_get_count,
    item_database_get_items_by_rarity, item_database_get_items_by_type,
    item_database_get_max_stack, item_database_get_value, item_database_get_weight,
    item_database_init, item_database_register, item_database_shutdown, item_stack_clone,
};
use crate::test_stubs::serial;

const WEAPON: u32 = 0;
const POTION: u32 = 2;

/// A template with the given id, name, type, rarity and stack limit.
fn template(id: u32, name: &CStr, item_type: u32, rarity: u32, max_stack: u32) -> Item {
    Item {
        id,
        name: name.as_ptr(),
        description: ptr::null(),
        icon_path: ptr::null(),
        item_type,
        rarity,
        flags: 0,
        max_stack_size: max_stack,
        weight: 1.5,
        sell_value: 7,
        max_durability: 30,
        data: ItemData {
            weapon: WeaponData {
                damage: 4.0,
                attack_speed: 1.0,
                durability: 30,
            },
        },
    }
}

/// Registers `item`, which the test expects to succeed.
fn add(item: &Item) {
    assert!(unsafe { item_database_register(item) });
}

#[test]
fn register_keeps_explicit_ids_and_refuses_duplicates_and_overflow() {
    let _guard = serial();
    item_database_shutdown();
    assert!(!unsafe { item_database_register(&template(1, c"Early", WEAPON, 0, 1)) });

    assert!(item_database_init(2));
    assert!(!item_database_init(2), "a second init is refused");

    add(&template(1, c"Sword", WEAPON, 0, 1));
    assert!(
        !unsafe { item_database_register(&template(1, c"Again", WEAPON, 0, 1)) },
        "a duplicate id is refused"
    );
    add(&template(2, c"Potion", POTION, 0, 20));
    assert!(
        !unsafe { item_database_register(&template(3, c"Third", WEAPON, 0, 1)) },
        "the table is full"
    );

    assert_eq!(item_database_get_count(), 2);
    assert!(item_database_exists(1) && item_database_exists(2));
    assert!(!item_database_exists(0) && !item_database_exists(3));
    assert_eq!(unsafe { (*item_database_get(2)).id }, 2);
    assert!(item_database_get(3).is_null());
    item_database_shutdown();
    assert_eq!(item_database_get_count(), 0);
    assert!(item_database_get(1).is_null());
}

#[test]
fn lookups_by_name_and_raw_limits() {
    let _guard = serial();
    item_database_shutdown();
    assert!(item_database_init(0));
    add(&template(1, c"Sword", WEAPON, 0, 1));
    add(&template(2, c"Potion", POTION, 0, 20));
    add(&template(3, c"Axe", WEAPON, 0, 0));

    let found = unsafe { item_database_get_by_name(c"Potion".as_ptr()) };
    assert!(!found.is_null());
    assert_eq!(unsafe { (*found).id }, 2);
    assert!(unsafe { item_database_get_by_name(c"Nope".as_ptr()) }.is_null());

    assert_eq!(item_database_get_max_stack(2), 20);
    assert_eq!(item_database_get_max_stack(3), 0, "the limit is read raw");
    assert_eq!(item_database_get_max_stack(99), 1, "unknown ids read as 1");
    assert_eq!(item_database_get_value(1), 7);
    assert_eq!(item_database_get_weight(1), 1.5);
    assert_eq!(item_database_get_value(99), 0);
    item_database_shutdown();
}

#[test]
fn names_are_cut_to_63_bytes() {
    let _guard = serial();
    item_database_shutdown();
    assert!(item_database_init(0));
    let long = c"abcdefghijklmnopqrstuvwxyzabcdefghijklmnopqrstuvwxyzabcdefghijklmnopqrstuvwxyz";
    add(&template(1, long, WEAPON, 0, 1));

    let cut = c"abcdefghijklmnopqrstuvwxyzabcdefghijklmnopqrstuvwxyzabcdefghijk";
    assert_eq!(cut.to_bytes().len(), 63);
    assert!(!unsafe { item_database_get_by_name(cut.as_ptr()) }.is_null());
    assert!(unsafe { item_database_get_by_name(long.as_ptr()) }.is_null());
    item_database_shutdown();
}

#[test]
fn items_by_type_and_rarity_fill_the_output_in_order() {
    let _guard = serial();
    item_database_shutdown();
    assert!(item_database_init(0));
    add(&template(1, c"Sword", WEAPON, 1, 1));
    add(&template(2, c"Potion", POTION, 2, 20));
    add(&template(3, c"Axe", WEAPON, 1, 1));

    let mut out: [*const Item; 4] = [ptr::null(); 4];
    let n = unsafe { item_database_get_items_by_type(WEAPON, out.as_mut_ptr(), 4) };
    assert_eq!(n, 2);
    assert_eq!(unsafe { (*out[0]).id }, 1);
    assert_eq!(unsafe { (*out[1]).id }, 3);

    let n = unsafe { item_database_get_items_by_type(WEAPON, out.as_mut_ptr(), 1) };
    assert_eq!(n, 1, "the output limit caps the write");
    assert_eq!(unsafe { (*out[0]).id }, 1);

    let n = unsafe { item_database_get_items_by_rarity(1, out.as_mut_ptr(), 4) };
    assert_eq!(n, 2);
    assert_eq!(
        unsafe { item_database_get_items_by_rarity(1, ptr::null_mut(), 4) },
        0
    );
    item_database_shutdown();
}

#[test]
fn create_stack_uses_the_template_without_clamping() {
    let _guard = serial();
    item_database_shutdown();
    assert!(item_database_init(0));
    add(&template(1, c"Potion", POTION, 0, 20));

    let s = item_create_stack(1, 0);
    assert_eq!(s.item_id, 1);
    assert_eq!(s.quantity, 1, "a zero quantity becomes 1");
    assert_eq!(s.max_quantity, 20);
    assert_eq!(s.durability, 30);
    assert!(s.item.is_null(), "the C code leaves the pointer NULL");
    assert_eq!(item_create_stack(1, 99).quantity, 99, "not clamped");

    let unknown = item_create_stack(42, 1);
    assert_eq!((unknown.item_id, unknown.quantity), (0, 0));

    let named = unsafe { item_create_stack_by_name(c"Potion".as_ptr(), 3) };
    assert_eq!((named.item_id, named.quantity), (1, 3));
    let missing = unsafe { item_create_stack_by_name(c"Nope".as_ptr(), 3) };
    assert_eq!(missing.item_id, 0);

    let copy = unsafe { item_stack_clone(&named as *const ItemStack) };
    assert_eq!((copy.item_id, copy.quantity), (1, 3));
    assert_eq!(unsafe { item_stack_clone(ptr::null()) }.item_id, 0);
    item_database_shutdown();
}
