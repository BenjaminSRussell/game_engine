use crate::config::*;
use crate::parse::*;
use crate::test_stubs::LOGGED;
use std::sync::{Mutex, MutexGuard, PoisonError};

/// Tests that log share `LOGGED`, so they run one at a time.
static SERIAL: Mutex<()> = Mutex::new(());

fn serial() -> MutexGuard<'static, ()> {
    let g = SERIAL.lock().unwrap_or_else(PoisonError::into_inner);
    LOGGED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clear();
    g
}

fn logged() -> Vec<String> {
    LOGGED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

#[test]
fn fgets_splits_at_newlines_and_255_bytes() {
    let chunks: Vec<&[u8]> = fgets_chunks(b"a\nbc\n\nd").collect();
    assert_eq!(chunks, [&b"a\n"[..], b"bc\n", b"\n", b"d"]);
    let long = [b'x'; 300];
    let lens: Vec<usize> = fgets_chunks(&long).map(<[u8]>::len).collect();
    assert_eq!(lens, [255, 45]);
    assert_eq!(fgets_chunks(b"").count(), 0);
}

#[test]
fn sscanf_key_value() {
    let kv = |s: &[u8]| scan_key_value(s).map(|(k, v)| (k.to_vec(), v.to_vec()));
    assert_eq!(kv(b"fov=90\n"), Some((b"fov".to_vec(), b"90".to_vec())));
    // %[^=] keeps spaces; %s skips the spaces before the value.
    assert_eq!(
        kv(b" fov = 90 x\n"),
        Some((b" fov ".to_vec(), b"90".to_vec()))
    );
    assert_eq!(kv(b"=1\n"), None);
    assert_eq!(kv(b"fov=\n"), None);
    assert_eq!(kv(b"fov= \t\n"), None);
    assert_eq!(kv(b"no equals\n"), None);
    // A NUL ends the C string sscanf reads.
    assert_eq!(kv(b"fov\0=1\n"), None);
    assert_eq!(kv(b"fov=1\0 2"), Some((b"fov".to_vec(), b"1".to_vec())));
    // At most 63 key bytes: a 64th byte that is not '=' fails the match.
    let mut key63 = vec![b'k'; 63];
    key63.extend_from_slice(b"=v");
    assert!(kv(&key63).is_some());
    let mut key64 = vec![b'k'; 64];
    key64.extend_from_slice(b"=v");
    assert_eq!(kv(&key64), None);
    // At most 63 value bytes.
    let mut long = b"k=".to_vec();
    long.extend_from_slice(&[b'9'; 70]);
    assert_eq!(kv(&long).map(|(_, v)| v.len()), Some(63));
}

#[test]
fn atoi_matches_the_c_library() {
    assert_eq!(c_atoi(b"123"), 123);
    assert_eq!(c_atoi(b"-5"), -5);
    assert_eq!(c_atoi(b"+7x"), 7);
    assert_eq!(c_atoi(b"abc"), 0);
    assert_eq!(c_atoi(b"-"), 0);
    assert_eq!(c_atoi(b"2147483647"), i32::MAX);
    #[cfg(not(windows))]
    {
        // (int)strtol: the 64-bit long keeps its low 32 bits.
        assert_eq!(c_atoi(b"99999999999"), 1_215_752_191);
        assert_eq!(c_atoi(b"99999999999999999999999"), -1);
        assert_eq!(c_atoi(b"-99999999999999999999999"), 0);
    }
    #[cfg(windows)]
    {
        assert_eq!(c_atoi(b"99999999999"), i32::MAX);
        assert_eq!(c_atoi(b"-99999999999"), i32::MIN);
    }
}

#[test]
fn atof_matches_strtod() {
    assert_eq!(c_atof(b"1.5"), 1.5);
    assert_eq!(c_atof(b"-0.25"), -0.25);
    assert_eq!(c_atof(b".5"), 0.5);
    assert_eq!(c_atof(b"5."), 5.0);
    assert_eq!(c_atof(b"1e3"), 1000.0);
    assert_eq!(c_atof(b"1e"), 1.0);
    assert_eq!(c_atof(b"2E-1x"), 0.2);
    assert_eq!(c_atof(b"0.1"), 0.1);
    assert_eq!(c_atof(b"abc"), 0.0);
    assert!(c_atof(b"-").is_sign_positive());
    assert_eq!(c_atof(b"-0").to_bits(), (-0.0f64).to_bits());
    assert_eq!(c_atof(b"1e400"), f64::INFINITY);
    assert_eq!(c_atof(b"1e-400"), 0.0);
    assert_eq!(c_atof(b"inf"), f64::INFINITY);
    assert_eq!(c_atof(b"-Infinity"), f64::NEG_INFINITY);
    assert!(c_atof(b"nan").is_nan() && c_atof(b"nan").is_sign_positive());
    assert!(c_atof(b"-NaN(1)").is_nan() && c_atof(b"-NaN(1)").is_sign_negative());
    // Hexadecimal floats, rounded to nearest even.
    assert_eq!(c_atof(b"0x1p3"), 8.0);
    assert_eq!(c_atof(b"0X1.8P1"), 3.0);
    assert_eq!(c_atof(b"0x.8"), 0.5);
    assert_eq!(c_atof(b"0xA"), 10.0);
    assert_eq!(c_atof(b"0x"), 0.0);
    assert_eq!(c_atof(b"0x.p1"), 0.0);
    assert_eq!(c_atof(b"0x1p-1074"), f64::from_bits(1));
    assert_eq!(c_atof(b"0x1p-1075"), 0.0);
    assert_eq!(c_atof(b"0x1.8p-1075"), f64::from_bits(1));
    assert_eq!(c_atof(b"0x1p-1022"), f64::MIN_POSITIVE);
    assert_eq!(c_atof(b"0x1.fffffffffffff8p0"), 2.0);
    assert_eq!(c_atof(b"0x1.00000000000008p0"), 1.0);
    assert_eq!(c_atof(b"0x1.000000000000081p0"), 1.0 + f64::EPSILON);
    assert_eq!(c_atof(b"0x1.000000000000180p0"), 1.0 + 2.0 * f64::EPSILON);
    assert_eq!(c_atof(b"0x1p1024"), f64::INFINITY);
    assert_eq!(c_atof(b"0x1.fffffffffffffp1023"), f64::MAX);
    assert_eq!(c_atof(b"0x00000000000000000001p0"), 1.0);
    assert_eq!(
        c_atof(b"0x123456789abcdef123p-8"),
        0x123456789abcdef123u128 as f64 / 256.0
    );
}

#[test]
fn defaults_are_valid_and_round_trip() {
    let _g = serial();
    let d = defaults();
    assert!((1..=8).contains(&d.chunk_generation_threads));
    assert_eq!(d.chunk_generation_threads, d.mesh_generation_threads);
    let mut v = d;
    validate(&mut v);
    assert_eq!(v, d);
    assert!(logged().is_empty());
    let mut back = GameConfig::default();
    load_from_bytes(&mut back, save_to_string(&d).as_bytes());
    assert_eq!(back, d);
    let text = save_to_string(&d);
    assert!(text.starts_with("# Game Configuration\n\nwindow_width=1280\n"));
    assert!(text.contains("\nfov=70.0\n"));
    assert!(text.contains("\nmusic_volume=0.70\n"));
    assert!(text.contains("\ngravity=-9.81\n"));
    assert!(text.ends_with("controller_vibration=0.50\n"));
}

#[test]
fn load_applies_keys_then_clamps() {
    let _g = serial();
    let mut c = GameConfig::default();
    let text = b"# comment\nwindow_width=100\nvsync=yes\nfullscreen=true\nfov=200\n\
gravity=9.5\nworld_seed=-1\nunknown=1\n window_height=900\nmaster_volume=nan\n";
    load_from_bytes(&mut c, text);
    assert_eq!(c.window_width, 640);
    assert!(!c.vsync && c.fullscreen);
    assert_eq!(c.fov, 120.0);
    assert_eq!(c.gravity, -9.5);
    assert_eq!(c.world_seed, u32::MAX);
    // " window_height" is not a key C knows.
    assert_eq!(c.window_height, 720);
    // A NaN passes both comparisons, so it is kept.
    assert!(c.master_volume.is_nan());
    assert_eq!(
        logged(),
        [
            "3 Config %s=%u below minimum %u, clamping",
            "3 Config %s=%.2f above maximum %.2f, clamping",
        ]
    );
}

#[test]
fn file_functions() {
    let _g = serial();
    let dir = std::env::temp_dir().join(format!("engine_core_config_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("game.cfg");
    let cpath = std::ffi::CString::new(path.to_str().unwrap()).unwrap();
    let mut c = defaults();
    c.max_fps = 144;
    c.mouse_sensitivity = 1.25;
    // SAFETY: live configs and NUL-terminated paths throughout.
    unsafe {
        config_save(&c, cpath.as_ptr());
        let mut loaded = GameConfig::default();
        config_load(&mut loaded, cpath.as_ptr());
        assert_eq!(loaded, c);

        let mut stamp = 0u64;
        let mut reloaded = GameConfig::default();
        assert!(config_reload_if_modified(
            &mut reloaded,
            cpath.as_ptr(),
            &mut stamp
        ));
        assert_eq!(reloaded, c);
        assert_ne!(stamp, 0);
        assert!(!config_reload_if_modified(
            &mut reloaded,
            cpath.as_ptr(),
            &mut stamp
        ));
        assert!(!config_reload_if_modified(
            &mut reloaded,
            core::ptr::null(),
            &mut stamp
        ));

        // A missing file leaves the defaults.
        let missing = std::ffi::CString::new(dir.join("none.cfg").to_str().unwrap()).unwrap();
        let mut d = c;
        config_load(&mut d, missing.as_ptr());
        assert_eq!(d, defaults());
        let mut stamp = 0u64;
        assert!(!config_reload_if_modified(
            &mut d,
            missing.as_ptr(),
            &mut stamp
        ));

        // Merge copies, then clamps.
        let mut over = defaults();
        over.render_distance = 99;
        over.controller_deadzone = -1.0;
        let mut base = defaults();
        config_merge(&mut base, &over);
        assert_eq!((base.render_distance, base.controller_deadzone), (32, 0.0));
        config_merge(core::ptr::null_mut(), &over);
        config_merge(&mut base, core::ptr::null());

        // Null configs are ignored rather than crashing.
        config_set_defaults(core::ptr::null_mut());
        config_validate(core::ptr::null_mut());
        config_load(core::ptr::null_mut(), cpath.as_ptr());
        config_save(core::ptr::null(), cpath.as_ptr());
    }
    std::fs::remove_dir_all(&dir).unwrap();
}
