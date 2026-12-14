//! Behaviour tests against the C semantics. The console is one global, so
//! every test holds `SERIAL` and starts from `console_init`.

use core::ffi::{CStr, c_char, c_int};
use std::ffi::CString;
use std::sync::{Mutex, MutexGuard};

use crate::console::{MAX_BUFFER_SIZE, MAX_COMMANDS, MAX_HISTORY, log_entry_at, state};
use crate::test_stubs::LOGS;
use crate::*;

static SERIAL: Mutex<()> = Mutex::new(());
/// argv of every recorder call.
static CALLS: Mutex<Vec<Vec<String>>> = Mutex::new(Vec::new());

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

unsafe extern "C" fn recorder(argc: c_int, argv: *mut *mut c_char) {
    let args = (0..argc as usize)
        // SAFETY: argv holds argc NUL-terminated strings.
        .map(|i| {
            unsafe { CStr::from_ptr(*argv.add(i)) }
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    lock(&CALLS).push(args);
}

/// Prints its last argument from inside the callback (re-entrancy).
unsafe extern "C" fn printer(argc: c_int, argv: *mut *mut c_char) {
    // SAFETY: argc >= 1 and argv holds argc strings.
    unsafe { console_print(*argv.add(argc as usize - 1)) };
}

fn fresh() -> MutexGuard<'static, ()> {
    let guard = lock(&SERIAL);
    // SAFETY: serialized by SERIAL.
    unsafe { console_init() };
    lock(&CALLS).clear();
    lock(&LOGS).clear();
    guard
}

fn cs(s: &str) -> CString {
    CString::new(s).unwrap()
}

fn register(name: &str, cb: ConsoleCommandCallback, help: Option<&str>) {
    let n = cs(name);
    let h = help.map(cs);
    // SAFETY: valid strings.
    unsafe {
        console_register_command(
            n.as_ptr(),
            cb,
            h.as_ref().map_or(core::ptr::null(), |h| h.as_ptr()),
        )
    };
}

fn exec(line: &str) {
    let l = cs(line);
    // SAFETY: valid string.
    unsafe { console_execute(l.as_ptr()) };
}

fn print(text: &str) {
    let t = cs(text);
    // SAFETY: valid string.
    unsafe { console_print(t.as_ptr()) };
}

/// The log as `(text, is_error)`.
fn history() -> Vec<(String, bool)> {
    // SAFETY: serialized by SERIAL; entries are NUL-terminated.
    unsafe {
        (0..(*state()).log_count as usize)
            .map(|i| {
                let e = log_entry_at(i);
                let text = CStr::from_ptr((&raw const (*e).text).cast())
                    .to_string_lossy()
                    .into_owned();
                (text, (*e).is_error)
            })
            .collect()
    }
}

fn calls() -> Vec<Vec<String>> {
    lock(&CALLS).clone()
}

#[test]
fn init_registers_builtins_and_logs() {
    let _g = fresh();
    // SAFETY: serialized.
    unsafe {
        assert_eq!((*state()).command_count, 2);
        assert!(!console_is_visible());
    }
    // fresh() cleared the init log; run init again to see it.
    // SAFETY: serialized.
    unsafe { console_init() };
    let logs = lock(&LOGS).clone();
    assert_eq!(
        logs,
        vec![(
            2,
            0,
            "console_init".to_string(),
            "Developer Console initialized".to_string()
        )]
    );
}

#[test]
fn execute_splits_on_spaces_only() {
    let _g = fresh();
    register("greet", Some(recorder), Some("Say hello"));
    exec("  greet   \"a b\"\tc  ");
    assert_eq!(calls(), vec![vec!["greet", "\"a", "b\"\tc"]]);
    assert_eq!(
        history(),
        vec![("  greet   \"a b\"\tc  ".to_string(), false)]
    );
}

#[test]
fn execute_ignores_null_empty_and_blank() {
    let _g = fresh();
    // SAFETY: NULL is handled by C.
    unsafe { console_execute(core::ptr::null()) };
    exec("");
    assert!(history().is_empty());
    exec("   ");
    // Echoed, but no dispatch and no error.
    assert_eq!(history(), vec![("   ".to_string(), false)]);
}

#[test]
fn unknown_command_prints_error() {
    let _g = fresh();
    exec("nosuch x");
    assert_eq!(
        history(),
        vec![
            ("nosuch x".to_string(), false),
            ("Unknown command".to_string(), true)
        ]
    );
    let logs = lock(&LOGS).clone();
    assert_eq!(logs[1].0, 4);
    assert_eq!(logs[1].2, "console_print_error");
}

#[test]
fn first_duplicate_wins_and_null_callback_is_silent() {
    let _g = fresh();
    register("dup", None, None);
    register("dup", Some(recorder), None);
    exec("dup a");
    assert!(calls().is_empty());
    assert_eq!(history().len(), 1);
}

#[test]
fn argv_caps_at_32() {
    let _g = fresh();
    register("c", Some(recorder), None);
    let line = std::iter::once("c".to_string())
        .chain((1..40).map(|i| i.to_string()))
        .collect::<Vec<_>>()
        .join(" ");
    exec(&line);
    let c = calls();
    assert_eq!(c[0].len(), 32);
    assert_eq!(c[0][31], "31");
}

#[test]
fn names_and_help_truncate() {
    let _g = fresh();
    let long = "n".repeat(70);
    register(&long, Some(recorder), Some(&"h".repeat(200)));
    exec(&long);
    assert!(
        calls().is_empty(),
        "a 70-byte token does not match the stored 63 bytes"
    );
    exec(&"n".repeat(63));
    assert_eq!(calls().len(), 1);
    exec("help");
    let h = history();
    let line = format!("  {} - {}", "n".repeat(63), "h".repeat(127));
    assert_eq!(h.last().unwrap().0, line);
}

#[test]
fn help_lists_commands_and_null_help() {
    let _g = fresh();
    register("ping", Some(recorder), None);
    exec("help");
    let texts: Vec<String> = history().into_iter().map(|(t, _)| t).collect();
    assert_eq!(
        texts,
        [
            "help",
            "Available commands:",
            "  help - List all commands",
            "  clear - Clear console output",
            "  ping - "
        ]
    );
}

#[test]
fn clear_builtin_empties_log() {
    let _g = fresh();
    print("a");
    exec("clear");
    assert!(history().is_empty());
}

#[test]
fn history_shifts_after_50_and_truncates() {
    let _g = fresh();
    for i in 0..60 {
        print(&format!("line {i}"));
    }
    let h = history();
    assert_eq!(h.len(), MAX_HISTORY);
    assert_eq!(h[0].0, "line 10");
    assert_eq!(h[49].0, "line 59");
    print(&"x".repeat(3000));
    assert_eq!(history()[49].0.len(), MAX_BUFFER_SIZE - 1);
    // SAFETY: serialized.
    unsafe { console_print_error(c"e".as_ptr()) };
    assert_eq!(history()[49], ("e".to_string(), true));
    assert_eq!(history()[48].0.len(), MAX_BUFFER_SIZE - 1);
}

#[test]
fn command_limit_logs_error() {
    let _g = fresh();
    for i in 0..MAX_COMMANDS {
        register(&format!("c{i}"), Some(recorder), None);
    }
    // SAFETY: serialized.
    assert_eq!(unsafe { (*state()).command_count } as usize, MAX_COMMANDS);
    let logs = lock(&LOGS).clone();
    assert_eq!(
        logs.iter()
            .filter(|l| l.3 == "Console command limit reached")
            .count(),
        2
    );
    exec("c253");
    assert_eq!(calls().len(), 1);
    exec("c254");
    assert_eq!(calls().len(), 1, "c254 was not registered");
}

#[test]
fn long_line_is_cut_at_1023() {
    let _g = fresh();
    register("x", Some(recorder), None);
    let line = format!("x {}", "y".repeat(2000));
    exec(&line);
    let c = calls();
    assert_eq!(c[0][1].len(), MAX_BUFFER_SIZE - 1 - 2);
}

#[test]
fn reentrant_print_from_callback() {
    let _g = fresh();
    register("say", Some(printer), None);
    exec("say hi there");
    let texts: Vec<String> = history().into_iter().map(|(t, _)| t).collect();
    assert_eq!(texts, ["say hi there", "there"]);
}

#[test]
fn null_name_and_text_are_ignored() {
    let _g = fresh();
    // SAFETY: deliberate NULLs (C would crash).
    unsafe {
        console_register_command(core::ptr::null(), Some(recorder), core::ptr::null());
        console_print(core::ptr::null());
        console_print_error(core::ptr::null());
        assert_eq!((*state()).command_count, 2);
    }
    assert!(history().is_empty());
}

#[test]
fn toggle_and_render_without_imgui_window() {
    let _g = fresh();
    // SAFETY: serialized.
    unsafe {
        console_render();
        console_toggle();
        assert!(console_is_visible());
        console_update();
        console_shutdown();
        console_toggle();
        assert!(!console_is_visible());
    }
}

#[cfg(feature = "imgui")]
#[test]
fn imgui_render_draws_each_line() {
    use crate::test_stubs::IG_CALLS;
    let _g = fresh();
    print("ok");
    // SAFETY: serialized.
    unsafe {
        console_print_error(c"bad".as_ptr());
        lock(&IG_CALLS).clear();
        console_render();
        assert!(lock(&IG_CALLS).is_empty(), "hidden console draws nothing");
        console_toggle();
        console_render();
    }
    assert_eq!(
        *lock(&IG_CALLS),
        [
            "begin",
            "child",
            "text",
            "text_colored",
            "end_child",
            "input",
            "end"
        ]
    );
}
