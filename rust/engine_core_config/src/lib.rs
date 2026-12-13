//! The game configuration from `src/engine/core/config.c`, ported to Rust:
//! `config_set_defaults`, `config_validate`, `config_load`, `config_save`,
//! `config_reload_if_modified` and `config_merge`. Every export keeps its C
//! name and ABI. The INI reader reproduces C's `fgets` into a 256-byte line,
//! `sscanf("%63[^=]=%63s")`, `atoi` and `atof` exactly; numbers are written
//! with the C library's `snprintf` and clamping warnings go to the C unified
//! logger, so files and log text are byte-identical.

#![allow(
    clippy::missing_safety_doc,
    reason = "every export mirrors a C function; the C header is the contract"
)]

mod c;
pub mod config;
mod parse;
#[cfg(test)]
mod tests;

/// The logger, for `cargo test`: records each warning's format string.
#[cfg(test)]
mod test_stubs {
    use core::ffi::{CStr, c_char, c_int};
    use std::sync::Mutex;

    /// Format strings of the warnings logged so far.
    pub(crate) static LOGGED: Mutex<Vec<String>> = Mutex::new(Vec::new());

    /// Non-variadic stand-in: only the level and format are recorded.
    #[unsafe(no_mangle)]
    extern "C" fn unified_logger_log(
        level: c_int,
        _category: c_int,
        _file: *const c_char,
        _line: c_int,
        _function: *const c_char,
        format: *const c_char,
    ) {
        // SAFETY: the crate passes NUL-terminated literals.
        let f = unsafe { CStr::from_ptr(format) }.to_string_lossy();
        LOGGED
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(format!("{level} {f}"));
    }
}
