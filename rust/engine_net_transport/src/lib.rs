//! Rust ports of the engine's network transport code
//! (`src/engine/network/transport`).
//!
//! These modules call back into C (`udp_socket_send_to`,
//! `get_current_time_ms`, `unified_logger_log`). They live in their own
//! crate, apart from `engine_net`, so their object files, and those
//! undefined symbols, are only pulled into a binary that uses them. Test
//! programs that link `libengine_rs` for another module then need no stubs.

mod engine;
pub mod reliable_channel;
