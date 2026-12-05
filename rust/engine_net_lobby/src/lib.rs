//! The lobby system (`src/engine/network/matchmaking/lobby_system.c`), ported
//! to Rust: the `LobbySystem` method table, local lobby create / join /
//! leave, kicks, host changes, ready state, chat, settings, the 32-slot
//! event queue, the mock lobby search, and the string helpers.
//!
//! This is its own crate so the lobby code and its `time` / C allocator
//! imports stay out of binaries that link `engine_rs` for other modules.

#![allow(
    clippy::missing_safety_doc,
    reason = "every export mirrors a C function; the C header is the contract"
)]

mod c;
pub mod lobby;
