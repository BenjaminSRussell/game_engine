//! Open addressing with linear probing, ported from `hashmap.c`.
//!
//! Keys and values are copied by value into `malloc`'ed blocks of `key_size`
//! and `value_size` bytes. The probe start is `hash_func(key) % capacity`; the
//! table doubles when an insert finds `count >= capacity * 0.75f`.
//!
//! Kept as in C (the parity test checks these):
//! - `hashmap_remove` marks a slot unused with no tombstone, and
//!   `hashmap_insert` stops at the first unused slot of the probe run. So
//!   re-inserting a key that sits further along the run stores it twice
//!   (counted twice); `hashmap_get` returns the earlier copy, and removing it
//!   brings the stale one back. `hashmap_get` itself scans every slot.
//! - `hash_string` hashes `char` values, which are signed on x86 and on
//!   Apple arm64 and unsigned on Linux arm64, exactly as the C compiler does.
//! - `capacity * 2` wraps as `u32`.
//!
//! Intentional divergences (each is undefined behaviour or a leak in C):
//! - A capacity of 0 makes `% capacity` divide by zero in C. Here insert, get
//!   and remove do nothing (get returns null).
//! - A missing `hash_func` or `equals_func` is a null call in C; here the call
//!   is skipped as for capacity 0.
//! - A failed `calloc` in rehash or `malloc` in insert dereferences null in C;
//!   here the map is left as it was.
//! - `hashmap_destroy` frees every stored key and value; C leaked them.

use core::ffi::{c_char, c_void};
use core::ptr;

/// `HashEntry`.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct HashEntry {
    /// `key_size` bytes, owned by the map.
    pub key: *mut c_void,
    /// `value_size` bytes, owned by the map.
    pub value: *mut c_void,
    /// Slot holds a live entry.
    pub used: bool,
}

/// `u32 (*hash_func)(const void *)`.
pub type HashFn = Option<unsafe extern "C" fn(*const c_void) -> u32>;
/// `bool (*equals_func)(const void *, const void *)`.
pub type EqualsFn = Option<unsafe extern "C" fn(*const c_void, *const c_void) -> bool>;

/// `HashMap`.
#[repr(C)]
#[derive(Debug)]
pub struct HashMap {
    /// `capacity` slots.
    pub entries: *mut HashEntry,
    /// Number of slots.
    pub capacity: u32,
    /// Live entries.
    pub count: u32,
    /// Bytes per key.
    pub key_size: u32,
    /// Bytes per value.
    pub value_size: u32,
    /// Key hash.
    pub hash_func: HashFn,
    /// Key equality.
    pub equals_func: EqualsFn,
}

/// The probe start and callbacks, or `None` where C would divide by zero or
/// call through null.
///
/// # Safety
/// `map` is a live map.
unsafe fn probe_start(
    map: &HashMap,
    key: *const c_void,
) -> Option<(
    u32,
    unsafe extern "C" fn(*const c_void, *const c_void) -> bool,
)> {
    let (Some(hash), Some(eq)) = (map.hash_func, map.equals_func) else {
        return None;
    };
    if map.capacity == 0 || map.entries.is_null() {
        return None;
    }
    // SAFETY: the caller's key, as in C.
    let h = unsafe { hash(key) };
    Some((h % map.capacity, eq))
}

/// The slot at `index`.
///
/// # Safety
/// `index < map.capacity` and `map.entries` holds `capacity` slots.
unsafe fn slot(map: &HashMap, index: u32) -> *mut HashEntry {
    // SAFETY: in bounds per the caller.
    unsafe { map.entries.add(index as usize) }
}

/// `djb2` over a `char *`, as `hash_string` (`key` points at the pointer).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn hash_string(key: *const c_void) -> u32 {
    // SAFETY: the C contract: `key` points at a `const char *`.
    let mut s = unsafe { *key.cast::<*const c_char>() };
    if s.is_null() {
        return 0;
    }
    let mut hash: u32 = 5381;
    loop {
        // SAFETY: a NUL-terminated string.
        let c = unsafe { *s };
        if c == 0 {
            break;
        }
        // `int c = *str++`: the char value, sign-extended where char is signed.
        let c = i32::from(c);
        hash = (hash << 5).wrapping_add(hash).wrapping_add(c as u32);
        // SAFETY: still inside the string.
        s = unsafe { s.add(1) };
    }
    hash
}

/// `strcmp(*a, *b) == 0`, with two null strings equal.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn equals_string(a: *const c_void, b: *const c_void) -> bool {
    // SAFETY: the C contract: both point at a `const char *`.
    let (sa, sb) = unsafe { (*a.cast::<*const c_char>(), *b.cast::<*const c_char>()) };
    if sa.is_null() || sb.is_null() {
        return sa == sb;
    }
    // SAFETY: NUL-terminated strings.
    unsafe { libc::strcmp(sa, sb) == 0 }
}

/// `hashmap_insert(map, &key, value)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn hashmap_insert_string(
    map: *mut HashMap,
    key: *const c_char,
    value: *const c_void,
) {
    // SAFETY: forwarded; `&key` lives for the call.
    unsafe { hashmap_insert(map, (&raw const key).cast(), value) }
}

/// `hashmap_get(map, &key)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn hashmap_get_string(map: *mut HashMap, key: *const c_char) -> *mut c_void {
    // SAFETY: forwarded; `&key` lives for the call.
    unsafe { hashmap_get(map, (&raw const key).cast()) }
}

/// `hashmap_create`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn hashmap_create(
    capacity: u32,
    key_size: u32,
    value_size: u32,
    hash_func: HashFn,
    equals_func: EqualsFn,
) -> *mut HashMap {
    // SAFETY: malloc has no preconditions.
    let map = unsafe { libc::malloc(size_of::<HashMap>()) }.cast::<HashMap>();
    if map.is_null() {
        return ptr::null_mut();
    }
    // SAFETY: calloc has no preconditions.
    let entries =
        unsafe { libc::calloc(capacity as usize, size_of::<HashEntry>()) }.cast::<HashEntry>();
    if entries.is_null() {
        // SAFETY: malloc'ed above.
        unsafe { libc::free(map.cast()) };
        return ptr::null_mut();
    }
    // SAFETY: freshly allocated, sized for a HashMap.
    unsafe {
        map.write(HashMap {
            entries,
            capacity,
            count: 0,
            key_size,
            value_size,
            hash_func,
            equals_func,
        });
    }
    map
}

/// `hashmap_destroy`. Unlike C, also frees the stored keys and values.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn hashmap_destroy(map: *mut HashMap) {
    if map.is_null() {
        return;
    }
    // SAFETY: a live map from hashmap_create.
    unsafe {
        free_entries(&*map);
        if !(*map).entries.is_null() {
            libc::free((*map).entries.cast());
        }
        libc::free(map.cast());
    }
}

/// Frees the key and value of every used slot (slots stay marked used).
///
/// # Safety
/// `map` is a live map.
unsafe fn free_entries(map: &HashMap) {
    if map.entries.is_null() {
        return;
    }
    for i in 0..map.capacity {
        // SAFETY: `i < capacity`.
        let e = unsafe { &*slot(map, i) };
        if e.used {
            // SAFETY: malloc'ed by insert.
            unsafe {
                libc::free(e.key);
                libc::free(e.value);
            }
        }
    }
}

/// `hashmap_insert`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn hashmap_insert(
    map: *mut HashMap,
    key: *const c_void,
    value: *const c_void,
) {
    if map.is_null() || key.is_null() || value.is_null() {
        return;
    }
    // SAFETY: a live map.
    let m = unsafe { &mut *map };
    if m.capacity == 0 {
        return;
    }
    // `map->count >= map->capacity * 0.75f`: both sides as float.
    if m.count as f32 >= m.capacity as f32 * 0.75_f32 {
        // SAFETY: a live map.
        unsafe { hashmap_rehash(map, m.capacity.wrapping_mul(2)) };
    }
    // SAFETY: a live map (re-borrowed after the rehash).
    let m = unsafe { &mut *map };
    // SAFETY: a live map and the caller's key.
    let Some((start, eq)) = (unsafe { probe_start(m, key) }) else {
        return;
    };
    let mut index = start;
    for _ in 0..m.capacity {
        // SAFETY: `index < capacity`.
        let e = unsafe { &mut *slot(m, index) };
        // SAFETY: a stored key and the caller's key.
        if !e.used || unsafe { eq(e.key, key) } {
            if !e.used {
                // SAFETY: malloc has no preconditions.
                let (k, v) = unsafe {
                    (
                        libc::malloc(m.key_size as usize),
                        libc::malloc(m.value_size as usize),
                    )
                };
                if (k.is_null() && m.key_size != 0) || (v.is_null() && m.value_size != 0) {
                    // SAFETY: free(NULL) is a no-op.
                    unsafe {
                        libc::free(k);
                        libc::free(v);
                    }
                    return;
                }
                e.key = k;
                e.value = v;
                m.count += 1;
            }
            // SAFETY: both blocks hold the sizes copied; the caller's key and
            // value hold at least that many bytes (the C contract).
            unsafe {
                copy(key, e.key, m.key_size);
                copy(value, e.value, m.value_size);
            }
            e.used = true;
            return;
        }
        index = (index + 1) % m.capacity;
    }
}

/// `memcpy(dst, src, n)`, tolerating `n == 0` with a null `dst`.
///
/// # Safety
/// For `n > 0`, both point at `n` valid bytes.
unsafe fn copy(src: *const c_void, dst: *mut c_void, n: u32) {
    if n > 0 {
        // SAFETY: per the caller; the map's blocks never overlap the caller's.
        unsafe { ptr::copy_nonoverlapping(src.cast::<u8>(), dst.cast::<u8>(), n as usize) };
    }
}

/// The used slot holding `key`, as `hashmap_get` probes for it.
///
/// # Safety
/// `map` is a live map; `key` follows the C contract.
unsafe fn find(map: &HashMap, key: *const c_void) -> Option<*mut HashEntry> {
    // SAFETY: per the caller.
    let (start, eq) = unsafe { probe_start(map, key) }?;
    let mut index = start;
    for _ in 0..map.capacity {
        // SAFETY: `index < capacity`.
        let e = unsafe { slot(map, index) };
        // SAFETY: a live slot and stored key.
        if unsafe { (*e).used && eq((*e).key, key) } {
            return Some(e);
        }
        index = (index + 1) % map.capacity;
    }
    None
}

/// `hashmap_get`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn hashmap_get(map: *mut HashMap, key: *const c_void) -> *mut c_void {
    if map.is_null() || key.is_null() {
        return ptr::null_mut();
    }
    // SAFETY: a live map.
    match unsafe { find(&*map, key) } {
        // SAFETY: a used slot.
        Some(e) => unsafe { (*e).value },
        None => ptr::null_mut(),
    }
}

/// `hashmap_remove`. No tombstone, as in C (see the module notes).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn hashmap_remove(map: *mut HashMap, key: *const c_void) {
    if map.is_null() || key.is_null() {
        return;
    }
    // SAFETY: a live map.
    let m = unsafe { &mut *map };
    // SAFETY: a live map.
    if let Some(e) = unsafe { find(m, key) } {
        // SAFETY: a used slot; its blocks were malloc'ed by insert.
        unsafe {
            libc::free((*e).key);
            libc::free((*e).value);
            (*e).used = false;
        }
        m.count = m.count.wrapping_sub(1);
    }
}

/// `hashmap_contains`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn hashmap_contains(map: *mut HashMap, key: *const c_void) -> bool {
    // SAFETY: forwarded.
    !unsafe { hashmap_get(map, key) }.is_null()
}

/// `hashmap_clear`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn hashmap_clear(map: *mut HashMap) {
    if map.is_null() {
        return;
    }
    // SAFETY: a live map.
    let m = unsafe { &mut *map };
    if !m.entries.is_null() {
        for i in 0..m.capacity {
            // SAFETY: `i < capacity`.
            let e = unsafe { &mut *slot(m, i) };
            if e.used {
                // SAFETY: malloc'ed by insert.
                unsafe {
                    libc::free(e.key);
                    libc::free(e.value);
                }
                e.used = false;
            }
        }
    }
    m.count = 0;
}

/// `hashmap_size`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn hashmap_size(map: *mut HashMap) -> u32 {
    if map.is_null() {
        0
    } else {
        // SAFETY: a live map.
        unsafe { (*map).count }
    }
}

/// `hashmap_rehash`: a new table of `new_capacity` slots, every used entry
/// re-inserted in old slot order.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn hashmap_rehash(map: *mut HashMap, new_capacity: u32) {
    if map.is_null() {
        return;
    }
    // SAFETY: calloc has no preconditions.
    let fresh =
        unsafe { libc::calloc(new_capacity as usize, size_of::<HashEntry>()) }.cast::<HashEntry>();
    if fresh.is_null() {
        return;
    }
    // SAFETY: a live map.
    let (old, old_capacity) = unsafe {
        let m = &mut *map;
        let old = (m.entries, m.capacity);
        m.entries = fresh;
        m.capacity = new_capacity;
        m.count = 0;
        old
    };
    if !old.is_null() {
        for i in 0..old_capacity {
            // SAFETY: `i < old_capacity` in the old table.
            let e = unsafe { *old.add(i as usize) };
            if e.used {
                // SAFETY: the stored key and value; freed after the copy.
                unsafe {
                    hashmap_insert(map, e.key, e.value);
                    libc::free(e.key);
                    libc::free(e.value);
                }
            }
        }
        // SAFETY: the old table, calloc'ed.
        unsafe { libc::free(old.cast()) };
    }
}
