//! The C library function the light system calls. C writes its messages with
//! `printf` to the C `stdout` stream; the port calls the same `printf` so its
//! lines land in the same buffer, in the same order as C callers' output.

use core::ffi::{c_char, c_int};

// MSVC defines printf inline in its headers; the linkable symbol lives in
// legacy_stdio_definitions.lib. Only matters for local Windows test builds.
#[cfg_attr(target_env = "msvc", link(name = "legacy_stdio_definitions"))]
unsafe extern "C" {
    pub(crate) fn printf(format: *const c_char, ...) -> c_int;
}
