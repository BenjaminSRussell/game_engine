//! The script system (`src/engine/scripting/script_system.c`), ported to
//! Rust: a table of console commands (nine built-ins plus any registered from
//! C), a table of named float variables, and a one-line command parser that
//! dispatches to them. Despite the `lua_State` field in `ScriptSystem`, the C
//! file never touches Lua, so neither does the port. Every exported function
//! keeps its C name and ABI (`scripting/script_system.h`).
//!
//! The crate calls back into C for the unified logger (`LOG_INFO` in
//! `ScriptSystem_Init`) and for `puts`, which writes what the C file wrote
//! with `printf("...\n")` to the same C `stdout`. Both are stubbed for
//! `cargo test`.
//!
//! The C file parses arguments with `sscanf` and prints variables with
//! `%g`. The port reimplements both as glibc does them (`scanf.rs`,
//! `format.rs`), so Linux output is byte-identical.
//!
//! # Intentional divergence from C
//!
//! * NULL `name` or `desc` in `ScriptSystem_RegisterCommand` and NULL `name`
//!   in `ScriptSystem_SetVar` / `ScriptSystem_GetVar` crash in C (`strncpy`
//!   / `strcmp` on NULL). The port returns `false`, ignores the call, or
//!   returns `default_val` respectively.
//! * A command registered with a NULL function crashes C when it is run. The
//!   port treats it as found and returns `true` without calling anything.
//! * `%g` of a NaN prints glibc's `nan` / `-nan`. The Windows CRT prints
//!   `-nan(ind)` for the default negative NaN, so the C file's own output
//!   already differs by platform there.

#![allow(
    clippy::missing_safety_doc,
    reason = "every export mirrors a C function; the C source is the contract"
)]

mod c;
mod format;
mod scanf;
mod script_system;
pub use script_system::{
    CommandFunc, ScriptSystem, ScriptSystem_GetVar, ScriptSystem_Init,
    ScriptSystem_RegisterCommand, ScriptSystem_RunString, ScriptSystem_SetVar,
    ScriptSystem_Shutdown, ScriptSystem_Update,
};

#[cfg(test)]
mod tests;

/// The C functions the crate calls, for `cargo test`.
#[cfg(test)]
mod test_stubs {
    use core::ffi::{CStr, c_char, c_int};
    use std::sync::Mutex;

    /// `(level, category, function, format)` of every logger call.
    pub(crate) static LOGS: Mutex<Vec<(c_int, c_int, String, String)>> = Mutex::new(Vec::new());

    /// Every line the crate wrote to `stdout`, without the newline.
    pub(crate) static OUT: Mutex<Vec<Vec<u8>>> = Mutex::new(Vec::new());

    /// Non-variadic stand-in: records the level, category, function and
    /// format, not the variadic argument (its ABI differs by platform).
    #[unsafe(no_mangle)]
    extern "C" fn unified_logger_log(
        level: c_int,
        category: c_int,
        _file: *const c_char,
        _line: c_int,
        function: *const c_char,
        format: *const c_char,
    ) {
        // SAFETY: the crate always passes NUL-terminated literals.
        let (function, format) = unsafe {
            (
                CStr::from_ptr(function).to_string_lossy().into_owned(),
                CStr::from_ptr(format).to_string_lossy().into_owned(),
            )
        };
        LOGS.lock()
            .unwrap_or_else(|e| e.into_inner())
            .push((level, category, function, format));
    }
}
