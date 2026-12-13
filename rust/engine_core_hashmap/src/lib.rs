//! The generic hash map (`src/engine/core/containers/hashmap.c`), ported to
//! Rust. Every exported function keeps its C name and ABI, and `HashMap` and
//! `HashEntry` are `#[repr(C)]` with the C field order, so C callers (the asset
//! manager, hot reload, the UI atlas, the material system) keep working.

#![allow(
    clippy::missing_safety_doc,
    reason = "every export mirrors a C function; the C header is the contract"
)]

pub mod hashmap;
#[cfg(test)]
mod tests;
