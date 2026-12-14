//! The command and variable tables and the exported `ScriptSystem_*`
//! functions.
//!
//! The tables are one process-wide value, like the C file's statics. A
//! registered command may call back into any `ScriptSystem_*` function while
//! `ScriptSystem_RunString` is running it, so the state is only ever touched
//! through a raw pointer, with no reference held across a call out to C.

use core::cell::UnsafeCell;
use core::ffi::{CStr, c_char, c_void};
use core::ptr;

use crate::c::{clog, put_line};
use crate::format::format_g;
use crate::scanf::{is_space, scan_float, scan_token};

/// `MAX_COMMANDS`.
pub(crate) const MAX_COMMANDS: usize = 128;
/// `MAX_VARS`.
pub(crate) const MAX_VARS: usize = 256;
/// `char name[64]` of commands and variables; 63 bytes are stored.
const NAME_SIZE: usize = 64;
/// `char description[128]`; 127 bytes are stored.
const DESC_SIZE: usize = 128;
/// Longest stored name (`strncpy(..., 63)`, `%63s`, the 63-byte command
/// name in `ScriptSystem_RunString`).
const NAME_MAX: usize = NAME_SIZE - 1;

/// `CommandFunc`: `void (*)(const char *args)`.
pub type CommandFunc = Option<unsafe extern "C" fn(args: *const c_char)>;

/// `ScriptSystem` from `scripting/script_system.h`. `state` is a
/// `struct lua_State *` that the system only ever sets to NULL.
#[repr(C)]
#[derive(Debug)]
pub struct ScriptSystem {
    /// Always NULL: the C file has no Lua state.
    pub state: *mut c_void,
}

/// `CommandEntry`.
#[derive(Clone, Copy)]
struct CommandEntry {
    name: [u8; NAME_SIZE],
    func: CommandFunc,
    description: [u8; DESC_SIZE],
}

/// `ScriptVar`. `min_val` / `max_val` are written but never read, as in C.
#[derive(Clone, Copy)]
struct ScriptVar {
    name: [u8; NAME_SIZE],
    value: f32,
    #[allow(dead_code, reason = "written like C's field, never read")]
    min_val: f32,
    #[allow(dead_code, reason = "written like C's field, never read")]
    max_val: f32,
}

/// The C file's statics.
struct State {
    commands: [CommandEntry; MAX_COMMANDS],
    command_count: usize,
    vars: [ScriptVar; MAX_VARS],
    var_count: usize,
}

/// Holder for the one process-wide [`State`].
struct Global(UnsafeCell<State>);

// SAFETY: the C API is single-threaded, like the C statics it replaces.
unsafe impl Sync for Global {}

static STATE: Global = Global(UnsafeCell::new(State {
    commands: [CommandEntry {
        name: [0; NAME_SIZE],
        func: None,
        description: [0; DESC_SIZE],
    }; MAX_COMMANDS],
    command_count: 0,
    vars: [ScriptVar {
        name: [0; NAME_SIZE],
        value: 0.0,
        min_val: 0.0,
        max_val: 0.0,
    }; MAX_VARS],
    var_count: 0,
}));

fn state() -> *mut State {
    STATE.0.get()
}

/// The NUL-terminated string stored in a fixed buffer.
fn c_str(buf: &[u8]) -> &[u8] {
    let len = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    &buf[..len]
}

/// `strncpy(dst, src, n)`: copies up to `n` bytes and zero-fills the rest of
/// the `n`. Bytes from `n` on are left alone (they stay zero: nothing ever
/// writes them).
fn strncpy(dst: &mut [u8], src: &[u8], n: usize) {
    let len = src.len().min(n);
    dst[..len].copy_from_slice(&src[..len]);
    dst[len..n].fill(0);
}

/// `strcpy(dst, src)`.
fn strcpy(dst: &mut [u8], src: &[u8]) {
    dst[..src.len()].copy_from_slice(src);
    dst[src.len()] = 0;
}

/// The bytes of a C string argument.
///
/// # Safety
/// `p` must be NULL or a NUL-terminated string that outlives the result.
unsafe fn bytes<'a>(p: *const c_char) -> Option<&'a [u8]> {
    // SAFETY: per the contract.
    (!p.is_null()).then(|| unsafe { CStr::from_ptr(p) }.to_bytes())
}

/// Index of the variable named `name` (compared in full, like `strcmp`).
///
/// # Safety
/// No other reference to the state may be live.
unsafe fn find_var(name: &[u8]) -> Option<usize> {
    // SAFETY: per the contract.
    let st = unsafe { &*state() };
    (0..st.var_count).find(|&i| c_str(&st.vars[i].name) == name)
}

// =============================================================================
// BUILT-IN COMMANDS
// =============================================================================

/// `print <text>`: the rest of the line.
unsafe extern "C" fn cmd_print(args: *const c_char) {
    // SAFETY: RunString passes the rest of its NUL-terminated line.
    put_line(unsafe { bytes(args) }.unwrap_or(b""));
}

/// `help`: every command and its description, in table order.
unsafe extern "C" fn cmd_help(_args: *const c_char) {
    put_line(b"=== Available Commands ===");
    let mut i = 0;
    loop {
        // Re-read each time, like the C loop over the globals; nothing below
        // calls back into the system.
        // SAFETY: no reference to the state is held across calls.
        let line = unsafe {
            let st = &*state();
            if i >= st.command_count {
                break;
            }
            let e = &st.commands[i];
            let mut line = b"  ".to_vec();
            line.extend_from_slice(c_str(&e.name));
            line.extend_from_slice(b" - ");
            line.extend_from_slice(c_str(&e.description));
            line
        };
        put_line(&line);
        i += 1;
    }
}

/// `set <name> <value>`: `sscanf(args, "%63s %f")`, then find or create.
unsafe extern "C" fn cmd_set(args: *const c_char) {
    // SAFETY: RunString passes the rest of its NUL-terminated line.
    let Some(s) = (unsafe { bytes(args) }) else {
        return;
    };
    let Some((name, pos)) = scan_token(s, 0, NAME_MAX) else {
        return;
    };
    let Some(value) = scan_float(s, pos) else {
        return;
    };
    // SAFETY: no other reference to the state is live.
    unsafe {
        if let Some(i) = find_var(name) {
            (*state()).vars[i].value = value;
            return;
        }
        let st = &mut *state();
        if st.var_count < MAX_VARS {
            let v = &mut st.vars[st.var_count];
            strncpy(&mut v.name, name, NAME_MAX);
            v.value = value;
            v.min_val = -1e9;
            v.max_val = 1e9;
            st.var_count += 1;
        }
    }
}

/// `get <name>`: prints `name = %g`, or that it is not set.
unsafe extern "C" fn cmd_get(args: *const c_char) {
    // SAFETY: RunString passes the rest of its NUL-terminated line.
    let token = unsafe { bytes(args) }.and_then(|s| scan_token(s, 0, NAME_MAX));
    let Some((name, _)) = token else {
        put_line(b"usage: get <name>");
        return;
    };
    let mut line = name.to_vec();
    // SAFETY: no other reference to the state is live.
    match unsafe { find_var(name) } {
        Some(i) => {
            // SAFETY: as above.
            let value = unsafe { (*state()).vars[i].value };
            line.extend_from_slice(b" = ");
            line.extend_from_slice(format_g(value).as_bytes());
        }
        None => line.extend_from_slice(b" is not set"),
    }
    put_line(&line);
}

/// `spawn`, `teleport`, `give`, `time`, `weather`: C parses the arguments
/// into locals and drops them (the effects are placeholders), so nothing
/// is observable.
unsafe extern "C" fn cmd_placeholder(_args: *const c_char) {}

/// The nine built-ins, in C's registration order.
const BUILTINS: [(&[u8], CommandFunc, &[u8]); 9] = [
    (b"print", Some(cmd_print), b"Print a message"),
    (b"help", Some(cmd_help), b"Show available commands"),
    (b"set", Some(cmd_set), b"Set a variable: set <name> <value>"),
    (b"get", Some(cmd_get), b"Get a variable value: get <name>"),
    (
        b"spawn",
        Some(cmd_placeholder),
        b"Spawn entity: spawn <type> [x] [y] [z]",
    ),
    (
        b"teleport",
        Some(cmd_placeholder),
        b"Teleport player: teleport <x> <y> <z>",
    ),
    (
        b"give",
        Some(cmd_placeholder),
        b"Give item: give <item> [count]",
    ),
    (b"time", Some(cmd_placeholder), b"Set time: time <hour>"),
    (
        b"weather",
        Some(cmd_placeholder),
        b"Set weather: weather <clear|rain|storm>",
    ),
];

/// `register_builtin_commands`: resets the table to the nine built-ins.
///
/// # Safety
/// No other reference to the state may be live.
unsafe fn register_builtin_commands() {
    // SAFETY: per the contract.
    let st = unsafe { &mut *state() };
    st.command_count = 0;
    for (name, func, desc) in BUILTINS {
        let e = &mut st.commands[st.command_count];
        strcpy(&mut e.name, name);
        e.func = func;
        strcpy(&mut e.description, desc);
        st.command_count += 1;
    }
}

// =============================================================================
// SCRIPT SYSTEM API
// =============================================================================

/// Registers the built-in commands (dropping any registered ones) and logs
/// the count. False for a NULL `system`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ScriptSystem_Init(system: *mut ScriptSystem) -> bool {
    if system.is_null() {
        return false;
    }
    // SAFETY: the caller passes a valid ScriptSystem; no state reference is
    // live.
    let count = unsafe {
        (*system).state = ptr::null_mut();
        register_builtin_commands();
        (*state()).command_count
    };
    clog!(
        INFO,
        c"ScriptSystem_Init",
        c"Scripting system initialized with %d commands",
        count as core::ffi::c_int
    );
    true
}

/// Clears both tables. Does nothing for a NULL `system`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ScriptSystem_Shutdown(system: *mut ScriptSystem) {
    if system.is_null() {
        return;
    }
    // SAFETY: the caller passes a valid ScriptSystem; no state reference is
    // live.
    unsafe {
        (*system).state = ptr::null_mut();
        let st = &mut *state();
        st.command_count = 0;
        st.var_count = 0;
    }
}

/// Does nothing (C has no queued commands).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ScriptSystem_Update(_system: *mut ScriptSystem, _delta_time: f32) {}

/// Runs one line: the first whitespace-separated word (at most 63 bytes)
/// names the command, and the rest after the whitespace is its argument
/// string. True for a blank line or a known command, false for an unknown
/// one or a NULL argument.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ScriptSystem_RunString(
    system: *mut ScriptSystem,
    script: *const c_char,
) -> bool {
    if system.is_null() || script.is_null() {
        return false;
    }
    // SAFETY: the caller passes a NUL-terminated line.
    let s = unsafe { CStr::from_ptr(script) }.to_bytes();
    let mut pos = 0;
    while pos < s.len() && is_space(s[pos]) {
        pos += 1;
    }
    if pos == s.len() {
        return true;
    }
    // Up to 63 bytes; a longer word is cut and the rest of it becomes the
    // start of the arguments, as in C.
    let start = pos;
    while pos < s.len() && !is_space(s[pos]) && pos - start < NAME_MAX {
        pos += 1;
    }
    let cmd_name = &s[start..pos];
    while pos < s.len() && is_space(s[pos]) {
        pos += 1;
    }
    // SAFETY: no reference to the state is held while the command runs.
    let found = unsafe {
        let st = &*state();
        (0..st.command_count)
            .find(|&j| c_str(&st.commands[j].name) == cmd_name)
            .map(|j| st.commands[j].func)
    };
    match found {
        Some(func) => {
            if let Some(f) = func {
                // SAFETY: `pos` is within the line, so this is its NUL-
                // terminated tail; `f` was registered as a CommandFunc.
                unsafe { f(script.add(pos)) };
            }
            true
        }
        None => false,
    }
}

/// Appends a command (name cut to 63 bytes, description to 127). Duplicates
/// are allowed; the first match wins when run. False when the table is full.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ScriptSystem_RegisterCommand(
    name: *const c_char,
    func: CommandFunc,
    desc: *const c_char,
) -> bool {
    // SAFETY: no other reference to the state is live; strings are NULL or
    // NUL-terminated.
    unsafe {
        let st = &mut *state();
        if st.command_count >= MAX_COMMANDS {
            return false;
        }
        let (Some(name), Some(desc)) = (bytes(name), bytes(desc)) else {
            return false;
        };
        let e = &mut st.commands[st.command_count];
        strncpy(&mut e.name, name, NAME_MAX);
        e.func = func;
        strncpy(&mut e.description, desc, DESC_SIZE - 1);
        st.command_count += 1;
    }
    true
}

/// The variable's value, or `default_val` if it is not set.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ScriptSystem_GetVar(name: *const c_char, default_val: f32) -> f32 {
    // SAFETY: `name` is NULL or NUL-terminated; no state reference is live.
    unsafe {
        let Some(name) = bytes(name) else {
            return default_val;
        };
        match find_var(name) {
            Some(i) => (*state()).vars[i].value,
            None => default_val,
        }
    }
}

/// Sets a variable, creating it (name cut to 63 bytes) if no variable has
/// exactly this name and the table has room.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ScriptSystem_SetVar(name: *const c_char, value: f32) {
    // SAFETY: `name` is NULL or NUL-terminated; no state reference is live.
    unsafe {
        let Some(name) = bytes(name) else {
            return;
        };
        if let Some(i) = find_var(name) {
            (*state()).vars[i].value = value;
            return;
        }
        let st = &mut *state();
        if st.var_count < MAX_VARS {
            let v = &mut st.vars[st.var_count];
            strncpy(&mut v.name, name, NAME_MAX);
            v.value = value;
            st.var_count += 1;
        }
    }
}
