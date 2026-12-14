//! Unit tests against the mocked OS calls.

use crate::os::{Mock, mock};
use crate::*;
use core::ffi::{CStr, c_void};
use core::ptr;
use std::ffi::CString;
use std::sync::{Mutex, MutexGuard};

static SERIAL: Mutex<()> = Mutex::new(());

/// Serialises tests (the system is process-wide) and resets it and the mock.
fn fresh() -> MutexGuard<'static, ()> {
    let guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    hot_reload_shutdown();
    *mock() = Some(Mock::default());
    guard
}

fn script(files: &[(&str, i64)], loadable: &[&str]) {
    let mut m = mock();
    let m = m.as_mut().unwrap();
    m.files = files
        .iter()
        .map(|&(p, t)| (CString::new(p).unwrap(), t as _))
        .collect();
    m.loadable = loadable.iter().map(|p| CString::new(*p).unwrap()).collect();
}

fn config(code: bool) -> HotReloadConfig {
    HotReloadConfig {
        enable_code_hot_reload: code,
        enable_asset_hot_reload: false,
        watch_path: c".".as_ptr(),
    }
}

/// Key buffers padded so the map's 8-byte key copy stays in bounds.
fn key(s: &str) -> [u8; 16] {
    let mut b = [0u8; 16];
    b[..s.len()].copy_from_slice(s.as_bytes());
    b
}

#[test]
fn init_is_idempotent_and_shutdown_resets() {
    let _g = fresh();
    assert!(hot_reload_init(config(true)));
    assert!(hot_reload_init(config(false)));
    hot_reload_update();
    hot_reload_shutdown();
    hot_reload_shutdown();
    assert!(hot_reload_init(config(false)));
    hot_reload_update();
    hot_reload_shutdown();
}

#[test]
fn register_missing_or_unloadable_library_fails() {
    let _g = fresh();
    script(&[("present.so", 5)], &[]);
    hot_reload_init(config(true));
    let name = key("m");
    unsafe {
        assert!(hot_reload_register_module(name.as_ptr().cast(), c"absent.so".as_ptr()).is_null());
        assert!(hot_reload_register_module(name.as_ptr().cast(), ptr::null()).is_null());
        assert!(hot_reload_register_module(name.as_ptr().cast(), c"present.so".as_ptr()).is_null());
    }
    // mtime 0 counts as missing, as in C.
    script(&[("zero.so", 0)], &["zero.so"]);
    unsafe {
        assert!(hot_reload_register_module(name.as_ptr().cast(), c"zero.so".as_ptr()).is_null());
    }
}

#[test]
fn register_then_check_and_get_symbol() {
    let _g = fresh();
    script(&[("a.so", 10)], &["a.so"]);
    hot_reload_init(config(true));
    let name = key("alpha");
    let m = unsafe { hot_reload_register_module(name.as_ptr().cast(), c"a.so".as_ptr()) };
    assert!(!m.is_null());
    let mm = unsafe { &*m };
    assert_eq!(unsafe { CStr::from_ptr(mm.name) }, c"alpha");
    assert_eq!(unsafe { CStr::from_ptr(mm.path) }, c"a.so");
    assert_eq!(mm.handle as usize, 0x1000);
    assert_eq!(mm.last_modified, 10);

    // Unchanged or older: nothing happens.
    assert!(!unsafe { hot_reload_check_module(m) });
    script(&[("a.so", 9)], &["a.so"]);
    assert!(!unsafe { hot_reload_check_module(m) });
    assert!(mock().as_ref().unwrap().closed.is_empty());

    // Newer: close, sleep 100 ms, reopen.
    script(&[("a.so", 11)], &["a.so"]);
    mock().as_mut().unwrap().opened = 1;
    assert!(unsafe { hot_reload_check_module(m) });
    let mm = unsafe { &*m };
    assert_eq!(mm.handle as usize, 0x2000);
    assert_eq!(mm.last_modified, 11);
    {
        let g = mock();
        let g = g.as_ref().unwrap();
        assert_eq!(g.closed, vec![0x1000]);
        assert_eq!(g.sleeps, vec![100_000]);
    }
    assert_eq!(
        unsafe { hot_reload_get_symbol(m, c"abc".as_ptr()) } as usize,
        0x2003
    );

    // Newer but no longer loadable: handle cleared, mtime kept.
    script(&[("a.so", 12)], &[]);
    assert!(!unsafe { hot_reload_check_module(m) });
    let mm = unsafe { &*m };
    assert!(mm.handle.is_null());
    assert_eq!(mm.last_modified, 11);
    assert!(unsafe { hot_reload_get_symbol(m, c"abc".as_ptr()) }.is_null());

    // Loadable again: the NULL handle is not passed to dlclose.
    script(&[("a.so", 12)], &["a.so"]);
    assert!(unsafe { hot_reload_check_module(m) });
    assert_eq!(mock().as_ref().unwrap().closed, vec![0x1000, 0x2000]);

    assert!(!unsafe { hot_reload_check_module(ptr::null_mut()) });
    assert!(unsafe { hot_reload_get_symbol(ptr::null_mut(), c"x".as_ptr()) }.is_null());
}

#[test]
fn save_and_restore_round_trip() {
    let _g = fresh();
    hot_reload_init(config(false));
    let k = key("world");
    let other = key("other");
    let mut out = [0u8; 8];
    unsafe {
        assert!(!hot_reload_restore_state(
            k.as_ptr().cast(),
            out.as_mut_ptr().cast(),
            8
        ));
        let mut data = *b"abcdef";
        assert!(hot_reload_save_state(
            k.as_ptr().cast(),
            data.as_mut_ptr().cast(),
            6
        ));
        assert!(hot_reload_restore_state(
            k.as_ptr().cast(),
            out.as_mut_ptr().cast(),
            8
        ));
        assert_eq!(&out, b"abcdef\0\0");
        assert!(!hot_reload_restore_state(
            other.as_ptr().cast(),
            out.as_mut_ptr().cast(),
            8
        ));

        // A second save replaces the first; a short restore copies less.
        let mut data2 = *b"XYZ";
        assert!(hot_reload_save_state(
            k.as_ptr().cast(),
            data2.as_mut_ptr().cast(),
            3
        ));
        let mut small = [0u8; 2];
        assert!(hot_reload_restore_state(
            k.as_ptr().cast(),
            small.as_mut_ptr().cast(),
            2
        ));
        assert_eq!(&small, b"XY");
        // NULL destination: false, as in C.
        assert!(!hot_reload_restore_state(
            k.as_ptr().cast(),
            ptr::null_mut(),
            2
        ));
        // NULL path: save refuses (C crashes), restore misses.
        assert!(!hot_reload_save_state(
            ptr::null(),
            data.as_mut_ptr().cast(),
            6
        ));
        assert!(!hot_reload_restore_state(
            ptr::null(),
            out.as_mut_ptr().cast(),
            8
        ));
    }
    // Shutdown drops the saved states; after re-init they are gone.
    hot_reload_shutdown();
    hot_reload_init(config(false));
    unsafe {
        assert!(!hot_reload_restore_state(
            k.as_ptr().cast(),
            out.as_mut_ptr().cast(),
            8
        ));
    }
}

#[test]
fn calls_before_init_touch_no_map() {
    let _g = fresh();
    script(&[("b.so", 3)], &["b.so"]);
    let k = key("k");
    let mut v = 7u32;
    unsafe {
        assert!(hot_reload_save_state(
            k.as_ptr().cast(),
            (&raw mut v).cast::<c_void>(),
            4
        ));
        assert!(!hot_reload_restore_state(
            k.as_ptr().cast(),
            (&raw mut v).cast::<c_void>(),
            4
        ));
        let m = hot_reload_register_module(k.as_ptr().cast(), c"b.so".as_ptr());
        assert!(!m.is_null());
    }
    hot_reload_update();
}

#[test]
fn str_hash_is_djb2() {
    let _g = fresh();
    // djb2("ab") = (5381*33 + 'a')*33 + 'b'
    let want = (5381u32 * 33 + 97) * 33 + 98;
    assert_eq!(
        unsafe { crate::hot_reload::str_hash(c"ab".as_ptr().cast()) },
        want
    );
}
