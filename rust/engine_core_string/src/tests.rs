use crate::strings::*;
use core::ffi::{CStr, c_char};
use core::ptr;

/// Takes a malloc'ed C string and returns its bytes.
fn take(p: *mut c_char) -> Option<Vec<u8>> {
    if p.is_null() {
        return None;
    }
    // SAFETY: a malloc'ed C string from the port.
    let v = unsafe { CStr::from_ptr(p) }.to_bytes().to_vec();
    // SAFETY: malloc'ed.
    unsafe { libc::free(p.cast()) };
    Some(v)
}

fn split(s: &CStr, d: &CStr) -> Vec<Vec<u8>> {
    let mut n = 99;
    // SAFETY: C strings and an out pointer.
    let arr = unsafe { string_split(s.as_ptr(), d.as_ptr(), &mut n) };
    assert!(!arr.is_null());
    let out = (0..n as usize)
        // SAFETY: n entries.
        .map(|i| unsafe { CStr::from_ptr(*arr.add(i)) }.to_bytes().to_vec())
        .collect();
    // SAFETY: from string_split.
    unsafe { string_free_array(arr, n) };
    out
}

#[test]
fn copies_and_concats() {
    // SAFETY: C strings or null.
    unsafe {
        assert_eq!(
            take(string_duplicate(c"abc".as_ptr())),
            Some(b"abc".to_vec())
        );
        assert_eq!(take(string_duplicate(ptr::null())), None);
        assert_eq!(
            take(string_concat(c"ab".as_ptr(), c"cd".as_ptr())),
            Some(b"abcd".to_vec())
        );
        assert_eq!(take(string_concat(c"ab".as_ptr(), ptr::null())), None);
        let parts = [c"x".as_ptr(), ptr::null(), c"yz".as_ptr(), c"".as_ptr()];
        assert_eq!(
            take(string_concat_n(parts.as_ptr(), 4)),
            Some(b"xyz".to_vec())
        );
        assert_eq!(take(string_concat_n(parts.as_ptr(), 0)), None);
    }
}

#[test]
fn compare_and_find() {
    // SAFETY: C strings or null.
    unsafe {
        assert!(string_equals(ptr::null(), ptr::null()));
        assert!(!string_equals(c"a".as_ptr(), ptr::null()));
        assert!(string_equals_case_insensitive(
            c"HeLLo".as_ptr(),
            c"hello".as_ptr()
        ));
        assert!(!string_equals_case_insensitive(
            c"hello".as_ptr(),
            c"hell".as_ptr()
        ));
        assert_eq!(string_find_char(c"hello".as_ptr(), b'l' as c_char), 2);
        assert_eq!(string_find_char(c"hello".as_ptr(), 0), 5);
        assert_eq!(string_find_char(c"hello".as_ptr(), b'z' as c_char), -1);
        assert_eq!(string_find_substring(c"hello".as_ptr(), c"llo".as_ptr()), 2);
        assert_eq!(string_find_substring(c"hello".as_ptr(), c"".as_ptr()), 0);
        assert_eq!(string_find_substring(c"hello".as_ptr(), c"x".as_ptr()), -1);
    }
}

#[test]
fn substring_pads_like_strncpy() {
    // SAFETY: a C string.
    unsafe {
        assert_eq!(
            take(string_substring(c"hello".as_ptr(), 1, 3)),
            Some(b"ell".to_vec())
        );
        assert_eq!(
            take(string_substring(c"hello".as_ptr(), 3, 10)),
            Some(b"lo".to_vec())
        );
        assert_eq!(take(string_substring(c"hello".as_ptr(), 5, 1)), None);
        assert_eq!(take(string_substring(c"hello".as_ptr(), 0, u32::MAX)), None);
    }
}

#[test]
fn split_trim_case_hash() {
    assert_eq!(
        split(c",,a,,bc,", c","),
        vec![b"a".to_vec(), b"bc".to_vec()]
    );
    assert_eq!(split(c";;;", c";"), Vec::<Vec<u8>>::new());
    assert_eq!(split(c"a b", c""), vec![b"a b".to_vec()]);
    // SAFETY: C strings and a writable buffer.
    unsafe {
        assert_eq!(
            take(string_trim(c" \t x y \n".as_ptr())),
            Some(b"x y".to_vec())
        );
        assert_eq!(take(string_trim(c"   ".as_ptr())), Some(Vec::new()));
        let mut buf = *b"MiXeD 1\0";
        string_to_lower(buf.as_mut_ptr().cast());
        assert_eq!(&buf, b"mixed 1\0");
        string_to_upper(buf.as_mut_ptr().cast());
        assert_eq!(&buf, b"MIXED 1\0");
        assert_eq!(string_length(c"abcd".as_ptr()), 4);
        assert_eq!(string_length(ptr::null()), 0);
        assert_eq!(string_hash(c"abc".as_ptr()), 193_485_963);
        assert_eq!(string_hash(ptr::null()), 0);
    }
}
