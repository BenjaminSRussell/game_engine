//! Ported from `string_utils.c`. All returned strings and arrays are
//! `malloc`'ed, as in C, so C callers keep freeing them with `free` or
//! `string_free_array`.
//!
//! Intentional divergences (each is undefined behaviour in C):
//! - `string_substring` with `length == u32::MAX`: C computes `length + 1`
//!   in `u32`, mallocs 0 bytes and writes past them. Here it returns null.
//! - Lengths past `u32::MAX` bytes are computed in `usize` instead of being
//!   truncated to `u32`.

use core::ffi::{c_char, c_int};
use core::ptr;

/// `malloc(n)`.
fn alloc(n: usize) -> *mut c_char {
    // SAFETY: malloc has no preconditions.
    unsafe { libc::malloc(n) }.cast()
}

/// `strlen`.
///
/// # Safety
/// `s` is a NUL-terminated string.
unsafe fn len(s: *const c_char) -> usize {
    // SAFETY: per the caller.
    unsafe { libc::strlen(s) }
}

/// `string_duplicate`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn string_duplicate(s: *const c_char) -> *mut c_char {
    if s.is_null() {
        return ptr::null_mut();
    }
    // SAFETY: a C string.
    let n = unsafe { len(s) };
    let d = alloc(n + 1);
    if !d.is_null() {
        // SAFETY: `d` holds n + 1 bytes; the source has n + 1 with its NUL.
        unsafe { ptr::copy_nonoverlapping(s, d, n + 1) };
    }
    d
}

/// `string_concat`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn string_concat(a: *const c_char, b: *const c_char) -> *mut c_char {
    if a.is_null() || b.is_null() {
        return ptr::null_mut();
    }
    // SAFETY: C strings.
    let (na, nb) = unsafe { (len(a), len(b)) };
    let r = alloc(na + nb + 1);
    if !r.is_null() {
        // SAFETY: `r` holds na + nb + 1 bytes.
        unsafe {
            ptr::copy_nonoverlapping(a, r, na);
            ptr::copy_nonoverlapping(b, r.add(na), nb + 1);
        }
    }
    r
}

/// `string_concat_n`: null entries are skipped.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn string_concat_n(strings: *const *const c_char, count: u32) -> *mut c_char {
    if strings.is_null() || count == 0 {
        return ptr::null_mut();
    }
    // SAFETY: `count` entries, per the C contract.
    let list = unsafe { core::slice::from_raw_parts(strings, count as usize) };
    let total: usize = list
        .iter()
        .filter(|s| !s.is_null())
        // SAFETY: non-null entries are C strings.
        .map(|&s| unsafe { len(s) })
        .sum();
    let r = alloc(total + 1);
    if r.is_null() {
        return r;
    }
    let mut at = 0;
    for &s in list.iter().filter(|s| !s.is_null()) {
        // SAFETY: counted above; `r` has room for every entry.
        unsafe {
            let n = len(s);
            ptr::copy_nonoverlapping(s, r.add(at), n);
            at += n;
        }
    }
    // SAFETY: `at == total`, inside the block.
    unsafe { *r.add(at) = 0 };
    r
}

/// `string_equals`: two nulls are equal.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn string_equals(a: *const c_char, b: *const c_char) -> bool {
    if a.is_null() || b.is_null() {
        return a == b;
    }
    // SAFETY: C strings.
    unsafe { libc::strcmp(a, b) == 0 }
}

/// `tolower((unsigned char)c)`.
fn lower(c: c_char) -> c_int {
    // SAFETY: tolower takes any unsigned char value.
    unsafe { libc::tolower(c_int::from(c as u8)) }
}

/// `string_equals_case_insensitive`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn string_equals_case_insensitive(
    mut a: *const c_char,
    mut b: *const c_char,
) -> bool {
    if a.is_null() || b.is_null() {
        return a == b;
    }
    // SAFETY: C strings, walked to the first NUL.
    unsafe {
        while *a != 0 && *b != 0 {
            if lower(*a) != lower(*b) {
                return false;
            }
            a = a.add(1);
            b = b.add(1);
        }
        *a == *b
    }
}

/// `string_substring`: `length` bytes from `start` (`strncpy`, so a short
/// source is zero-padded), always terminated.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn string_substring(
    s: *const c_char,
    start: u32,
    length: u32,
) -> *mut c_char {
    // SAFETY: a C string when non-null.
    if s.is_null() || start as usize >= unsafe { len(s) } || length == u32::MAX {
        return ptr::null_mut();
    }
    let n = length as usize;
    let r = alloc(n + 1);
    if r.is_null() {
        return r;
    }
    // SAFETY: `start` is inside the string; `r` holds n + 1 bytes.
    unsafe {
        libc::strncpy(r, s.add(start as usize), n);
        *r.add(n) = 0;
    }
    r
}

/// `string_find_char`: index of the first `c` (the terminator when `c` is 0).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn string_find_char(s: *const c_char, c: c_char) -> i32 {
    if s.is_null() {
        return -1;
    }
    // SAFETY: a C string; strchr converts `c` to char as in C.
    let p = unsafe { libc::strchr(s, c_int::from(c)) };
    if p.is_null() {
        -1
    } else {
        // SAFETY: both inside the same string.
        (unsafe { p.offset_from(s) }) as i32
    }
}

/// `string_find_substring`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn string_find_substring(s: *const c_char, sub: *const c_char) -> i32 {
    if s.is_null() || sub.is_null() {
        return -1;
    }
    // SAFETY: C strings.
    let p = unsafe { libc::strstr(s, sub) };
    if p.is_null() {
        -1
    } else {
        // SAFETY: both inside the same string.
        (unsafe { p.offset_from(s) }) as i32
    }
}

/// `string_split`: runs of characters not in `delim`, as `strtok` finds them.
/// Zero tokens gives a non-null array and `*out_count == 0`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn string_split(
    s: *const c_char,
    delim: *const c_char,
    out_count: *mut u32,
) -> *mut *mut c_char {
    if s.is_null() || out_count.is_null() || delim.is_null() {
        return ptr::null_mut();
    }
    // SAFETY: C strings throughout; every offset comes from strspn/strcspn.
    unsafe {
        let mut count: u32 = 0;
        let mut p = s.add(libc::strspn(s, delim));
        while *p != 0 {
            count = count.wrapping_add(1);
            p = p.add(libc::strcspn(p, delim));
            p = p.add(libc::strspn(p, delim));
        }
        let slots = if count == 0 { 1 } else { count as usize };
        let result = libc::malloc(size_of::<*mut c_char>() * slots).cast::<*mut c_char>();
        if result.is_null() {
            *out_count = 0;
            return ptr::null_mut();
        }
        let mut index: u32 = 0;
        let mut p = s.add(libc::strspn(s, delim));
        while *p != 0 && index < count {
            let n = libc::strcspn(p, delim);
            let token = alloc(n + 1);
            if token.is_null() {
                while index > 0 {
                    index -= 1;
                    libc::free((*result.add(index as usize)).cast());
                }
                libc::free(result.cast());
                *out_count = 0;
                return ptr::null_mut();
            }
            ptr::copy_nonoverlapping(p, token, n);
            *token.add(n) = 0;
            *result.add(index as usize) = token;
            index += 1;
            p = p.add(n);
            p = p.add(libc::strspn(p, delim));
        }
        *out_count = index;
        result
    }
}

/// `isspace((unsigned char)c)`.
fn space(c: c_char) -> bool {
    // SAFETY: isspace takes any unsigned char value.
    unsafe { libc::isspace(c_int::from(c as u8)) != 0 }
}

/// `string_trim`: a copy without leading and trailing `isspace` characters.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn string_trim(mut s: *const c_char) -> *mut c_char {
    if s.is_null() {
        return ptr::null_mut();
    }
    // SAFETY: a C string.
    unsafe {
        while *s != 0 && space(*s) {
            s = s.add(1);
        }
        let mut n = len(s);
        while n > 0 && space(*s.add(n - 1)) {
            n -= 1;
        }
        let r = alloc(n + 1);
        if !r.is_null() {
            ptr::copy_nonoverlapping(s, r, n);
            *r.add(n) = 0;
        }
        r
    }
}

/// Rewrites every byte of `s` through `f`.
///
/// # Safety
/// `s` is null or a writable C string.
unsafe fn map_bytes(s: *mut c_char, f: unsafe extern "C" fn(c_int) -> c_int) {
    if s.is_null() {
        return;
    }
    let mut p = s;
    // SAFETY: walked to the NUL.
    unsafe {
        while *p != 0 {
            *p = f(c_int::from(*p as u8)) as c_char;
            p = p.add(1);
        }
    }
}

/// `string_to_lower`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn string_to_lower(s: *mut c_char) {
    // SAFETY: forwarded.
    unsafe { map_bytes(s, libc::tolower) }
}

/// `string_to_upper`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn string_to_upper(s: *mut c_char) {
    // SAFETY: forwarded.
    unsafe { map_bytes(s, libc::toupper) }
}

/// `string_length`: `strlen` as `u32` (0 for null).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn string_length(s: *const c_char) -> u32 {
    if s.is_null() {
        0
    } else {
        // SAFETY: a C string.
        (unsafe { len(s) }) as u32
    }
}

/// `string_hash`: djb2 over `char` values (sign-extended where `char` is
/// signed, as the C compiler does).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn string_hash(mut s: *const c_char) -> u32 {
    if s.is_null() {
        return 0;
    }
    let mut hash: u32 = 5381;
    // SAFETY: a C string.
    unsafe {
        while *s != 0 {
            let c = i32::from(*s) as u32;
            hash = (hash << 5).wrapping_add(hash).wrapping_add(c);
            s = s.add(1);
        }
    }
    hash
}

/// `string_free_array`: frees `count` entries (nulls skipped) and the array.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn string_free_array(arr: *mut *mut c_char, count: u32) {
    if arr.is_null() {
        return;
    }
    // SAFETY: `count` malloc'ed entries and a malloc'ed array.
    unsafe {
        for i in 0..count as usize {
            let e = *arr.add(i);
            if !e.is_null() {
                libc::free(e.cast());
            }
        }
        libc::free(arr.cast());
    }
}
