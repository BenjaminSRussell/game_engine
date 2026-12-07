//! The container and inventory component. The layouts and the behaviour
//! follow `include/gameplay/inventory/inventory.h` and
//! `src/engine/gameplay/inventory_system.c`.
//!
//! Unsigned quantity arithmetic wraps, as it does in C. `container_sort_*`
//! with zero capacity is undefined in C (it underflows the loop bound); here
//! it returns without sorting, and so does `container_clear` on a container
//! whose storage was already released.

use core::ptr;
use core::slice;

use engine_ecs::Entity;
use engine_gameplay_item::item::{
    ItemStack, item_database_get_max_stack, item_database_get_weight,
};

use crate::c::{self, clog};

/// `INVALID_ENTITY`: `(Entity){0, 0}`.
const INVALID_ENTITY: Entity = Entity::new(0, 0);

/// A zeroed item stack (the C `{0}` initializer).
const EMPTY_STACK: ItemStack = ItemStack {
    item_id: 0,
    quantity: 0,
    max_quantity: 0,
    durability: 0,
    item: ptr::null(),
    instance_id: 0,
    is_equipped: false,
};

/// `Container`: slot-based storage for items.
#[repr(C)]
pub struct Container {
    /// Array of item slots.
    pub slots: *mut ItemStack,
    /// Number of slots.
    pub capacity: u32,
    /// Maximum weight capacity (0 means unlimited).
    pub max_weight: f32,
    /// Current total weight.
    pub current_weight: f32,
    /// Entity that owns this container.
    pub owner: Entity,
    /// Container name (optional).
    pub name: *const core::ffi::c_char,
}

/// `InventoryComponent`: the ECS component for entities with inventories.
#[repr(C)]
pub struct InventoryComponent {
    /// Main inventory.
    pub main_inventory: *mut Container,
    /// Quick access slots (hotbar).
    pub quick_slots: *mut Container,
    /// Currency.
    pub gold: u32,
}

/// The slots of `c` as a slice of `capacity` items (empty when there are none).
///
/// # Safety
/// `c` must be null or point to a live container whose `slots` holds
/// `capacity` items.
unsafe fn slot_slice<'a>(c: *const Container) -> &'a [ItemStack] {
    if c.is_null() {
        return &[];
    }
    // SAFETY: `c` is non-null and live, per the caller.
    let c = unsafe { &*c };
    if c.slots.is_null() || c.capacity == 0 {
        &[]
    } else {
        // SAFETY: `slots` holds `capacity` items, per the caller.
        unsafe { slice::from_raw_parts(c.slots, c.capacity as usize) }
    }
}

/// The mutable slots of `c`, as [`slot_slice`].
///
/// # Safety
/// As [`slot_slice`], and no other reference to the slots may be live.
unsafe fn slot_slice_mut<'a>(c: *mut Container) -> &'a mut [ItemStack] {
    if c.is_null() {
        return &mut [];
    }
    // SAFETY: `c` is non-null and live, per the caller.
    let c = unsafe { &*c };
    if c.slots.is_null() || c.capacity == 0 {
        &mut []
    } else {
        // SAFETY: `slots` holds `capacity` items, and the caller has
        // exclusive access to them.
        unsafe { slice::from_raw_parts_mut(c.slots, c.capacity as usize) }
    }
}

/// `container_create`: a new container with `capacity` slots, or null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn container_create(capacity: u32, max_weight: f32) -> *mut Container {
    // SAFETY: calloc returns zeroed memory of the requested size or null.
    let container = unsafe { c::calloc(1, size_of::<Container>()) }.cast::<Container>();
    if container.is_null() {
        clog!(ERROR, c"Failed to allocate container");
        return ptr::null_mut();
    }
    // SAFETY: `container` is a fresh, valid allocation.
    unsafe { container_init(container, capacity, max_weight) };
    container
}

/// `container_destroy`: releases the storage and the container.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn container_destroy(container: *mut Container) {
    if container.is_null() {
        return;
    }
    // SAFETY: `container` is live, per the caller.
    unsafe {
        container_cleanup(container);
        c::free(container.cast());
    }
}

/// `container_init`: sets up a container over fresh slot storage.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn container_init(container: *mut Container, capacity: u32, max_weight: f32) {
    if container.is_null() {
        return;
    }
    // SAFETY: `container` is live and writable, per the caller.
    unsafe {
        (*container).slots = c::calloc(capacity as usize, size_of::<ItemStack>()).cast();
        (*container).capacity = capacity;
        (*container).max_weight = max_weight;
        (*container).current_weight = 0.0;
        (*container).owner = INVALID_ENTITY;
        (*container).name = ptr::null();
    }
}

/// `container_cleanup`: releases the slot storage.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn container_cleanup(container: *mut Container) {
    if container.is_null() {
        return;
    }
    // SAFETY: `container` is live, per the caller.
    unsafe {
        c::free((*container).slots.cast());
        (*container).slots = ptr::null_mut();
    }
}

/// `container_add_item`: stacks `item` onto existing stacks, then into an
/// empty slot. Returns false when it does not fit.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn container_add_item(
    container: *mut Container,
    item: ItemStack,
    out_slot: *mut u32,
) -> bool {
    if container.is_null() || item.item_id == 0 {
        return false;
    }
    // SAFETY: `container` is live, per the caller.
    let stackable = unsafe { container_find_stackable_slot(container, item.item_id) };
    if stackable >= 0 {
        let max_stack = item_database_get_max_stack(item.item_id);
        // SAFETY: the slot index came from a search of this container.
        let existing = unsafe { &mut slot_slice_mut(container)[stackable as usize] };
        let can_add = max_stack.wrapping_sub(existing.quantity);
        if can_add > 0 {
            let add_amount = item.quantity.min(can_add);
            existing.quantity = existing.quantity.wrapping_add(add_amount);
            if !out_slot.is_null() {
                // SAFETY: the caller passes a writable slot pointer.
                unsafe { *out_slot = stackable as u32 };
            }
            if item.quantity > can_add {
                // Add the rest to an empty slot.
                let mut remaining = item;
                remaining.quantity = item.quantity - can_add;
                // SAFETY: `container` is live, per the caller.
                return unsafe { container_add_item(container, remaining, out_slot) };
            }
            return true;
        }
    }
    // SAFETY: `container` is live, per the caller.
    let empty = unsafe { container_find_empty_slot(container) };
    if empty >= 0 {
        // SAFETY: the slot index came from a search of this container.
        unsafe { slot_slice_mut(container)[empty as usize] = item };
        if !out_slot.is_null() {
            // SAFETY: the caller passes a writable slot pointer.
            unsafe { *out_slot = empty as u32 };
        }
        return true;
    }
    false
}

/// `container_add_item_to_slot`: puts `item` into `slot`, stacking when the
/// slot holds the same item. Returns true when all of it fits.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn container_add_item_to_slot(
    container: *mut Container,
    slot: u32,
    item: ItemStack,
) -> bool {
    // SAFETY: `container` is live, per the caller.
    if container.is_null() || slot >= unsafe { (*container).capacity } {
        return false;
    }
    // SAFETY: `slot` is in range.
    let existing = unsafe { &mut slot_slice_mut(container)[slot as usize] };
    if existing.item_id == 0 {
        *existing = item;
        true
    } else if existing.item_id == item.item_id {
        let max_stack = item_database_get_max_stack(item.item_id);
        let can_add = max_stack.wrapping_sub(existing.quantity);
        let add_amount = item.quantity.min(can_add);
        existing.quantity = existing.quantity.wrapping_add(add_amount);
        item.quantity <= can_add
    } else {
        false
    }
}

/// `container_remove_item`: takes up to `quantity` from `slot`. The taken
/// amount is written to `out_item` (item id and quantity) when it is given.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn container_remove_item(
    container: *mut Container,
    slot: u32,
    quantity: u32,
    out_item: *mut ItemStack,
) -> bool {
    // SAFETY: `container` is live, per the caller.
    if container.is_null() || slot >= unsafe { (*container).capacity } {
        return false;
    }
    // SAFETY: `slot` is in range.
    let item = unsafe { &mut slot_slice_mut(container)[slot as usize] };
    if item.item_id == 0 || quantity == 0 {
        return false;
    }
    if !out_item.is_null() {
        // SAFETY: the caller passes a writable item pointer.
        unsafe {
            (*out_item).item_id = item.item_id;
            (*out_item).quantity = quantity.min(item.quantity);
        }
    }
    if quantity >= item.quantity {
        item.item_id = 0;
        item.quantity = 0;
    } else {
        item.quantity -= quantity;
    }
    true
}

/// `container_remove_item_by_id`: takes `quantity` of `item_id` from any
/// slots. Returns true when all of it was removed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn container_remove_item_by_id(
    container: *mut Container,
    item_id: u32,
    quantity: u32,
) -> bool {
    if container.is_null() || item_id == 0 {
        return false;
    }
    let mut remaining = quantity;
    // SAFETY: `container` is live, per the caller.
    let capacity = unsafe { (*container).capacity };
    let mut i = 0;
    while i < capacity && remaining > 0 {
        // SAFETY: `i` is below the capacity.
        let (slot_id, slot_qty) = unsafe {
            let s = &slot_slice(container)[i as usize];
            (s.item_id, s.quantity)
        };
        if slot_id == item_id {
            let remove = slot_qty.min(remaining);
            // SAFETY: `i` is below the capacity.
            unsafe { container_remove_item(container, i, remove, ptr::null_mut()) };
            remaining -= remove;
        }
        i += 1;
    }
    remaining == 0
}

/// `container_swap_slots`: exchanges two slots.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn container_swap_slots(
    container: *mut Container,
    slot_a: u32,
    slot_b: u32,
) -> bool {
    // SAFETY: `container` is live, per the caller.
    let capacity = if container.is_null() {
        0
    } else {
        unsafe { (*container).capacity }
    };
    if container.is_null() || slot_a >= capacity || slot_b >= capacity {
        return false;
    }
    // SAFETY: both indices are in range.
    unsafe { slot_slice_mut(container) }.swap(slot_a as usize, slot_b as usize);
    true
}

/// `container_transfer`: moves a whole slot from `src` into `dest`. Returns
/// true when the slot is empty or the move succeeded.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn container_transfer(
    src: *mut Container,
    src_slot: u32,
    dest: *mut Container,
    dest_slot: u32,
) -> bool {
    if src.is_null() || dest.is_null() {
        return false;
    }
    // SAFETY: both containers are live, per the caller.
    if src_slot >= unsafe { (*src).capacity } || dest_slot >= unsafe { (*dest).capacity } {
        return false;
    }
    // SAFETY: `src_slot` is in range.
    let item = unsafe { slot_slice(src)[src_slot as usize] };
    if item.item_id == 0 {
        return true;
    }
    // SAFETY: both containers are live and the slots are in range.
    if unsafe { container_add_item_to_slot(dest, dest_slot, item) } {
        unsafe { container_remove_item(src, src_slot, item.quantity, ptr::null_mut()) };
        true
    } else {
        false
    }
}

/// `container_split_stack`: moves `amount` out of `slot` into an empty slot.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn container_split_stack(
    container: *mut Container,
    slot: u32,
    amount: u32,
    out_new_slot: *mut u32,
) -> bool {
    // SAFETY: `container` is live, per the caller.
    if container.is_null() || slot >= unsafe { (*container).capacity } || amount == 0 {
        return false;
    }
    // SAFETY: `slot` is in range.
    let (source_id, source_qty) = unsafe {
        let s = &slot_slice(container)[slot as usize];
        (s.item_id, s.quantity)
    };
    if source_id == 0 || source_qty <= amount {
        return false;
    }
    // SAFETY: `container` is live, per the caller.
    let empty = unsafe { container_find_empty_slot(container) };
    if empty < 0 {
        return false;
    }
    let split = ItemStack {
        item_id: source_id,
        quantity: amount,
        ..EMPTY_STACK
    };
    // SAFETY: the empty slot and `slot` are in range and differ (one is empty,
    // the other is not).
    unsafe {
        let s = slot_slice_mut(container);
        s[empty as usize] = split;
        s[slot as usize].quantity -= amount;
    }
    if !out_new_slot.is_null() {
        // SAFETY: the caller passes a writable slot pointer.
        unsafe { *out_new_slot = empty as u32 };
    }
    true
}

/// `container_has_item`: true when at least `quantity` of `item_id` is held.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn container_has_item(
    container: *const Container,
    item_id: u32,
    quantity: u32,
) -> bool {
    // SAFETY: `container` is null or live, per the caller.
    (unsafe { container_count_item(container, item_id) }) >= quantity
}

/// `container_count_item`: the total quantity of `item_id`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn container_count_item(container: *const Container, item_id: u32) -> u32 {
    if container.is_null() || item_id == 0 {
        return 0;
    }
    // SAFETY: `container` is live, per the caller.
    unsafe { slot_slice(container) }
        .iter()
        .filter(|s| s.item_id == item_id)
        .fold(0u32, |count, s| count.wrapping_add(s.quantity))
}

/// `container_find_item`: the first slot holding `item_id`, or -1.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn container_find_item(container: *const Container, item_id: u32) -> i32 {
    if container.is_null() || item_id == 0 {
        return -1;
    }
    // SAFETY: `container` is live, per the caller.
    unsafe { slot_slice(container) }
        .iter()
        .position(|s| s.item_id == item_id)
        .map_or(-1, |i| i as i32)
}

/// `container_find_empty_slot`: the first empty slot, or -1.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn container_find_empty_slot(container: *const Container) -> i32 {
    if container.is_null() {
        return -1;
    }
    // SAFETY: `container` is live, per the caller.
    unsafe { slot_slice(container) }
        .iter()
        .position(|s| s.item_id == 0)
        .map_or(-1, |i| i as i32)
}

/// `container_find_stackable_slot`: the first slot holding `item_id` that is
/// below its stack limit, or -1.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn container_find_stackable_slot(
    container: *const Container,
    item_id: u32,
) -> i32 {
    if container.is_null() || item_id == 0 {
        return -1;
    }
    // SAFETY: `container` is live, per the caller.
    unsafe { slot_slice(container) }
        .iter()
        .position(|s| s.item_id == item_id && s.quantity < item_database_get_max_stack(item_id))
        .map_or(-1, |i| i as i32)
}

/// `container_is_full`: true when there is no empty slot.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn container_is_full(container: *const Container) -> bool {
    // SAFETY: `container` is null or live, per the caller.
    (unsafe { container_find_empty_slot(container) }) < 0
}

/// `container_is_empty`: true when every slot is empty (or there is no container).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn container_is_empty(container: *const Container) -> bool {
    if container.is_null() {
        return true;
    }
    // SAFETY: `container` is live, per the caller.
    unsafe { slot_slice(container) }
        .iter()
        .all(|s| s.item_id == 0)
}

/// `container_get_used_slots`: the number of non-empty slots.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn container_get_used_slots(container: *const Container) -> u32 {
    if container.is_null() {
        return 0;
    }
    // SAFETY: `container` is live, per the caller.
    unsafe { slot_slice(container) }
        .iter()
        .filter(|s| s.item_id != 0)
        .count() as u32
}

/// `container_get_weight`: the total weight of the held items.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn container_get_weight(container: *const Container) -> f32 {
    if container.is_null() {
        return 0.0;
    }
    let mut weight = 0.0f32;
    // SAFETY: `container` is live, per the caller.
    for s in unsafe { slot_slice(container) } {
        if s.item_id != 0 {
            weight += item_database_get_weight(s.item_id) * (s.quantity as f32);
        }
    }
    weight
}

/// `container_sort_by_type`: bubble sort of the slots by item id.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn container_sort_by_type(container: *mut Container) {
    if container.is_null() {
        return;
    }
    // SAFETY: `container` is live, per the caller.
    let slots = unsafe { slot_slice_mut(container) };
    let n = slots.len();
    if n == 0 {
        return;
    }
    for i in 0..n - 1 {
        for j in 0..n - i - 1 {
            if slots[j].item_id > slots[j + 1].item_id {
                slots.swap(j, j + 1);
            }
        }
    }
}

/// `container_sort_by_rarity`: falls back to the type sort, as in C.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn container_sort_by_rarity(container: *mut Container) {
    // SAFETY: `container` is live, per the caller.
    unsafe { container_sort_by_type(container) };
}

/// `container_sort_by_value`: falls back to the type sort, as in C.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn container_sort_by_value(container: *mut Container) {
    // SAFETY: `container` is live, per the caller.
    unsafe { container_sort_by_type(container) };
}

/// `container_consolidate_stacks`: merges partial stacks of the same item.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn container_consolidate_stacks(container: *mut Container) {
    if container.is_null() {
        return;
    }
    // SAFETY: `container` is live, per the caller.
    let slots = unsafe { slot_slice_mut(container) };
    let n = slots.len();
    for i in 0..n {
        if slots[i].item_id == 0 {
            continue;
        }
        for j in i + 1..n {
            if slots[j].item_id == slots[i].item_id {
                let max_stack = item_database_get_max_stack(slots[i].item_id);
                let can_transfer = max_stack.wrapping_sub(slots[i].quantity);
                if can_transfer > 0 {
                    let transfer = slots[j].quantity.min(can_transfer);
                    slots[i].quantity = slots[i].quantity.wrapping_add(transfer);
                    slots[j].quantity = slots[j].quantity.wrapping_sub(transfer);
                    if slots[j].quantity == 0 {
                        slots[j].item_id = 0;
                    }
                }
            }
        }
    }
}

/// `container_clear`: empties every slot and resets the weight.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn container_clear(container: *mut Container) {
    if container.is_null() {
        return;
    }
    // SAFETY: `container` is live, per the caller.
    for s in unsafe { slot_slice_mut(container) } {
        *s = EMPTY_STACK;
    }
    // SAFETY: `container` is live, per the caller.
    unsafe { (*container).current_weight = 0.0 };
}

/// `inventory_component_create`: a component with a main and a quick-slot
/// container and no gold.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn inventory_component_create(
    main_capacity: u32,
    quickslot_count: u32,
) -> InventoryComponent {
    // SAFETY: the container constructor is safe to call with these sizes.
    unsafe {
        InventoryComponent {
            main_inventory: container_create(main_capacity, 0.0),
            quick_slots: container_create(quickslot_count, 0.0),
            gold: 0,
        }
    }
}

/// `inventory_component_destroy`: releases both containers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn inventory_component_destroy(inventory: *mut InventoryComponent) {
    if inventory.is_null() {
        return;
    }
    // SAFETY: `inventory` is live, per the caller.
    unsafe {
        container_destroy((*inventory).main_inventory);
        container_destroy((*inventory).quick_slots);
        (*inventory).main_inventory = ptr::null_mut();
        (*inventory).quick_slots = ptr::null_mut();
    }
}

/// `inventory_get_main`: the main container, or null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn inventory_get_main(inventory: *mut InventoryComponent) -> *mut Container {
    if inventory.is_null() {
        return ptr::null_mut();
    }
    // SAFETY: `inventory` is live, per the caller.
    unsafe { (*inventory).main_inventory }
}

/// `inventory_get_quickslots`: the quick-slot container, or null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn inventory_get_quickslots(
    inventory: *mut InventoryComponent,
) -> *mut Container {
    if inventory.is_null() {
        return ptr::null_mut();
    }
    // SAFETY: `inventory` is live, per the caller.
    unsafe { (*inventory).quick_slots }
}

/// `inventory_add_gold`: adds `amount` to the gold.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn inventory_add_gold(inventory: *mut InventoryComponent, amount: u32) {
    if inventory.is_null() {
        return;
    }
    // SAFETY: `inventory` is live, per the caller.
    unsafe { (*inventory).gold = (*inventory).gold.wrapping_add(amount) };
}

/// `inventory_remove_gold`: takes `amount` gold if there is enough.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn inventory_remove_gold(
    inventory: *mut InventoryComponent,
    amount: u32,
) -> bool {
    if inventory.is_null() {
        return false;
    }
    // SAFETY: `inventory` is live, per the caller.
    let gold = unsafe { (*inventory).gold };
    if gold < amount {
        return false;
    }
    // SAFETY: `inventory` is live, per the caller.
    unsafe { (*inventory).gold = gold - amount };
    true
}
