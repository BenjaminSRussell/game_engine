//! Entity state synchronization (`src/engine/network/state_sync.c`),
//! ported to Rust: registered entities with transform, velocity and
//! animation state, snapshots, applying remote state, interpolation,
//! prediction, the (pass-through) delta compression and statistics.
//!
//! Unlike the socket crates this one is portable: it uses no sockets, only
//! the C allocator and a monotonic clock.

#![allow(
    clippy::missing_safety_doc,
    reason = "every export mirrors a C function; the C header is the contract"
)]

pub mod state_sync;
