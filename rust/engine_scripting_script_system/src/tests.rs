//! Unit tests. The tables are process-wide, so every test holds `LOCK` and
//! starts from `ScriptSystem_Shutdown`.

use core::ffi::{CStr, c_char};
use std::ffi::CString;
use std::sync::{Mutex, MutexGuard};

use crate::format::format_g;
use crate::scanf::{scan_float, scan_token};
use crate::test_stubs::{LOGS, OUT};
use crate::*;

static LOCK: Mutex<()> = Mutex::new(());

/// Arguments every `record` call saw.
static SEEN: Mutex<Vec<Vec<u8>>> = Mutex::new(Vec::new());

fn fresh() -> (MutexGuard<'static, ()>, ScriptSystem) {
    let guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut sys = ScriptSystem {
        state: core::ptr::null_mut(),
    };
    // SAFETY: valid pointer.
    unsafe { ScriptSystem_Shutdown(&mut sys) };
    OUT.lock().unwrap().clear();
    LOGS.lock().unwrap().clear();
    SEEN.lock().unwrap().clear();
    (guard, sys)
}

fn run(sys: &mut ScriptSystem, line: &str) -> bool {
    let line = CString::new(line).unwrap();
    // SAFETY: valid pointers.
    unsafe { ScriptSystem_RunString(sys, line.as_ptr()) }
}

fn out() -> Vec<String> {
    OUT.lock()
        .unwrap()
        .drain(..)
        .map(|l| String::from_utf8(l).unwrap())
        .collect()
}

fn get(name: &str, default: f32) -> f32 {
    let name = CString::new(name).unwrap();
    // SAFETY: valid pointer.
    unsafe { ScriptSystem_GetVar(name.as_ptr(), default) }
}

fn set(name: &str, value: f32) {
    let name = CString::new(name).unwrap();
    // SAFETY: valid pointer.
    unsafe { ScriptSystem_SetVar(name.as_ptr(), value) }
}

fn register(name: &str, desc: &str) -> bool {
    let (name, desc) = (CString::new(name).unwrap(), CString::new(desc).unwrap());
    // SAFETY: valid pointers.
    unsafe { ScriptSystem_RegisterCommand(name.as_ptr(), Some(record), desc.as_ptr()) }
}

unsafe extern "C" fn record(args: *const c_char) {
    // SAFETY: RunString passes a NUL-terminated tail.
    let a = unsafe { CStr::from_ptr(args) }.to_bytes().to_vec();
    SEEN.lock().unwrap().push(a);
}

#[test]
fn init_registers_builtins_and_logs() {
    let (_g, mut sys) = fresh();
    sys.state = 8usize as *mut core::ffi::c_void;
    // SAFETY: NULL and a valid pointer.
    unsafe {
        assert!(!ScriptSystem_Init(core::ptr::null_mut()));
        assert!(ScriptSystem_Init(&mut sys));
    }
    assert!(sys.state.is_null());
    let logs = LOGS.lock().unwrap().clone();
    assert_eq!(
        logs,
        vec![(
            2,
            0,
            "ScriptSystem_Init".to_owned(),
            "Scripting system initialized with %d commands".to_owned()
        )]
    );
    assert!(run(&mut sys, "help"));
    let lines = out();
    assert_eq!(lines.len(), 10);
    assert_eq!(lines[0], "=== Available Commands ===");
    assert_eq!(lines[1], "  print - Print a message");
    assert_eq!(
        lines[9],
        "  weather - Set weather: weather <clear|rain|storm>"
    );
}

#[test]
fn run_string_edges() {
    let (_g, mut sys) = fresh();
    // SAFETY: valid pointer.
    unsafe { ScriptSystem_Init(&mut sys) };
    assert!(run(&mut sys, ""));
    assert!(run(&mut sys, " \t\x0b\x0c\r\n"));
    assert!(!run(&mut sys, "nosuch 1 2"));
    assert!(!run(&mut sys, "HELP"));
    // SAFETY: NULLs are rejected.
    unsafe {
        assert!(!ScriptSystem_RunString(&mut sys, core::ptr::null()));
        assert!(!ScriptSystem_RunString(
            core::ptr::null_mut(),
            c"help".as_ptr()
        ));
    }
    assert!(run(&mut sys, "  print \t hello  world "));
    assert!(run(&mut sys, "print"));
    assert_eq!(out(), vec!["hello  world ", ""]);
    // Before Init (after Shutdown) no command exists.
    // SAFETY: valid pointer.
    unsafe { ScriptSystem_Shutdown(&mut sys) };
    assert!(!run(&mut sys, "help"));
}

#[test]
fn set_and_get() {
    let (_g, mut sys) = fresh();
    // SAFETY: valid pointer.
    unsafe { ScriptSystem_Init(&mut sys) };
    assert!(run(&mut sys, "set speed 2.5"));
    assert_eq!(get("speed", -1.0), 2.5);
    assert!(run(&mut sys, "set speed 4"));
    assert_eq!(get("speed", -1.0), 4.0);
    assert!(run(&mut sys, "set bad"));
    assert!(run(&mut sys, "set bad x"));
    assert_eq!(get("bad", 7.0), 7.0);
    assert!(run(&mut sys, "get speed"));
    assert!(run(&mut sys, "get bad"));
    assert!(run(&mut sys, "get"));
    set("big", 1e6);
    assert!(run(&mut sys, "get big"));
    assert_eq!(
        out(),
        vec![
            "speed = 4",
            "bad is not set",
            "usage: get <name>",
            "big = 1e+06"
        ]
    );
    // Long names: `set` stores the first 63 bytes and the rest of the word
    // is read as the value.
    let long = "a".repeat(63);
    assert!(run(&mut sys, &format!("set {long}12 1")));
    assert_eq!(get(&long, 0.0), 12.0);
    // SetVar keeps 63 bytes but compares the whole name, so a 70-byte name
    // never finds its own entry again.
    let seventy = "b".repeat(70);
    set(&seventy, 1.0);
    set(&seventy, 2.0);
    assert_eq!(get(&seventy, -1.0), -1.0);
    assert_eq!(get(&"b".repeat(63), -1.0), 1.0);
}

#[test]
fn variable_table_is_capped() {
    let (_g, _sys) = fresh();
    for i in 0..300 {
        set(&format!("v{i}"), i as f32);
    }
    assert_eq!(get("v255", -1.0), 255.0);
    assert_eq!(get("v256", -1.0), -1.0);
    set("v0", 9.0);
    assert_eq!(get("v0", -1.0), 9.0);
}

#[test]
fn registered_commands() {
    let (_g, mut sys) = fresh();
    // SAFETY: valid pointer.
    unsafe { ScriptSystem_Init(&mut sys) };
    assert!(register("ping", "Ping: ping [text]"));
    assert!(run(&mut sys, "ping 42 units"));
    // Duplicates of a built-in never run.
    assert!(register("print", "shadow"));
    assert!(run(&mut sys, "print x"));
    // A 70-byte word matches a command stored as its first 63 bytes, and
    // the cut-off rest is the argument string.
    let name = "c".repeat(70);
    assert!(register(&name, "long"));
    assert!(run(&mut sys, &name));
    assert_eq!(
        *SEEN.lock().unwrap(),
        vec![b"42 units".to_vec(), b"ccccccc".to_vec()]
    );
    // NULLs are refused instead of crashing.
    // SAFETY: NULL pointers are handled.
    unsafe {
        assert!(!ScriptSystem_RegisterCommand(
            core::ptr::null(),
            Some(record),
            c"d".as_ptr()
        ));
        assert!(!ScriptSystem_RegisterCommand(
            c"n".as_ptr(),
            Some(record),
            core::ptr::null()
        ));
        assert!(ScriptSystem_RegisterCommand(
            c"nofn".as_ptr(),
            None,
            c"d".as_ptr()
        ));
    }
    assert!(run(&mut sys, "nofn"));
    // 9 built-ins + 4 registered; fill to 128.
    for i in 13..128 {
        assert!(register(&format!("r{i}"), "d"), "{i}");
    }
    assert!(!register("full", "d"));
    // Init drops the registered ones.
    // SAFETY: valid pointer.
    unsafe { ScriptSystem_Init(&mut sys) };
    assert!(!run(&mut sys, "ping"));
    assert!(register("again", "d"));
}

#[test]
fn null_vars_are_ignored() {
    let (_g, _sys) = fresh();
    set("x", 1.0);
    // SAFETY: NULL is handled.
    unsafe {
        ScriptSystem_SetVar(core::ptr::null(), 3.0);
        assert_eq!(ScriptSystem_GetVar(core::ptr::null(), 5.0), 5.0);
    }
    // SAFETY: NULL is a no-op.
    unsafe { ScriptSystem_Shutdown(core::ptr::null_mut()) };
    assert_eq!(get("x", 0.0), 1.0);
}

#[test]
fn percent_g() {
    let cases: [(f32, &str); 18] = [
        (2.5, "2.5"),
        (4.0, "4"),
        (100.0, "100"),
        (123_456.0, "123456"),
        (1e6, "1e+06"),
        (1_234_565.0, "1.23456e+06"),
        (1_234_575.0, "1.23458e+06"),
        (999_999.5, "1e+06"),
        (0.0001, "0.0001"),
        (0.00001, "1e-05"),
        (0.1, "0.1"),
        (-0.0, "-0"),
        (0.0, "0"),
        (f32::INFINITY, "inf"),
        (f32::NEG_INFINITY, "-inf"),
        (f32::MAX, "3.40282e+38"),
        (f32::from_bits(1), "1.4013e-45"),
        (-1.5e-7, "-1.5e-07"),
    ];
    for (v, want) in cases {
        assert_eq!(format_g(v), want, "{v:e}");
    }
    assert_eq!(format_g(f32::NAN), "nan");
    assert_eq!(format_g(-f32::NAN), "-nan");
}

fn f(s: &str) -> Option<u32> {
    scan_float(s.as_bytes(), 0).map(f32::to_bits)
}

#[test]
fn percent_f() {
    let some = |v: f32| Some(v.to_bits());
    assert_eq!(f(" 1.5"), some(1.5));
    // glibc 2.39+: an exponent marker without digits is a matching failure.
    assert_eq!(f("1e"), None);
    assert_eq!(f("1e+"), None);
    assert_eq!(f("1e-"), None);
    assert_eq!(f("0e"), None);
    assert_eq!(f("100ergs"), None);
    assert_eq!(f("1.5e+-3"), None);
    assert_eq!(f("1e5e5"), some(1e5));
    assert_eq!(f("--1"), None);
    assert_eq!(f("1.2.3"), some(1.2));
    assert_eq!(f(".5"), some(0.5));
    assert_eq!(f("-.5e-3"), some(-0.0005));
    assert_eq!(f("1e40"), some(f32::INFINITY));
    assert_eq!(f("1e-50"), some(0.0));
    assert_eq!(f("-0"), some(-0.0));
    assert_eq!(f(""), None);
    assert_eq!(f("."), None);
    assert_eq!(f("-"), None);
    assert_eq!(f("+-1"), None);
    assert_eq!(f("e5"), None);
    assert_eq!(f("abc"), None);
    assert_eq!(f("0x"), None);
    assert_eq!(f("0xg"), None);
    assert_eq!(f("0xp1"), None);
    assert_eq!(f("0x."), None);
    assert_eq!(f("-0x."), None);
    assert_eq!(f("0x.8"), some(0.5));
    assert_eq!(f("0x1.8p3"), some(12.0));
    assert_eq!(f("0X1P-1"), some(0.5));
    assert_eq!(f("0x1e"), some(30.0));
    assert_eq!(f("0x1p"), None);
    assert_eq!(f("0x1.p"), None);
    assert_eq!(f("0x1p+"), None);
    assert_eq!(f("0x1.p1"), some(2.0));
    assert_eq!(f("0x1ep3"), some(240.0));
    assert_eq!(f("0x1p-149"), Some(1));
    assert_eq!(f("0x1p-150"), Some(0));
    assert_eq!(f("0x1.8p-150"), Some(1));
    assert_eq!(f("0x1.000001p-150"), Some(1));
    assert_eq!(f("0x3p-150"), Some(2));
    assert_eq!(f("0x1.fffffep127"), some(f32::MAX));
    assert_eq!(f("0x1.ffffffp127"), some(f32::INFINITY));
    assert_eq!(f("0x1.000001p0"), some(1.0));
    assert_eq!(f("0x1.0000010000000000000001p0"), Some(0x3f80_0001));
    assert_eq!(f("0x1.000003p0"), Some(0x3f80_0002));
    assert_eq!(f("0x0.00000000000000000001p80"), some(1.0));
    assert_eq!(f("0x100000000000000000000p-80"), some(1.0));
    assert_eq!(f("inf"), some(f32::INFINITY));
    assert_eq!(f("-INFINITY"), some(f32::NEG_INFINITY));
    assert_eq!(f("infx"), some(f32::INFINITY));
    assert_eq!(f("infinite"), None);
    assert_eq!(f("infi"), None);
    assert_eq!(f("in"), None);
    assert_eq!(f("nan(1)"), Some(0x7fc0_0001));
    assert_eq!(f("-nan(1)"), Some(0xffc0_0001));
    assert_eq!(f("nan(0x1f)"), Some(0x7fc0_001f));
    assert_eq!(f("nan(010)"), Some(0x7fc0_0008));
    assert_eq!(f("nan(99999999999999999999999)"), Some(0x7fff_ffff));
    assert_eq!(f("nan(abc)"), some(f32::NAN));
    assert_eq!(f("nan(08)"), some(f32::NAN));
    assert_eq!(f("nan()"), some(f32::NAN));
    assert_eq!(f("nanx"), some(f32::NAN));
    assert_eq!(f("nan("), None);
    assert_eq!(f("nan(1"), None);
    assert_eq!(f("nan(1-2)"), None);
    assert_eq!(f("-NaN"), some(-f32::NAN));
    assert_eq!(f("na"), None);
    let ones = "1".repeat(60);
    assert_eq!(f(&ones), some(ones.parse().unwrap()));
}

#[test]
fn percent_s() {
    assert_eq!(scan_token(b"  ab cd", 0, 63), Some((&b"ab"[..], 4)));
    assert_eq!(scan_token(b" \t", 0, 63), None);
    assert_eq!(scan_token(b"abcdef", 0, 3), Some((&b"abc"[..], 3)));
}
