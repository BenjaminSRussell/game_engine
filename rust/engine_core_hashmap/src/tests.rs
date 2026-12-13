use crate::hashmap::*;
use core::ffi::{c_char, c_void};
use core::ptr;

unsafe extern "C" fn hash_u32(k: *const c_void) -> u32 {
    // SAFETY: the tests' keys are u32.
    unsafe { *k.cast::<u32>() }
}

/// Every key collides, so probing order is visible.
unsafe extern "C" fn hash_zero(_: *const c_void) -> u32 {
    0
}

unsafe extern "C" fn eq_u32(a: *const c_void, b: *const c_void) -> bool {
    // SAFETY: the tests' keys are u32.
    unsafe { *a.cast::<u32>() == *b.cast::<u32>() }
}

struct Map(*mut HashMap);

impl Drop for Map {
    fn drop(&mut self) {
        // SAFETY: from hashmap_create.
        unsafe { hashmap_destroy(self.0) };
    }
}

fn int_map(cap: u32, h: unsafe extern "C" fn(*const c_void) -> u32) -> Map {
    // SAFETY: valid callbacks.
    let m = unsafe { hashmap_create(cap, 4, 8, Some(h), Some(eq_u32)) };
    assert!(!m.is_null());
    Map(m)
}

fn put(m: &Map, k: u32, v: u64) {
    // SAFETY: live map, u32 key, u64 value.
    unsafe { hashmap_insert(m.0, (&raw const k).cast(), (&raw const v).cast()) };
}

fn get(m: &Map, k: u32) -> Option<u64> {
    // SAFETY: live map, u32 key.
    let p = unsafe { hashmap_get(m.0, (&raw const k).cast()) };
    // SAFETY: a stored u64 value (malloc'ed, so aligned).
    (!p.is_null()).then(|| unsafe { *p.cast::<u64>() })
}

fn del(m: &Map, k: u32) {
    // SAFETY: live map, u32 key.
    unsafe { hashmap_remove(m.0, (&raw const k).cast()) };
}

fn cap(m: &Map) -> u32 {
    // SAFETY: live map.
    unsafe { (*m.0).capacity }
}

fn size(m: &Map) -> u32 {
    // SAFETY: live map.
    unsafe { hashmap_size(m.0) }
}

#[test]
fn insert_get_overwrite_and_grow() {
    let m = int_map(4, hash_u32);
    for k in 0..3 {
        put(&m, k, u64::from(k) * 10);
    }
    assert_eq!((size(&m), cap(&m)), (3, 4));
    // count 3 >= 4 * 0.75: the fourth insert doubles first.
    put(&m, 3, 30);
    assert_eq!((size(&m), cap(&m)), (4, 8));
    put(&m, 1, 111);
    assert_eq!(size(&m), 4);
    assert_eq!(
        (get(&m, 1), get(&m, 3), get(&m, 9)),
        (Some(111), Some(30), None)
    );
    // SAFETY: live map.
    unsafe {
        let k = 3u32;
        assert!(hashmap_contains(m.0, (&raw const k).cast()));
    }
}

#[test]
fn reinsert_after_remove_duplicates_a_key_like_c() {
    let m = int_map(8, hash_zero);
    put(&m, 1, 1);
    put(&m, 2, 2);
    put(&m, 3, 3);
    del(&m, 1);
    // get scans every slot, so 2 and 3 are still found.
    assert_eq!((get(&m, 2), get(&m, 3), size(&m)), (Some(2), Some(3), 2));
    // insert stops at the first unused slot (0), so 2 is stored twice.
    put(&m, 2, 22);
    assert_eq!((get(&m, 2), size(&m)), (Some(22), 3));
    // Removing it drops slot 0 only; the stale copy in slot 1 comes back.
    del(&m, 2);
    assert_eq!((get(&m, 2), size(&m)), (Some(2), 2));
}

#[test]
fn clear_and_explicit_rehash() {
    let m = int_map(4, hash_u32);
    put(&m, 5, 50);
    put(&m, 6, 60);
    // SAFETY: live map.
    unsafe { hashmap_rehash(m.0, 16) };
    assert_eq!(
        (cap(&m), size(&m), get(&m, 5), get(&m, 6)),
        (16, 2, Some(50), Some(60))
    );
    // SAFETY: live map.
    unsafe { hashmap_clear(m.0) };
    assert_eq!((size(&m), get(&m, 5)), (0, None));
}

#[test]
fn string_keys() {
    let names: [&[u8]; 3] = [b"alpha\0", b"beta\0", b"\xe9t\xe9\0"];
    // SAFETY: valid callbacks.
    let m = Map(unsafe {
        hashmap_create(
            4,
            size_of::<*const c_char>() as u32,
            4,
            Some(hash_string),
            Some(equals_string),
        )
    });
    for (i, n) in names.iter().enumerate() {
        let v = i as u32 + 1;
        // SAFETY: NUL-terminated names that outlive the map.
        unsafe { hashmap_insert_string(m.0, n.as_ptr().cast(), (&raw const v).cast()) };
    }
    let other = b"beta\0".to_vec();
    // SAFETY: a NUL-terminated lookup key.
    let p = unsafe { hashmap_get_string(m.0, other.as_ptr().cast()) };
    // SAFETY: a stored u32.
    assert_eq!(unsafe { *p.cast::<u32>() }, 2);
    // SAFETY: a NUL-terminated lookup key.
    assert!(unsafe { hashmap_get_string(m.0, c"gamma".as_ptr()) }.is_null());
}

#[test]
fn hash_string_matches_djb2_with_c_char_sign() {
    let s = c"abc";
    let p = s.as_ptr();
    // SAFETY: points at a C string pointer.
    assert_eq!(unsafe { hash_string((&raw const p).cast()) }, 193_485_963);
    let hi = b"\xff\0";
    let p = hi.as_ptr().cast::<c_char>();
    let c = i32::from(-1i8 as c_char) as u32;
    // SAFETY: points at a C string pointer.
    assert_eq!(
        unsafe { hash_string((&raw const p).cast()) },
        5381u32.wrapping_mul(33).wrapping_add(c)
    );
    let null: *const c_char = ptr::null();
    // SAFETY: points at a null string pointer.
    unsafe {
        assert_eq!(hash_string((&raw const null).cast()), 0);
        assert!(equals_string(
            (&raw const null).cast(),
            (&raw const null).cast()
        ));
    }
}

#[test]
fn null_and_zero_capacity_are_safe() {
    let k = 1u32;
    // SAFETY: null maps are accepted by every entry point.
    unsafe {
        hashmap_insert(
            ptr::null_mut(),
            (&raw const k).cast(),
            (&raw const k).cast(),
        );
        assert!(hashmap_get(ptr::null_mut(), (&raw const k).cast()).is_null());
        assert_eq!(hashmap_size(ptr::null_mut()), 0);
        hashmap_clear(ptr::null_mut());
        hashmap_destroy(ptr::null_mut());
    }
    let m = int_map(0, hash_u32);
    put(&m, 1, 1);
    assert_eq!((get(&m, 1), size(&m)), (None, 0));
}
