//! The connection manager (`src/engine/network/connection_manager.c`),
//! ported to Rust: UDP connections with sequence numbers and ack bits,
//! reliable-packet retransmission, fragmentation and reassembly, bandwidth
//! throttling, timeouts and state callbacks.
//!
//! Unix only, like the C file (it includes `<arpa/inet.h>` and
//! `<pthread.h>` unconditionally). On Windows this crate is empty.

#![allow(
    clippy::missing_safety_doc,
    reason = "every export mirrors a C function; the C header is the contract"
)]

#[cfg(unix)]
pub mod connection;
