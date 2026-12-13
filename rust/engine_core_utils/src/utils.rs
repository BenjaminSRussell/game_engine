//! `array_shuffle`, `array_bsearch` and `error_code_to_string`.

use std::ffi::{c_char, c_int, c_void};
use std::ptr;

/// `ERROR_NONE` from `ErrorCode` in `core/utils.h`.
pub const ERROR_NONE: c_int = 0;
/// `ERROR_NULL_POINTER`.
pub const ERROR_NULL_POINTER: c_int = 1;
/// `ERROR_OUT_OF_MEMORY`.
pub const ERROR_OUT_OF_MEMORY: c_int = 2;
/// `ERROR_INVALID_ARGUMENT`.
pub const ERROR_INVALID_ARGUMENT: c_int = 3;
/// `ERROR_NOT_FOUND`.
pub const ERROR_NOT_FOUND: c_int = 4;
/// `ERROR_FILE_NOT_FOUND`.
pub const ERROR_FILE_NOT_FOUND: c_int = 5;
/// `ERROR_PERMISSION_DENIED`.
pub const ERROR_PERMISSION_DENIED: c_int = 6;
/// `ERROR_UNKNOWN`.
pub const ERROR_UNKNOWN: c_int = 7;

/// A C comparison callback, as `qsort` and `bsearch` take.
pub type CompareFn = unsafe extern "C" fn(*const c_void, *const c_void) -> c_int;

/// Byte offset of element `index`, computed in `u32` as the C code does
/// (`i * element_size` with both operands `u32`, so it wraps the same way).
fn offset(index: u32, element_size: u32) -> usize {
    index.wrapping_mul(element_size) as usize
}

/// Fisher-Yates shuffle driven by the C library's `rand()`, so a caller that
/// seeds with `srand` gets the same order as the C version on the same libc.
///
/// # Safety
/// `array` must point to `count * element_size` writable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn array_shuffle(array: *mut c_void, count: u32, element_size: u32) {
    if array.is_null() || count == 0 {
        return;
    }
    let arr = array.cast::<u8>();
    let size = element_size as usize;
    let mut temp = vec![0u8; size];
    let mut i = count - 1;
    while i > 0 {
        // rand() is never negative, so the conversion to u32 matches C's
        // promotion of the int to unsigned.
        let j = (unsafe { libc::rand() } as u32) % (i + 1);
        let a = unsafe { arr.add(offset(i, element_size)) };
        let b = unsafe { arr.add(offset(j, element_size)) };
        // memcpy(temp, a); memcpy(a, b); memcpy(b, temp). When i == j the
        // C code copies an element onto itself; ptr::copy allows that.
        unsafe {
            ptr::copy_nonoverlapping(a, temp.as_mut_ptr(), size);
            ptr::copy(b, a, size);
            ptr::copy_nonoverlapping(temp.as_ptr(), b, size);
        }
        i -= 1;
    }
}

/// Binary search over a sorted array. Returns the index of an element that
/// `compare(element, key)` reports equal, or -1.
///
/// # Safety
/// `array` must point to `count * element_size` readable bytes, sorted for
/// `compare`, and `compare` must be safe to call on them and on `key`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn array_bsearch(
    array: *mut c_void,
    count: u32,
    element_size: u32,
    key: *mut c_void,
    compare: Option<CompareFn>,
) -> c_int {
    // A null compare crashes in C; here it is treated like a null array.
    let Some(compare) = compare else {
        return -1;
    };
    if array.is_null() || key.is_null() || count == 0 {
        return -1;
    }
    let arr = array.cast::<u8>();
    let mut left: c_int = 0;
    // (int)count - 1, wrapping as C does in practice: a count above
    // 0x8000_0000 makes it negative and nothing is searched.
    let mut right: c_int = (count as c_int).wrapping_sub(1);
    while left <= right {
        let mid = left + (right - left) / 2;
        let element = unsafe { arr.add(offset(mid as u32, element_size)) };
        let cmp = unsafe { compare(element.cast::<c_void>(), key) };
        if cmp == 0 {
            return mid;
        } else if cmp < 0 {
            left = mid + 1;
        } else {
            right = mid - 1;
        }
    }
    -1
}

/// The fixed description of an `ErrorCode`.
#[unsafe(no_mangle)]
pub extern "C" fn error_code_to_string(code: c_int) -> *const c_char {
    let text: &'static std::ffi::CStr = match code {
        ERROR_NONE => c"No error",
        ERROR_NULL_POINTER => c"Null pointer",
        ERROR_OUT_OF_MEMORY => c"Out of memory",
        ERROR_INVALID_ARGUMENT => c"Invalid argument",
        ERROR_NOT_FOUND => c"Not found",
        ERROR_FILE_NOT_FOUND => c"File not found",
        ERROR_PERMISSION_DENIED => c"Permission denied",
        ERROR_UNKNOWN => c"Unknown error",
        _ => c"Unknown error code",
    };
    text.as_ptr()
}
