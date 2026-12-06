//! Unit tests for the containers. Item ids that are not in the item database
//! read a stack limit of 1 and a weight of 0, so the tests use those ids.

use core::ptr;

use engine_gameplay_item::item::ItemStack;

use crate::{
    container_add_item, container_add_item_to_slot, container_count_item, container_create,
    container_destroy, container_get_used_slots, container_has_item, container_remove_item_by_id,
    container_split_stack, container_transfer, inventory_add_gold, inventory_component_create,
    inventory_component_destroy, inventory_get_main, inventory_remove_gold,
};

const ID: u32 = 7;

fn stack(item_id: u32, quantity: u32) -> ItemStack {
    ItemStack {
        item_id,
        quantity,
        max_quantity: 0,
        durability: 0,
        item: ptr::null(),
        instance_id: 0,
        is_equipped: false,
    }
}

#[test]
fn adding_spills_into_empty_slots_when_stacks_are_full() {
    // SAFETY: the container is created here, used, and destroyed in this test.
    unsafe {
        let c = container_create(3, 0.0);
        let mut slot = 99u32;
        assert!(container_add_item(c, stack(ID, 3), &mut slot));
        assert_eq!(slot, 0);
        // Stack limit is 1 for an unknown id, so the second item needs slot 1.
        assert!(container_add_item(c, stack(ID, 1), &mut slot));
        assert_eq!(slot, 1);
        assert_eq!(container_count_item(c, ID), 4);
        assert_eq!(container_get_used_slots(c), 2);
        assert!(container_has_item(c, ID, 4));
        assert!(!container_has_item(c, ID, 5));
        container_destroy(c);
    }
}

#[test]
fn split_transfer_and_remove_keep_the_totals() {
    // SAFETY: both containers are created here and destroyed at the end.
    unsafe {
        let src = container_create(3, 0.0);
        let dest = container_create(3, 0.0);
        assert!(container_add_item_to_slot(src, 0, stack(ID, 4)));

        let mut new_slot = 99u32;
        assert!(container_split_stack(src, 0, 1, &mut new_slot));
        assert_eq!(new_slot, 1);
        assert_eq!(container_count_item(src, ID), 4, "a split keeps the total");
        assert!(!container_split_stack(src, 0, 9, &mut new_slot), "too much");

        assert!(container_remove_item_by_id(src, ID, 2));
        assert_eq!(container_count_item(src, ID), 2);

        assert!(container_transfer(src, 1, dest, 0));
        assert_eq!(container_count_item(dest, ID), 1);
        assert_eq!(container_count_item(src, ID), 1);

        // Asking for more than is held removes what is there and reports false.
        assert!(!container_remove_item_by_id(src, ID, 5), "not enough left");
        assert_eq!(container_count_item(src, ID), 0);

        container_destroy(src);
        container_destroy(dest);
    }
}

#[test]
fn inventory_component_holds_containers_and_gold() {
    // SAFETY: the component owns its containers and is destroyed at the end.
    unsafe {
        let mut inv = inventory_component_create(4, 2);
        assert!(!inventory_get_main(&mut inv).is_null());
        inventory_add_gold(&mut inv, 10);
        assert!(inventory_remove_gold(&mut inv, 4));
        assert!(!inventory_remove_gold(&mut inv, 7), "only 6 left");
        assert_eq!(inv.gold, 6);
        inventory_component_destroy(&mut inv);
        assert!(inv.main_inventory.is_null());
    }
}
