//! The developer console (`src/engine/scripting/console.c`), ported to Rust:
//! a command registry, a 50-line log and a space-separated command parser
//! that dispatches to C callbacks. Every exported function keeps its C name
//! and ABI (`scripting/console.h`).
//!
//! The crate calls back into C for the unified logger and, with the `imgui`
//! feature (the C file's `ENABLE_IMGUI`), for the cimgui functions that draw
//! the console window. Both are stubbed for `cargo test`.
//!
//! # Intentional divergence from C
//!
//! * `console_register_command`, `console_print` and `console_print_error`
//!   crash in C on a NULL name or text; the port ignores the call.
//! * `console_execute` on a line of 1023 bytes or more: C copies 1023 bytes
//!   into an uninitialised 1024-byte buffer and never terminates it, so the
//!   tokenizer can read past the copy (undefined behaviour). The port
//!   terminates the copy, as the code evidently intends.
//! * The built-in `clear` command: C registers `console_clear` cast to the
//!   callback type; the port registers a wrapper with the right signature.

#![allow(
    clippy::missing_safety_doc,
    reason = "every export mirrors a C function; the C source is the contract"
)]

mod c;
mod console;
pub use console::{
    ConsoleCommandCallback, console_clear, console_execute, console_init, console_is_visible,
    console_print, console_print_error, console_register_command, console_render, console_shutdown,
    console_toggle, console_update,
};

#[cfg(test)]
mod tests;

/// The C functions the crate calls, for `cargo test`.
#[cfg(test)]
#[allow(non_snake_case, reason = "the cimgui stubs keep their C names")]
mod test_stubs {
    use core::ffi::{CStr, c_char, c_int};
    use std::sync::Mutex;

    /// `(level, category, function, format)` of every logger call.
    pub(crate) static LOGS: Mutex<Vec<(c_int, c_int, String, String)>> = Mutex::new(Vec::new());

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

    /// Names of the cimgui calls, in order.
    #[cfg(feature = "imgui")]
    pub(crate) static IG_CALLS: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());

    #[cfg(feature = "imgui")]
    fn ig(name: &'static str) {
        IG_CALLS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(name);
    }

    #[cfg(feature = "imgui")]
    #[unsafe(no_mangle)]
    extern "C" fn igBegin(_name: *const c_char, _p_open: *mut bool, _flags: c_int) -> bool {
        ig("begin");
        true
    }

    #[cfg(feature = "imgui")]
    #[unsafe(no_mangle)]
    extern "C" fn igEnd() {
        ig("end");
    }

    #[cfg(feature = "imgui")]
    #[unsafe(no_mangle)]
    extern "C" fn igBeginChild_Str(
        _id: *const c_char,
        _size: crate::c::ImVec2,
        _child_flags: c_int,
        _window_flags: c_int,
    ) -> bool {
        ig("child");
        true
    }

    #[cfg(feature = "imgui")]
    #[unsafe(no_mangle)]
    extern "C" fn igEndChild() {
        ig("end_child");
    }

    /// Non-variadic stand-in; the text argument is not read.
    #[cfg(feature = "imgui")]
    #[unsafe(no_mangle)]
    extern "C" fn igText(_fmt: *const c_char) {
        ig("text");
    }

    /// Non-variadic stand-in; the text argument is not read.
    #[cfg(feature = "imgui")]
    #[unsafe(no_mangle)]
    extern "C" fn igTextColored(_col: crate::c::ImVec4, _fmt: *const c_char) {
        ig("text_colored");
    }

    #[cfg(feature = "imgui")]
    #[unsafe(no_mangle)]
    extern "C" fn igInputText(
        _label: *const c_char,
        _buf: *mut c_char,
        _buf_size: usize,
        _flags: c_int,
        _callback: *const core::ffi::c_void,
        _user_data: *mut core::ffi::c_void,
    ) -> bool {
        ig("input");
        false
    }

    #[cfg(feature = "imgui")]
    #[unsafe(no_mangle)]
    extern "C" fn igSetKeyboardFocusHere(_offset: c_int) {
        ig("focus");
    }
}
