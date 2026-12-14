//! The C functions the surface atlas calls: the lightmap packer lifecycle
//! (`lighting/lightmaps/lightmap_packer.h`) and the unified logger. The atlas
//! makes no GPU or renderer calls.
//!
//! No C or Rust file in the tree defines `lighting_lightmap_packer_init` or
//! `lighting_lightmap_packer_shutdown` (the header only declares them), just
//! as for the C original. They stay C externs; `cargo test` and the parity
//! driver supply stand-ins.

use core::ffi::{c_char, c_int};

unsafe extern "C" {
    /// `lighting_lightmap_packer_init`; the atlas ignores its result.
    pub(crate) fn lighting_lightmap_packer_init() -> c_int;
    /// `lighting_lightmap_packer_shutdown`.
    pub(crate) fn lighting_lightmap_packer_shutdown();
    /// `core/logging/unified_logger.h`.
    pub(crate) fn unified_logger_log(
        level: c_int,
        category: c_int,
        file: *const c_char,
        line: c_int,
        function: *const c_char,
        format: *const c_char,
        ...
    );
}

/// `LOG_LEVEL_INFO`.
pub(crate) const INFO: c_int = 2;
/// `LOG_CAT_GENERAL`: the plain `LOG_*` macros.
pub(crate) const LOG_CAT_GENERAL: c_int = 0;
