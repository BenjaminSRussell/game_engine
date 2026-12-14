//! The asset manager (`src/engine/core/resource/asset_manager.c`), ported to
//! Rust. Every exported function keeps its C name and ABI, and `AssetManager`
//! and `Asset` are `#[repr(C)]` with the field order of
//! `include/core/asset_manager.h`, so C callers keep working.
//!
//! What stays in C: file access (`vfs_*` from `core/resource/vfs.c`), the
//! instance registry (`asset_instance_registry_*` from
//! `core/resource/asset_instance.c`) and the logger. Most of the C module is
//! stubs (hot reload, async preload, LOD, unload, report); they stay no-ops.
//!
//! Deliberate differences from C, all on inputs where C crashes:
//! - `asset_manager_load` with a NULL `id` or `path` stores an empty string
//!   where C's `strncpy` would dereference NULL.

#![allow(
    clippy::missing_safety_doc,
    reason = "every export mirrors a C function; the C header is the contract"
)]

pub(crate) mod c;
pub mod manager;
pub mod types;

#[cfg(test)]
mod tests;
