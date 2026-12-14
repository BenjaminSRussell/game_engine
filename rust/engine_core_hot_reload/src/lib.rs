//! Module hot reload and the reload-state store
//! (`src/engine/core/hot_reload.c`), ported to Rust. Every exported function
//! keeps its C name and ABI; `HotReloadConfig` and `ReloadState` match
//! `core/hot_reload.h`.
//!
//! The crate calls back into C for the unified logger and for the
//! operating-system calls (`stat`, `dlopen`, `dlclose`, `dlsym`, `dlerror`,
//! `usleep`); `cargo test` replaces those with stubs and a mock. The maps
//! come from `engine_core_hashmap`. See `hot_reload` for the C quirks kept
//! and the intentional divergences.

#![allow(
    clippy::missing_safety_doc,
    reason = "every export mirrors a C function; the C source is the contract"
)]

mod c;
mod hot_reload;
mod os;
pub use hot_reload::*;

#[cfg(test)]
mod tests;

/// The logger, for `cargo test`.
#[cfg(test)]
mod test_stubs {
    use core::ffi::{c_char, c_int};

    /// Non-variadic stand-in: the logged text is not checked by unit tests.
    #[unsafe(no_mangle)]
    extern "C" fn unified_logger_log(
        _level: c_int,
        _category: c_int,
        _file: *const c_char,
        _line: c_int,
        _function: *const c_char,
        _format: *const c_char,
    ) {
    }
}
