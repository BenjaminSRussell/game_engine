//! The console state and the exported `console_*` functions.
//!
//! The state is one process-wide value, like `static ConsoleState g_console`
//! in C. Command callbacks may call back into any `console_*` function while
//! `console_execute` is running, so the state is only ever touched through a
//! raw pointer, with no reference held across a call out to C.

use core::cell::UnsafeCell;
use core::ffi::{c_char, c_int};
use core::ptr;

use crate::c::clog;

/// `MAX_COMMANDS`.
pub(crate) const MAX_COMMANDS: usize = 256;
/// `MAX_HISTORY`: log lines kept; older lines are shifted out.
pub(crate) const MAX_HISTORY: usize = 50;
/// `MAX_BUFFER_SIZE`: one log line, the input buffer and the parse buffer.
pub(crate) const MAX_BUFFER_SIZE: usize = 1024;
/// `char name[64]`.
pub(crate) const NAME_SIZE: usize = 64;
/// `char help[128]`.
pub(crate) const HELP_SIZE: usize = 128;
/// `char* argv[32]`: tokens past this are dropped.
pub(crate) const MAX_ARGS: usize = 32;
/// `char buffer[256]` in `console_help_command`.
const HELP_LINE_SIZE: usize = 256;

/// `ConsoleCommandCallback`: `void (*)(int argc, char** argv)`.
pub type ConsoleCommandCallback = Option<unsafe extern "C" fn(argc: c_int, argv: *mut *mut c_char)>;

/// `ConsoleCommand`.
#[derive(Clone, Copy)]
pub(crate) struct ConsoleCommand {
    pub(crate) name: [u8; NAME_SIZE],
    pub(crate) callback: ConsoleCommandCallback,
    pub(crate) help: [u8; HELP_SIZE],
}

/// `ConsoleLogEntry`.
#[derive(Clone, Copy)]
pub(crate) struct ConsoleLogEntry {
    pub(crate) text: [u8; MAX_BUFFER_SIZE],
    pub(crate) is_error: bool,
}

/// `ConsoleState` (without the unused `log_head`).
pub(crate) struct ConsoleState {
    pub(crate) commands: [ConsoleCommand; MAX_COMMANDS],
    pub(crate) command_count: u32,
    pub(crate) log_history: [ConsoleLogEntry; MAX_HISTORY],
    pub(crate) log_count: u32,
    pub(crate) is_visible: bool,
    /// Only the `imgui` draw path reads it; kept so `console_init` resets the
    /// same state as C.
    #[cfg_attr(
        not(feature = "imgui"),
        allow(dead_code, reason = "read only by the imgui draw path")
    )]
    pub(crate) input_buffer: [u8; MAX_BUFFER_SIZE],
}

impl ConsoleState {
    /// `{0}`: every field zero, as the C static starts.
    const ZERO: Self = Self {
        commands: [ConsoleCommand {
            name: [0; NAME_SIZE],
            callback: None,
            help: [0; HELP_SIZE],
        }; MAX_COMMANDS],
        command_count: 0,
        log_history: [ConsoleLogEntry {
            text: [0; MAX_BUFFER_SIZE],
            is_error: false,
        }; MAX_HISTORY],
        log_count: 0,
        is_visible: false,
        input_buffer: [0; MAX_BUFFER_SIZE],
    };
}

/// Holder for the process-wide state.
struct Global(UnsafeCell<ConsoleState>);

// SAFETY: the C API is single-threaded; callers serialize access, as they
// must for the C original.
unsafe impl Sync for Global {}

/// `g_console`.
static G_CONSOLE: Global = Global(UnsafeCell::new(ConsoleState::ZERO));

/// Raw pointer to `g_console`.
pub(crate) fn state() -> *mut ConsoleState {
    G_CONSOLE.0.get()
}

/// `strncpy(dst, src, n)`: copies up to `n` bytes of `src`, stopping after
/// its NUL, then pads with NULs up to `n`. Never writes `dst[n]`.
///
/// # Safety
/// `dst` must be valid for `n` byte writes and `src` a NUL-terminated string.
unsafe fn strncpy(dst: *mut u8, src: *const c_char, n: usize) {
    let src = src.cast::<u8>();
    let mut i = 0;
    // SAFETY: `src` is read up to and including its NUL, at most `n` bytes;
    // `dst` has room for `n` bytes.
    unsafe {
        while i < n {
            let b = *src.add(i);
            if b == 0 {
                break;
            }
            *dst.add(i) = b;
            i += 1;
        }
        while i < n {
            *dst.add(i) = 0;
            i += 1;
        }
    }
}

/// `strcmp(a, b) == 0`.
///
/// # Safety
/// Both must be NUL-terminated strings.
unsafe fn c_str_eq(a: *const u8, b: *const u8) -> bool {
    let mut i = 0;
    // SAFETY: both are read up to their first NUL (or first difference).
    unsafe {
        loop {
            let (x, y) = (*a.add(i), *b.add(i));
            if x != y {
                return false;
            }
            if x == 0 {
                return true;
            }
            i += 1;
        }
    }
}

/// Pointer to `g_console.commands[i]`.
///
/// # Safety
/// `i < MAX_COMMANDS`.
unsafe fn command_at(i: usize) -> *mut ConsoleCommand {
    // SAFETY: in bounds per the caller.
    unsafe {
        (&raw mut (*state()).commands)
            .cast::<ConsoleCommand>()
            .add(i)
    }
}

/// Pointer to `g_console.log_history[i]`.
///
/// # Safety
/// `i < MAX_HISTORY`.
pub(crate) unsafe fn log_entry_at(i: usize) -> *mut ConsoleLogEntry {
    // SAFETY: in bounds per the caller.
    unsafe {
        (&raw mut (*state()).log_history)
            .cast::<ConsoleLogEntry>()
            .add(i)
    }
}

/// `console_init`: resets every field, hides the console and registers the
/// built-in `help` and `clear` commands.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn console_init() {
    // SAFETY: the all-zero bit pattern is a valid ConsoleState (memset in C).
    unsafe { ptr::write_bytes(state(), 0, 1) };
    // SAFETY: the names and help strings are NUL-terminated literals.
    unsafe {
        console_register_command(
            c"help".as_ptr(),
            Some(console_help_command),
            c"List all commands".as_ptr(),
        );
        console_register_command(
            c"clear".as_ptr(),
            Some(console_clear_command),
            c"Clear console output".as_ptr(),
        );
    }
    clog!(INFO, c"console_init", c"Developer Console initialized");
}

/// `console_shutdown`: nothing to release.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn console_shutdown() {}

/// `console_update`: empty in C.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn console_update() {}

/// `console_render`: nothing unless visible. With the `imgui` feature
/// (`ENABLE_IMGUI` in C) it draws the log and the input line, and runs a
/// submitted line through `console_execute`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn console_render() {
    // SAFETY: plain field read of the global.
    if unsafe { !(*state()).is_visible } {
        return;
    }
    // SAFETY: the window is drawn from the global state through raw pointers.
    unsafe { draw_window() }
}

/// Without `imgui` (Engine's build) there is no window to draw.
#[cfg(not(feature = "imgui"))]
unsafe fn draw_window() {}

/// The `ENABLE_IMGUI` body of `console_render`.
///
/// # Safety
/// The cimgui functions must be linked; single-threaded use.
#[cfg(feature = "imgui")]
unsafe fn draw_window() {
    use crate::c::*;
    let s = state();
    // SAFETY: every global access goes through `s`; the strings are literals.
    unsafe {
        if igBegin(c"Console".as_ptr(), &raw mut (*s).is_visible, 0) {
            if igBeginChild_Str(
                c"ScrollingRegion".as_ptr(),
                ImVec2 { x: 0.0, y: -30.0 },
                CHILD_FLAGS_NONE,
                WINDOW_FLAGS_HORIZONTAL_SCROLLBAR,
            ) {
                let mut i = 0usize;
                while (i as u32) < (*s).log_count {
                    let entry = log_entry_at(i);
                    if (*entry).text[0] != 0 {
                        let text = (&raw const (*entry).text).cast::<c_char>();
                        if (*entry).is_error {
                            igTextColored(
                                ImVec4 {
                                    x: 1.0,
                                    y: 0.0,
                                    z: 0.0,
                                    w: 1.0,
                                },
                                c"%s".as_ptr(),
                                text,
                            );
                        } else {
                            igText(c"%s".as_ptr(), text);
                        }
                    }
                    i += 1;
                }
            }
            igEndChild();

            let input = (&raw mut (*s).input_buffer).cast::<c_char>();
            if igInputText(
                c"Input".as_ptr(),
                input,
                MAX_BUFFER_SIZE,
                INPUT_TEXT_FLAGS_ENTER_RETURNS_TRUE,
                ptr::null(),
                ptr::null_mut(),
            ) {
                console_execute(input);
                *input = 0;
                igSetKeyboardFocusHere(-1);
            }
        }
        igEnd();
    }
}

/// `console_register_command`: appends a command. The name keeps at most 63
/// bytes and the help text 127; a NULL help leaves it empty. Duplicate names
/// are allowed and the first one registered wins in `console_execute`.
/// With 256 commands registered it logs an error and does nothing.
///
/// Deliberate difference: C crashes on a NULL `name` (after counting the
/// slot); the port ignores the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn console_register_command(
    name: *const c_char,
    callback: ConsoleCommandCallback,
    help: *const c_char,
) {
    let s = state();
    // SAFETY: global field access through `s`; `name` and `help` are
    // NUL-terminated when non-NULL (C contract).
    unsafe {
        if (*s).command_count as usize >= MAX_COMMANDS {
            clog!(
                ERROR,
                c"console_register_command",
                c"Console command limit reached"
            );
            return;
        }
        if name.is_null() {
            return;
        }
        let cmd = command_at((*s).command_count as usize);
        (*s).command_count += 1;
        strncpy((&raw mut (*cmd).name).cast(), name, NAME_SIZE - 1);
        (*cmd).callback = callback;
        if !help.is_null() {
            strncpy((&raw mut (*cmd).help).cast(), help, HELP_SIZE - 1);
        }
    }
}

/// `strtok(buffer, " ")` / `strtok(NULL, " ")` over a NUL-terminated buffer:
/// skips spaces, returns the token start and NUL-terminates the token.
/// Only `' '` separates tokens: tabs and quotes are ordinary characters.
///
/// # Safety
/// `buf` must be NUL-terminated at or after `*pos`.
unsafe fn next_token(buf: *mut u8, pos: &mut usize) -> Option<usize> {
    // SAFETY: every read stops at the terminating NUL.
    unsafe {
        while *buf.add(*pos) == b' ' {
            *pos += 1;
        }
        if *buf.add(*pos) == 0 {
            return None;
        }
        let start = *pos;
        while *buf.add(*pos) != 0 && *buf.add(*pos) != b' ' {
            *pos += 1;
        }
        if *buf.add(*pos) == b' ' {
            *buf.add(*pos) = 0;
            *pos += 1;
        }
        Some(start)
    }
}

/// `console_execute`: ignores NULL or empty lines; otherwise echoes the line
/// with `console_print`, splits a copy of its first 1023 bytes on spaces into
/// at most 32 arguments and calls the first command whose name equals
/// `argv[0]`. A command with a NULL callback does nothing; an unknown name
/// prints the error "Unknown command".
///
/// Deliberate difference: for a line of 1023 bytes or more, C leaves the last
/// byte of its parse buffer uninitialised, so `strtok` may read past the copy
/// (undefined behaviour). The port NUL-terminates the copy at 1023 bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn console_execute(command_line: *const c_char) {
    // SAFETY: `command_line` is NUL-terminated when non-NULL (C contract).
    if command_line.is_null() || unsafe { *command_line } == 0 {
        return;
    }
    // SAFETY: as above.
    unsafe { console_print(command_line) };

    let mut buffer = [0u8; MAX_BUFFER_SIZE];
    let base = buffer.as_mut_ptr();
    // SAFETY: the buffer has MAX_BUFFER_SIZE bytes and keeps its last NUL.
    unsafe { strncpy(base, command_line, MAX_BUFFER_SIZE - 1) };

    let mut argv: [*mut c_char; MAX_ARGS] = [ptr::null_mut(); MAX_ARGS];
    let mut argc = 0usize;
    let mut pos = 0usize;
    // SAFETY: the buffer is NUL-terminated.
    let mut token = unsafe { next_token(base, &mut pos) };
    while let Some(start) = token {
        if argc >= MAX_ARGS {
            break;
        }
        // SAFETY: `start` is inside the buffer.
        argv[argc] = unsafe { base.add(start) }.cast();
        argc += 1;
        // Like C, this also runs after the 32nd argument and terminates a
        // 33rd token in the buffer.
        // SAFETY: the buffer is NUL-terminated.
        token = unsafe { next_token(base, &mut pos) };
    }

    if argc == 0 {
        return;
    }

    let s = state();
    let mut i = 0usize;
    // SAFETY: the command count is re-read each pass, as in C; the names are
    // NUL-terminated (index 63 is never written).
    unsafe {
        while (i as u32) < (*s).command_count {
            let cmd = command_at(i);
            if c_str_eq((&raw const (*cmd).name).cast(), argv[0].cast_const().cast()) {
                if let Some(callback) = (*cmd).callback {
                    callback(argc as c_int, argv.as_mut_ptr());
                }
                return;
            }
            i += 1;
        }
        console_print_error(c"Unknown command".as_ptr());
    }
}

/// Appends a log line (first 1023 bytes of `text`), shifting the oldest out
/// once 50 lines are kept.
///
/// # Safety
/// `text` is a NUL-terminated string.
unsafe fn push_log(text: *const c_char, is_error: bool) {
    let s = state();
    // SAFETY: indices are below MAX_HISTORY; global access through `s`.
    unsafe {
        if ((*s).log_count as usize) < MAX_HISTORY {
            let entry = log_entry_at((*s).log_count as usize);
            strncpy((&raw mut (*entry).text).cast(), text, MAX_BUFFER_SIZE - 1);
            (*entry).is_error = is_error;
            (*s).log_count += 1;
        } else {
            // log_history[i] = log_history[i + 1] for i in 0..49.
            ptr::copy(log_entry_at(1), log_entry_at(0), MAX_HISTORY - 1);
            let entry = log_entry_at(MAX_HISTORY - 1);
            strncpy((&raw mut (*entry).text).cast(), text, MAX_BUFFER_SIZE - 1);
            (*entry).is_error = is_error;
        }
    }
}

/// `console_print`: adds a log line and logs `"[Console] %s"` at INFO with
/// the whole text.
///
/// Deliberate difference: C crashes on NULL; the port ignores it.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn console_print(text: *const c_char) {
    if text.is_null() {
        return;
    }
    // SAFETY: `text` is NUL-terminated (C contract).
    unsafe { push_log(text, false) };
    clog!(INFO, c"console_print", c"[Console] %s", text);
}

/// `console_print_error`: adds an error log line and logs `"[Console] %s"`
/// at ERROR with the whole text.
///
/// Deliberate difference: C crashes on NULL; the port ignores it.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn console_print_error(text: *const c_char) {
    if text.is_null() {
        return;
    }
    // SAFETY: `text` is NUL-terminated (C contract).
    unsafe { push_log(text, true) };
    clog!(ERROR, c"console_print_error", c"[Console] %s", text);
}

/// `console_clear`: empties the log. Commands and visibility stay.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn console_clear() {
    let s = state();
    // SAFETY: zero is a valid log entry; global access through `s`.
    unsafe {
        ptr::write_bytes(&raw mut (*s).log_history, 0, 1);
        (*s).log_count = 0;
    }
}

/// `console_is_visible`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn console_is_visible() -> bool {
    // SAFETY: plain field read of the global.
    unsafe { (*state()).is_visible }
}

/// `console_toggle`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn console_toggle() {
    let s = state();
    // SAFETY: plain field update of the global.
    unsafe { (*s).is_visible = !(*s).is_visible };
}

/// The built-in `clear` command. C registers `console_clear` cast to the
/// callback type; this wrapper has the right signature and does the same.
unsafe extern "C" fn console_clear_command(_argc: c_int, _argv: *mut *mut c_char) {
    // SAFETY: no arguments.
    unsafe { console_clear() };
}

/// The built-in `help` command (`console_help_command`): prints
/// `"Available commands:"`, then `"  <name> - <help>"` per command, each line
/// cut to 255 bytes like `snprintf` into `char buffer[256]`.
unsafe extern "C" fn console_help_command(_argc: c_int, _argv: *mut *mut c_char) {
    // SAFETY: literal string.
    unsafe { console_print(c"Available commands:".as_ptr()) };
    let s = state();
    let mut i = 0usize;
    // SAFETY: the count is re-read each pass, as in C; names and help texts
    // are NUL-terminated inside their arrays.
    unsafe {
        while (i as u32) < (*s).command_count {
            let cmd = command_at(i);
            let mut line = [0u8; HELP_LINE_SIZE];
            let mut len = 0usize;
            let parts: [&[u8]; 4] = [b"  ", c_bytes(&(*cmd).name), b" - ", c_bytes(&(*cmd).help)];
            for part in parts {
                for &b in part {
                    if len < HELP_LINE_SIZE - 1 {
                        line[len] = b;
                        len += 1;
                    }
                }
            }
            console_print(line.as_ptr().cast());
            i += 1;
        }
    }
}

/// The bytes of a NUL-terminated string stored in a fixed array.
fn c_bytes(buf: &[u8]) -> &[u8] {
    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    &buf[..end]
}
