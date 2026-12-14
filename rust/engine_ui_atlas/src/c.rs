//! The C functions the atlas calls. They stay in C (or in their own crates):
//! the unified allocator and logger, and the generic `HashMap`
//! (`core/containers/hashmap.h`, provided by `rust/engine_core_hashmap`).

use core::ffi::{c_char, c_int, c_void};

use crate::types::HashMap;

/// `u32 (*)(const void *)`, the hashmap's hash callback.
pub(crate) type HashFn = unsafe extern "C" fn(key: *const c_void) -> u32;
/// `bool (*)(const void *, const void *)`, the hashmap's equality callback.
pub(crate) type EqualsFn = unsafe extern "C" fn(a: *const c_void, b: *const c_void) -> bool;

unsafe extern "C" {
    /// `core/memory/unified_memory_allocator.h`; `memory_alloc` expands to it.
    pub(crate) fn unified_memory_alloc(
        size: usize,
        strategy: c_int,
        flags: c_int,
        file: *const c_char,
        line: c_int,
        function: *const c_char,
    ) -> *mut c_void;
    /// `memory_realloc` expands to it.
    pub(crate) fn unified_memory_realloc(
        ptr: *mut c_void,
        new_size: usize,
        flags: c_int,
        file: *const c_char,
        line: c_int,
        function: *const c_char,
    ) -> *mut c_void;
    /// `memory_free` expands to it.
    pub(crate) fn unified_memory_free(
        ptr: *mut c_void,
        file: *const c_char,
        line: c_int,
        function: *const c_char,
    );

    /// `core/logging/unified_logger.h`.
    pub(crate) fn unified_logger_log(
        level: c_int,
        category: c_int,
        file: *const c_char,
        line: c_int,
        function: *const c_char,
        format: *const c_char,
        ...
    );

    pub(crate) fn hashmap_create(
        capacity: u32,
        key_size: u32,
        value_size: u32,
        hash_func: HashFn,
        equals_func: EqualsFn,
    ) -> *mut HashMap;
    pub(crate) fn hashmap_destroy(map: *mut HashMap);
    pub(crate) fn hashmap_insert(map: *mut HashMap, key: *const c_void, value: *const c_void);
    pub(crate) fn hashmap_get(map: *mut HashMap, key: *const c_void) -> *mut c_void;
    pub(crate) fn hashmap_clear(map: *mut HashMap);
}

/// `MEMORY_STRATEGY_TRACKED`.
const MEMORY_STRATEGY_TRACKED: c_int = 4;
/// `MEMORY_FLAG_TRACK`.
const MEMORY_FLAG_TRACK: c_int = 1 << 3;

/// `LOG_LEVEL_INFO`.
pub(crate) const INFO: c_int = 2;
/// `LOG_LEVEL_WARN`.
pub(crate) const WARN: c_int = 3;
/// `LOG_LEVEL_ERROR`.
pub(crate) const ERROR: c_int = 4;
/// `LOG_CAT_UI`.
pub(crate) const LOG_CAT_UI: c_int = 16;

/// `memory_alloc(size)`.
pub(crate) unsafe fn memory_alloc(size: usize) -> *mut c_void {
    // SAFETY: the strings are NUL-terminated literals.
    unsafe {
        unified_memory_alloc(
            size,
            MEMORY_STRATEGY_TRACKED,
            MEMORY_FLAG_TRACK,
            concat!(file!(), "\0").as_ptr().cast(),
            line!() as c_int,
            c"ui_atlas".as_ptr(),
        )
    }
}

/// `memory_realloc(ptr, size)`.
pub(crate) unsafe fn memory_realloc(ptr: *mut c_void, size: usize) -> *mut c_void {
    // SAFETY: the caller passes a pointer from `memory_alloc`.
    unsafe {
        unified_memory_realloc(
            ptr,
            size,
            MEMORY_FLAG_TRACK,
            concat!(file!(), "\0").as_ptr().cast(),
            line!() as c_int,
            c"ui_atlas".as_ptr(),
        )
    }
}

/// `memory_free(ptr)`.
pub(crate) unsafe fn memory_free(ptr: *mut c_void) {
    // SAFETY: the caller passes a pointer from `memory_alloc` (or NULL).
    unsafe {
        unified_memory_free(
            ptr,
            concat!(file!(), "\0").as_ptr().cast(),
            line!() as c_int,
            c"ui_atlas".as_ptr(),
        );
    }
}

/// `LOG_<level>_CAT(LOG_CAT_UI, ...)` through the C unified logger.
macro_rules! clog {
    ($level:ident, $fmt:literal $(, $arg:expr)* $(,)?) => {{
        // SAFETY: the format and file strings are NUL-terminated, and the
        // arguments match the format's conversions.
        #[allow(unused_unsafe)]
        unsafe {
            $crate::c::unified_logger_log(
                $crate::c::$level,
                $crate::c::LOG_CAT_UI,
                concat!(file!(), "\0").as_ptr().cast(),
                line!() as core::ffi::c_int,
                c"engine_ui_atlas".as_ptr(),
                $fmt.as_ptr()
                $(, $arg)*
            )
        }
    }};
}
pub(crate) use clog;
