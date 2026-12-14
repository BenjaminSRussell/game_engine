//! Unit tests. The C functions the crate calls are stood in for by the
//! `stubs` module: a malloc-backed allocator that counts live blocks and can
//! fail on demand, a logger that keeps the level and format string, and a
//! small `HashMap` that calls the atlas's hash and equality callbacks.

use super::*;
use core::ffi::c_int;

mod stubs {
    use super::super::c::{EqualsFn, HashFn};
    use super::super::types::HashMap;
    use core::ffi::{c_char, c_int, c_void};
    use std::cell::{Cell, RefCell};

    unsafe extern "C" {
        fn malloc(size: usize) -> *mut c_void;
        fn realloc(ptr: *mut c_void, size: usize) -> *mut c_void;
        fn free(ptr: *mut c_void);
    }

    thread_local! {
        pub(super) static LIVE: Cell<i64> = const { Cell::new(0) };
        /// Fail the n-th next allocation (1 = next); 0 never.
        pub(super) static FAIL_ALLOC_IN: Cell<u32> = const { Cell::new(0) };
        pub(super) static FAIL_MAP: Cell<bool> = const { Cell::new(false) };
        pub(super) static LOG: RefCell<Vec<(c_int, c_int, String)>> =
            const { RefCell::new(Vec::new()) };
    }

    fn should_fail() -> bool {
        let n = FAIL_ALLOC_IN.get();
        if n == 0 {
            return false;
        }
        FAIL_ALLOC_IN.set(n - 1);
        n == 1
    }

    #[unsafe(no_mangle)]
    extern "C" fn unified_memory_alloc(
        size: usize,
        _strategy: c_int,
        _flags: c_int,
        _file: *const c_char,
        _line: c_int,
        _function: *const c_char,
    ) -> *mut c_void {
        if should_fail() {
            return core::ptr::null_mut();
        }
        LIVE.set(LIVE.get() + 1);
        // SAFETY: plain malloc, filled with a pattern so missing zeroing shows.
        unsafe {
            let p = malloc(size.max(1));
            core::ptr::write_bytes(p.cast::<u8>(), 0xA5, size);
            p
        }
    }

    #[unsafe(no_mangle)]
    unsafe extern "C" fn unified_memory_realloc(
        ptr: *mut c_void,
        size: usize,
        _flags: c_int,
        _file: *const c_char,
        _line: c_int,
        _function: *const c_char,
    ) -> *mut c_void {
        if should_fail() {
            return core::ptr::null_mut();
        }
        // SAFETY: `ptr` came from malloc above.
        unsafe { realloc(ptr, size.max(1)) }
    }

    #[unsafe(no_mangle)]
    unsafe extern "C" fn unified_memory_free(
        ptr: *mut c_void,
        _file: *const c_char,
        _line: c_int,
        _function: *const c_char,
    ) {
        if !ptr.is_null() {
            LIVE.set(LIVE.get() - 1);
            // SAFETY: from malloc above.
            unsafe { free(ptr) };
        }
    }

    /// Non-variadic stand-in: keeps the level, category and format string.
    #[unsafe(no_mangle)]
    unsafe extern "C" fn unified_logger_log(
        level: c_int,
        category: c_int,
        _file: *const c_char,
        _line: c_int,
        _function: *const c_char,
        format: *const c_char,
    ) {
        // SAFETY: the crate always passes a literal format.
        let f = unsafe { core::ffi::CStr::from_ptr(format) };
        LOG.with(|l| {
            l.borrow_mut()
                .push((level, category, f.to_string_lossy().into_owned()))
        });
    }

    struct Map {
        key_size: usize,
        value_size: usize,
        hash: HashFn,
        equals: EqualsFn,
        entries: Vec<(u32, Vec<u8>, Vec<u8>)>,
    }

    #[unsafe(no_mangle)]
    extern "C" fn hashmap_create(
        _capacity: u32,
        key_size: u32,
        value_size: u32,
        hash: HashFn,
        equals: EqualsFn,
    ) -> *mut HashMap {
        if FAIL_MAP.get() {
            return core::ptr::null_mut();
        }
        LIVE.set(LIVE.get() + 1);
        Box::into_raw(Box::new(Map {
            key_size: key_size as usize,
            value_size: value_size as usize,
            hash,
            equals,
            entries: Vec::new(),
        }))
        .cast()
    }

    #[unsafe(no_mangle)]
    unsafe extern "C" fn hashmap_destroy(map: *mut HashMap) {
        LIVE.set(LIVE.get() - 1);
        // SAFETY: from hashmap_create.
        drop(unsafe { Box::from_raw(map.cast::<Map>()) });
    }

    unsafe fn find(m: &mut Map, key: *const c_void) -> Option<usize> {
        // SAFETY: `key` points at `key_size` bytes; callbacks are the atlas's.
        unsafe {
            let h = (m.hash)(key);
            m.entries
                .iter()
                .position(|(eh, k, _)| *eh == h && (m.equals)(k.as_ptr().cast(), key))
        }
    }

    #[unsafe(no_mangle)]
    unsafe extern "C" fn hashmap_insert(
        map: *mut HashMap,
        key: *const c_void,
        value: *const c_void,
    ) {
        // SAFETY: live map; key and value point at their sizes.
        unsafe {
            let m = &mut *map.cast::<Map>();
            let v = core::slice::from_raw_parts(value.cast::<u8>(), m.value_size).to_vec();
            if let Some(i) = find(m, key) {
                m.entries[i].2 = v;
            } else {
                let k = core::slice::from_raw_parts(key.cast::<u8>(), m.key_size).to_vec();
                let h = (m.hash)(key);
                m.entries.push((h, k, v));
            }
        }
    }

    #[unsafe(no_mangle)]
    unsafe extern "C" fn hashmap_get(map: *mut HashMap, key: *const c_void) -> *mut c_void {
        // SAFETY: live map.
        unsafe {
            let m = &mut *map.cast::<Map>();
            match find(m, key) {
                Some(i) => m.entries[i].2.as_mut_ptr().cast(),
                None => core::ptr::null_mut(),
            }
        }
    }

    #[unsafe(no_mangle)]
    unsafe extern "C" fn hashmap_clear(map: *mut HashMap) {
        // SAFETY: live map.
        unsafe { (*map.cast::<Map>()).entries.clear() };
    }
}

use stubs::{FAIL_ALLOC_IN, FAIL_MAP, LIVE, LOG};

fn logs() -> Vec<(c_int, c_int, String)> {
    LOG.with(|l| core::mem::take(&mut *l.borrow_mut()))
}

fn region() -> UIAtlasRegion {
    UIAtlasRegion {
        id: 77,
        ..Default::default()
    }
}

#[test]
fn create_zeroes_pixels_and_destroy_frees_everything() {
    logs();
    unsafe {
        let a = ui_atlas_create(8, 4, 2);
        assert!(!a.is_null());
        assert_eq!(ui_atlas_get_width(a), 8);
        assert_eq!(ui_atlas_get_height(a), 4);
        assert_eq!(ui_atlas_get_texture_id(a), 0);
        let px = core::slice::from_raw_parts(ui_atlas_get_data(a), 64);
        assert!(px.iter().all(|&b| b == 0));
        assert_eq!(LIVE.get(), 3);
        ui_atlas_destroy(a);
    }
    assert_eq!(LIVE.get(), 0);
    let l = logs();
    assert_eq!(l[0], (2, 16, "Created UIAtlas %dx%d (%d channels)".into()));
    assert_eq!(l[1], (2, 16, "Destroyed UIAtlas".into()));
}

#[test]
fn create_failures_free_what_was_taken() {
    for (fail, map, msg) in [
        (1, false, "Failed to allocate UIAtlas structure"),
        (2, false, "Failed to allocate UIAtlas pixels"),
        (0, true, "Failed to create glyph cache map"),
    ] {
        logs();
        FAIL_ALLOC_IN.set(fail);
        FAIL_MAP.set(map);
        let a = unsafe { ui_atlas_create(4, 4, 4) };
        FAIL_ALLOC_IN.set(0);
        FAIL_MAP.set(false);
        assert!(a.is_null());
        assert_eq!(LIVE.get(), 0);
        assert_eq!(logs(), vec![(4, 16, msg.into())]);
    }
}

#[test]
fn shelf_packer_pads_wraps_rows_and_fills() {
    unsafe {
        let a = ui_atlas_create(10, 10, 1);
        let mut r = region();
        assert!(ui_atlas_alloc(a, 4, 3, &mut r));
        assert_eq!((r.id, r.x, r.y, r.width, r.height), (77, 0, 0, 4, 3));
        assert_eq!((r.u0, r.v0, r.u1, r.v1), (0.0, 0.0, 0.4, 0.3));
        assert!(ui_atlas_alloc(a, 4, 5, &mut r));
        assert_eq!((r.x, r.y), (5, 0));
        // 10 + 1 > 10: new row below the tallest padded item (6).
        assert!(ui_atlas_alloc(a, 1, 1, &mut r));
        assert_eq!((r.x, r.y), (0, 6));
        logs();
        assert!(!ui_atlas_alloc(a, 9, 4, &mut r));
        assert_eq!(logs(), vec![(3, 16, "UIAtlas is full".into())]);
        // The failed call still started a new row.
        assert_eq!(((*a).cursor_x, (*a).cursor_y), (0, 8));
        // width + 1 wraps to 0: always fits horizontally.
        assert!(ui_atlas_alloc(a, u32::MAX, 0, &mut r));
        assert_eq!((r.x, r.width), (0, u32::MAX));
        assert!(!ui_atlas_alloc(core::ptr::null_mut(), 1, 1, &mut r));
        assert!(!ui_atlas_alloc(a, 1, 1, core::ptr::null_mut()));
        ui_atlas_destroy(a);
    }
}

#[test]
fn set_region_data_copies_rows_and_clips() {
    unsafe {
        let a = ui_atlas_create(4, 3, 2);
        let src: Vec<u8> = (1..=40).collect();
        let r = UIAtlasRegion {
            x: 2,
            y: 1,
            width: 3,
            height: 5,
            ..Default::default()
        };
        ui_atlas_set_region_data(a, &r, src.as_ptr(), 10);
        let px = core::slice::from_raw_parts(ui_atlas_get_data(a), 24);
        let mut want = [0u8; 24];
        // Two rows fit (y = 1, 2); two pixels (4 bytes) of each fit.
        want[12..16].copy_from_slice(&src[0..4]);
        want[20..24].copy_from_slice(&src[10..14]);
        assert_eq!(px, want);
        ui_atlas_set_region_data(a, &r, core::ptr::null(), 10);
        ui_atlas_set_region_data(a, core::ptr::null(), src.as_ptr(), 10);
        ui_atlas_set_region_data(core::ptr::null_mut(), &r, src.as_ptr(), 10);
        ui_atlas_clear(a);
        let px = core::slice::from_raw_parts(ui_atlas_get_data(a), 24);
        assert!(px.iter().all(|&b| b == 0));
        ui_atlas_destroy(a);
    }
}

#[test]
fn glyph_cache_hits_misses_replaces_and_clears() {
    unsafe {
        let a = ui_atlas_create(4, 4, 1);
        let k = UIGlyphKey {
            codepoint: 'A' as u32,
            font_id: 1,
            size: 16,
        };
        let mut g = UIGlyphInfo {
            advance: 9,
            ..Default::default()
        };
        ui_atlas_add_glyph(a, k, &g);
        let mut out = UIGlyphInfo::default();
        assert!(ui_atlas_get_glyph(a, k, &mut out));
        assert_eq!(out.advance, 9);
        assert!(ui_atlas_get_glyph(a, k, core::ptr::null_mut()));
        assert!(!ui_atlas_get_glyph(
            a,
            UIGlyphKey { size: 17, ..k },
            &mut out
        ));
        g.advance = 11;
        ui_atlas_add_glyph(a, k, &g);
        assert!(ui_atlas_get_glyph(a, k, &mut out));
        assert_eq!(out.advance, 11);
        ui_atlas_clear(a);
        assert!(!ui_atlas_get_glyph(a, k, &mut out));
        assert!(!ui_atlas_get_glyph(core::ptr::null_mut(), k, &mut out));
        ui_atlas_add_glyph(core::ptr::null_mut(), k, &g);
        ui_atlas_destroy(a);
    }
}

#[test]
fn glyph_hash_matches_c() {
    let k = UIGlyphKey {
        codepoint: 0x41,
        font_id: 1,
        size: 16,
    };
    let mut h: u32 = 2_166_136_261;
    for w in [0x41, 1, 16] {
        h = (h ^ w).wrapping_mul(16_777_619);
    }
    assert_eq!(unsafe { glyph_key_hash((&raw const k).cast()) }, h);
}

#[test]
fn resize_reallocates_and_clears_or_keeps_state_on_failure() {
    unsafe {
        let a = ui_atlas_create(4, 4, 1);
        let mut r = region();
        assert!(ui_atlas_alloc(a, 2, 2, &mut r));
        logs();
        FAIL_ALLOC_IN.set(1);
        assert!(!ui_atlas_resize(a, 8, 8));
        FAIL_ALLOC_IN.set(0);
        assert_eq!(((*a).width, (*a).cursor_x), (4, 3));
        assert!(ui_atlas_resize(a, 8, 2));
        assert_eq!((ui_atlas_get_width(a), ui_atlas_get_height(a)), (8, 2));
        assert_eq!((*a).cursor_x, 0);
        let px = core::slice::from_raw_parts(ui_atlas_get_data(a), 16);
        assert!(px.iter().all(|&b| b == 0));
        let warn = (
            3,
            16,
            "UIAtlas resize not fully implemented, data will be lost".into(),
        );
        assert_eq!(logs(), vec![warn.clone(), warn.clone()]);
        assert!(!ui_atlas_resize(core::ptr::null_mut(), 1, 1));
        assert_eq!(logs(), vec![warn]);
        ui_atlas_destroy(a);
    }
}

#[test]
fn null_atlas_getters_and_debug_save() {
    unsafe {
        assert_eq!(ui_atlas_get_width(core::ptr::null()), 0);
        assert_eq!(ui_atlas_get_height(core::ptr::null()), 0);
        assert_eq!(ui_atlas_get_texture_id(core::ptr::null()), 0);
        assert!(ui_atlas_get_data(core::ptr::null()).is_null());
        ui_atlas_clear(core::ptr::null_mut());
        ui_atlas_destroy(core::ptr::null_mut());
        logs();
        ui_atlas_debug_save(core::ptr::null(), c"a.png".as_ptr());
        let l = logs();
        assert_eq!(l.len(), 1);
        assert_eq!(
            c"Saved atlas debug image to %s (stub)".to_str().unwrap(),
            l[0].2
        );
    }
}
