//! Rust ports of the engine's networking code (`src/engine/network`), one
//! module per C file. Each exports the C functions under their original
//! names; `rust/engine_ffi` links them into `libengine_rs`.

pub mod delta_compression;
pub mod entity_replication;
mod libc;
