//! The item database and item stacks, ported from
//! `src/engine/gameplay/inventory/item_db.c`.
//!
//! `item_db.c` is the item registry the engine builds. `inventory/item.c` is
//! not in any build, and it defines the same `item_database_*` names, so it is
//! not ported.
//!
//! The database is process-wide, as in the C file. Its entries live in a `Vec`
//! reserved once at `item_database_init` and never grown past that capacity,
//! so the `*const Item` pointers the lookups return stay valid until
//! `item_database_shutdown`, as the C pointers do.

use core::ffi::{CStr, c_char};
use core::ptr;
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::c::clog;

/// The capacity used when `item_database_init` is given 0.
const DEFAULT_CAPACITY: u32 = 1024;
/// The name index starts with room for this many names (`g_name_index`).
const NAME_INDEX_CAPACITY: usize = 128;
/// `NameEntry.name`: names are cut to 63 bytes plus the NUL.
const NAME_LEN: usize = 64;

/// `Item` weapon payload (`Item.data.weapon`).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct WeaponData {
    /// Damage per hit.
    pub damage: f32,
    /// Attacks per second.
    pub attack_speed: f32,
    /// Durability.
    pub durability: u32,
}

/// `Item` armor payload (`Item.data.armor`).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ArmorData {
    /// Physical defense.
    pub defense: f32,
    /// Magic defense.
    pub magic_defense: f32,
    /// Durability.
    pub durability: u32,
}

/// `Item` consumable payload (`Item.data.consumable`).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ConsumableData {
    /// Health restored.
    pub healing: f32,
    /// Mana restored.
    pub mana_restore: f32,
    /// Effect duration.
    pub duration: f32,
}

/// `Item.data`: the type-specific union.
#[repr(C)]
#[derive(Clone, Copy)]
pub union ItemData {
    /// Weapon fields.
    pub weapon: WeaponData,
    /// Armor fields.
    pub armor: ArmorData,
    /// Consumable fields.
    pub consumable: ConsumableData,
}

/// `Item` (`gameplay/inventory/item.h`): an item template.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Item {
    /// Unique item id.
    pub id: u32,
    /// Display name (C string, may be NULL).
    pub name: *const c_char,
    /// Description (C string, may be NULL).
    pub description: *const c_char,
    /// Icon path (C string, may be NULL).
    pub icon_path: *const c_char,
    /// `ItemType`.
    pub item_type: u32,
    /// `ItemRarity`.
    pub rarity: u32,
    /// `ItemFlag` bitfield.
    pub flags: u32,
    /// Maximum items per stack.
    pub max_stack_size: u32,
    /// Weight per item.
    pub weight: f32,
    /// Base gold value.
    pub sell_value: u32,
    /// Base durability.
    pub max_durability: u32,
    /// Type-specific data.
    pub data: ItemData,
}

/// `ItemStack` (`gameplay/inventory/item.h`): an item with a quantity.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ItemStack {
    /// Item definition id.
    pub item_id: u32,
    /// Stack size.
    pub quantity: u32,
    /// Maximum stack size allowed.
    pub max_quantity: u32,
    /// Current durability.
    pub durability: u32,
    /// Cached pointer to the item template, or NULL.
    pub item: *const Item,
    /// Unique instance id.
    pub instance_id: u32,
    /// Whether the item is equipped.
    pub is_equipped: bool,
}

impl ItemStack {
    /// The C `{0}` initializer.
    const EMPTY: Self = Self {
        item_id: 0,
        quantity: 0,
        max_quantity: 0,
        durability: 0,
        item: ptr::null(),
        instance_id: 0,
        is_equipped: false,
    };
}

/// `ItemEntry`: an item template with its id.
struct Entry {
    item_id: u32,
    item: Item,
}

/// `NameEntry`: a name (cut to 63 bytes) and its item id.
struct NameEntry {
    name: [c_char; NAME_LEN],
    item_id: u32,
}

/// `ItemDatabase` and `NameIndex`, behind one lock.
struct Database {
    /// `g_item_database.entries != NULL`.
    initialized: bool,
    entries: Vec<Entry>,
    capacity: usize,
    names: Vec<NameEntry>,
}

// SAFETY: the stored items hold only pointers to C strings that the registering
// caller owns. The database is only touched under `DATABASE`'s lock.
unsafe impl Send for Database {}

static DATABASE: Mutex<Database> = Mutex::new(Database {
    initialized: false,
    entries: Vec::new(),
    capacity: 0,
    names: Vec::new(),
});

fn database() -> MutexGuard<'static, Database> {
    DATABASE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `item_database_get`, without locking. It logs at DEBUG when an initialized
/// database does not have the id, as the C function does.
fn find(db: &Database, item_id: u32) -> Option<usize> {
    if !db.initialized {
        return None;
    }
    if let Some(index) = db.entries.iter().position(|e| e.item_id == item_id) {
        return Some(index);
    }
    clog!(DEBUG, c"Item ID %u not found in database", item_id);
    None
}

/// `name_index_add`: records `name` (cut to 63 bytes) for `item_id`.
///
/// # Safety
///
/// `name` must be NULL or NUL-terminated. The C code would crash on NULL.
unsafe fn name_index_add(db: &mut Database, name: *const c_char, item_id: u32) {
    let mut buf = [0 as c_char; NAME_LEN];
    if !name.is_null() {
        // SAFETY: `name` is NUL-terminated, per the caller.
        let bytes = unsafe { CStr::from_ptr(name) }.to_bytes();
        for (dst, &b) in buf.iter_mut().zip(bytes.iter().take(NAME_LEN - 1)) {
            *dst = b as c_char;
        }
    }
    db.names.push(NameEntry { name: buf, item_id });
}

/// `item_database_init`: reserves the table. Returns false, with a warning,
/// if it is already initialized.
#[unsafe(no_mangle)]
pub extern "C" fn item_database_init(max_items: u32) -> bool {
    let mut db = database();
    if db.initialized {
        clog!(WARN, c"Item database already initialized");
        return false;
    }
    let capacity = if max_items > 0 {
        max_items
    } else {
        DEFAULT_CAPACITY
    };
    db.capacity = capacity as usize;
    db.entries = Vec::with_capacity(db.capacity);
    db.names = Vec::with_capacity(NAME_INDEX_CAPACITY);
    db.initialized = true;
    clog!(
        INFO,
        c"Item database initialized with capacity %u",
        capacity
    );
    true
}

/// `item_database_shutdown`: frees the table and the name index.
#[unsafe(no_mangle)]
pub extern "C" fn item_database_shutdown() {
    let mut db = database();
    db.entries = Vec::new();
    db.names = Vec::new();
    db.capacity = 0;
    db.initialized = false;
    clog!(INFO, c"Item database shutdown");
}

/// `item_database_register`: copies `*item` in under its own id. Refuses a
/// duplicate id or a full table.
///
/// # Safety
///
/// `item` must be NULL or point to a readable `Item` whose name is NULL or a
/// NUL-terminated string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn item_database_register(item: *const Item) -> bool {
    let mut db = database();
    // SAFETY: the caller guarantees `item` is readable when non-NULL.
    let item = match unsafe { item.as_ref() } {
        Some(item) if db.initialized => *item,
        _ => {
            clog!(WARN, c"Invalid item or database not initialized");
            return false;
        }
    };
    if find(&db, item.id).is_some() {
        clog!(WARN, c"Item ID %u already registered", item.id);
        return false;
    }
    if db.entries.len() >= db.capacity {
        clog!(WARN, c"Item database full, capacity %u", db.capacity as u32);
        return false;
    }
    db.entries.push(Entry {
        item_id: item.id,
        item,
    });
    // SAFETY: the name is NULL or NUL-terminated, per the caller.
    unsafe { name_index_add(&mut db, item.name, item.id) };
    clog!(DEBUG, c"Registered item: %u - %s", item.id, item.name);
    true
}

/// `item_database_load_from_json`: a placeholder in C. It logs and succeeds
/// when the database is initialized.
///
/// # Safety
///
/// `filepath` must be NULL or a NUL-terminated string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn item_database_load_from_json(filepath: *const c_char) -> bool {
    let db = database();
    if filepath.is_null() || !db.initialized {
        clog!(WARN, c"Invalid filepath or database not initialized");
        return false;
    }
    clog!(INFO, c"JSON item loading not yet implemented: %s", filepath);
    true
}

/// `item_database_get`: the template with id `item_id`, or NULL.
#[unsafe(no_mangle)]
pub extern "C" fn item_database_get(item_id: u32) -> *const Item {
    let db = database();
    match find(&db, item_id) {
        Some(index) => &db.entries[index].item as *const Item,
        None => ptr::null(),
    }
}

/// `item_database_get_by_name`: the template of the first indexed name equal
/// to `name`, or NULL. Names longer than 63 bytes only match their cut form.
///
/// # Safety
///
/// `name` must be NULL or a NUL-terminated string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn item_database_get_by_name(name: *const c_char) -> *const Item {
    if name.is_null() {
        return ptr::null();
    }
    let db = database();
    if !db.initialized {
        return ptr::null();
    }
    // SAFETY: `name` is NUL-terminated, per the caller.
    let wanted = unsafe { CStr::from_ptr(name) };
    for entry in &db.names {
        // SAFETY: index names are NUL-terminated by `name_index_add`.
        if unsafe { CStr::from_ptr(entry.name.as_ptr()) } == wanted {
            return match find(&db, entry.item_id) {
                Some(index) => &db.entries[index].item as *const Item,
                None => ptr::null(),
            };
        }
    }
    clog!(DEBUG, c"Item name '%s' not found in database", name);
    ptr::null()
}

/// `item_database_get_max_stack`: the stack limit of `item_id` (raw, may be 0),
/// or 1 when there is no such item.
#[unsafe(no_mangle)]
pub extern "C" fn item_database_get_max_stack(item_id: u32) -> u32 {
    let db = database();
    find(&db, item_id).map_or(1, |index| db.entries[index].item.max_stack_size)
}

/// `item_database_get_weight`: the weight of `item_id`, or 0.
#[unsafe(no_mangle)]
pub extern "C" fn item_database_get_weight(item_id: u32) -> f32 {
    let db = database();
    find(&db, item_id).map_or(0.0, |index| db.entries[index].item.weight)
}

/// `item_database_get_value`: the sell value of `item_id`, or 0.
#[unsafe(no_mangle)]
pub extern "C" fn item_database_get_value(item_id: u32) -> u32 {
    let db = database();
    find(&db, item_id).map_or(0, |index| db.entries[index].item.sell_value)
}

/// Writes the templates that match `matches` into `out`, up to `max_items`,
/// in table order. Returns how many were written.
///
/// # Safety
///
/// `out` must be NULL or have room for `max_items` pointers.
unsafe fn collect(
    db: &Database,
    out: *mut *const Item,
    max_items: u32,
    matches: impl Fn(&Item) -> bool,
) -> u32 {
    if out.is_null() {
        return 0;
    }
    let mut count: u32 = 0;
    for entry in &db.entries {
        if count >= max_items {
            break;
        }
        if matches(&entry.item) {
            // SAFETY: the caller guarantees `max_items` writable slots.
            unsafe { *out.add(count as usize) = &entry.item as *const Item };
            count += 1;
        }
    }
    count
}

/// `item_database_get_items_by_type`.
///
/// # Safety
///
/// `out_items` must be NULL or have room for `max_items` pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn item_database_get_items_by_type(
    item_type: u32,
    out_items: *mut *const Item,
    max_items: u32,
) -> u32 {
    let db = database();
    // SAFETY: forwarded from the caller's contract.
    unsafe {
        collect(&db, out_items, max_items, |item| {
            item.item_type == item_type
        })
    }
}

/// `item_database_get_items_by_rarity`.
///
/// # Safety
///
/// `out_items` must be NULL or have room for `max_items` pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn item_database_get_items_by_rarity(
    rarity: u32,
    out_items: *mut *const Item,
    max_items: u32,
) -> u32 {
    let db = database();
    // SAFETY: forwarded from the caller's contract.
    unsafe { collect(&db, out_items, max_items, |item| item.rarity == rarity) }
}

/// `item_database_get_count`: the number of registered templates.
#[unsafe(no_mangle)]
pub extern "C" fn item_database_get_count() -> u32 {
    database().entries.len() as u32
}

/// `item_database_exists`: whether `item_id` names a registered template.
#[unsafe(no_mangle)]
pub extern "C" fn item_database_exists(item_id: u32) -> bool {
    let db = database();
    find(&db, item_id).is_some()
}

/// `item_create_stack`: a stack of `quantity` (at least 1) of `item_id`, with
/// the template's stack limit and durability. Not clamped, as in C.
#[unsafe(no_mangle)]
pub extern "C" fn item_create_stack(item_id: u32, quantity: u32) -> ItemStack {
    let db = database();
    let Some(index) = find(&db, item_id) else {
        clog!(WARN, c"Cannot create stack for unknown item ID %u", item_id);
        return ItemStack::EMPTY;
    };
    let item = &db.entries[index].item;
    ItemStack {
        item_id,
        quantity: if quantity > 0 { quantity } else { 1 },
        max_quantity: item.max_stack_size,
        durability: item.max_durability,
        ..ItemStack::EMPTY
    }
}

/// `item_create_stack_by_name`.
///
/// # Safety
///
/// `name` must be NULL or a NUL-terminated string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn item_create_stack_by_name(
    name: *const c_char,
    quantity: u32,
) -> ItemStack {
    // SAFETY: forwarded from the caller's contract.
    let item = unsafe { item_database_get_by_name(name) };
    // SAFETY: a non-NULL result points into the live table.
    match unsafe { item.as_ref() } {
        Some(item) => item_create_stack(item.id, quantity),
        None => {
            clog!(
                WARN,
                c"Cannot create stack for unknown item name '%s'",
                name
            );
            ItemStack::EMPTY
        }
    }
}

/// `item_stack_clone`: a copy of `*stack`, or the empty stack for NULL.
///
/// # Safety
///
/// `stack` must be NULL or point to a readable `ItemStack`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn item_stack_clone(stack: *const ItemStack) -> ItemStack {
    // SAFETY: forwarded from the caller's contract.
    unsafe { stack.as_ref() }
        .copied()
        .unwrap_or(ItemStack::EMPTY)
}

/// `item_database_register_defaults`: logs that the game layer provides them.
#[unsafe(no_mangle)]
pub extern "C" fn item_database_register_defaults() {
    clog!(
        INFO,
        c"Default items registration delegated to game layer item registry"
    );
}
