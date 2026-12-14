//! The subsystem registry
//! (`src/engine/core/initialization/private/subsystem_manager.c`), ported to
//! Rust: a fixed table of up to 64 subsystem descriptors that are sorted by
//! priority, created and initialized in order, ticked, and shut down in
//! reverse. Every exported function keeps its C name and ABI
//! (`core/initialization/public/subsystem_registry.h`).
//!
//! The crate calls back into C for the unified logger (stubbed for
//! `cargo test`) and for each subsystem's create and vtable callbacks.
//!
//! # Intentional divergence from C
//!
//! * `subsystem_registry_initialize_all` with nothing registered: C's bubble
//!   sort computes `0u32 - 1` and reads far past the 64-entry array
//!   (undefined behaviour). The port skips the sort and returns true after
//!   logging `Initializing 0 subsystems...`.
//! * `subsystem_registry_shutdown_all`: if a `shutdown` callback clears its
//!   own entry (by re-entering `subsystem_registry_shutdown_all`), C then
//!   dereferences the NULL instance; the port skips `destroy` instead.
//! * The C entry's `registered` flag is written and never read, so the port
//!   does not keep it.

#![allow(
    clippy::missing_safety_doc,
    reason = "every export mirrors a C function; the C source is the contract"
)]

mod c;
mod registry;
pub use registry::{
    EngineConfig, ISubsystem, ISubsystemVTable, MAX_SUBSYSTEMS, SubsystemDescriptor,
    subsystem_registry_get, subsystem_registry_initialize_all, subsystem_registry_register,
    subsystem_registry_shutdown_all, subsystem_registry_update_all,
};

#[cfg(test)]
mod tests;

/// The C function the crate calls, for `cargo test`.
#[cfg(test)]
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
}
