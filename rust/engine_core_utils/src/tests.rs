use std::ffi::{CStr, c_int, c_void};

use crate::utils::*;

unsafe extern "C" fn cmp_i32(a: *const c_void, b: *const c_void) -> c_int {
    let (a, b) = unsafe { (*a.cast::<i32>(), *b.cast::<i32>()) };
    a.cmp(&b) as c_int
}

fn bsearch(values: &mut [i32], key: i32) -> c_int {
    let mut key = key;
    unsafe {
        array_bsearch(
            values.as_mut_ptr().cast(),
            values.len() as u32,
            4,
            (&raw mut key).cast(),
            Some(cmp_i32),
        )
    }
}

#[test]
fn bsearch_finds_every_element_and_rejects_gaps() {
    let mut values: Vec<i32> = (0..50).map(|v| v * 3).collect();
    for (index, value) in values.clone().iter().enumerate() {
        assert_eq!(bsearch(&mut values, *value), index as c_int);
        assert_eq!(bsearch(&mut values, value + 1), -1);
    }
    assert_eq!(bsearch(&mut values, -1), -1);
}

#[test]
fn bsearch_rejects_null_inputs() {
    let mut key = 0i32;
    let mut values = [0i32; 4];
    unsafe {
        let k = (&raw mut key).cast();
        let a = values.as_mut_ptr().cast();
        assert_eq!(
            array_bsearch(std::ptr::null_mut(), 4, 4, k, Some(cmp_i32)),
            -1
        );
        assert_eq!(
            array_bsearch(a, 4, 4, std::ptr::null_mut(), Some(cmp_i32)),
            -1
        );
        assert_eq!(array_bsearch(a, 0, 4, k, Some(cmp_i32)), -1);
        assert_eq!(array_bsearch(a, 4, 4, k, None), -1);
        // (int)count - 1 is negative above 0x8000_0000, so nothing is searched.
        assert_eq!(array_bsearch(a, 0x8000_0001, 4, k, Some(cmp_i32)), -1);
    }
}

#[test]
fn shuffle_is_a_permutation() {
    let mut values: Vec<u16> = (0..200).collect();
    unsafe {
        libc::srand(7);
        array_shuffle(values.as_mut_ptr().cast(), values.len() as u32, 2);
    }
    let mut sorted = values.clone();
    sorted.sort_unstable();
    assert_eq!(sorted, (0..200).collect::<Vec<u16>>());
    assert_ne!(values, sorted, "200 elements should not come back in order");
}

#[test]
fn shuffle_ignores_null_and_empty() {
    let mut one = [5u8];
    unsafe {
        array_shuffle(std::ptr::null_mut(), 10, 1);
        array_shuffle(one.as_mut_ptr().cast(), 0, 1);
        array_shuffle(one.as_mut_ptr().cast(), 1, 1);
    }
    assert_eq!(one, [5]);
}

#[test]
fn error_strings_match_the_c_table() {
    let text = |code| {
        unsafe { CStr::from_ptr(error_code_to_string(code)) }
            .to_str()
            .unwrap()
    };
    assert_eq!(text(ERROR_NONE), "No error");
    assert_eq!(text(ERROR_PERMISSION_DENIED), "Permission denied");
    assert_eq!(text(ERROR_UNKNOWN), "Unknown error");
    assert_eq!(text(8), "Unknown error code");
    assert_eq!(text(-1), "Unknown error code");
}
