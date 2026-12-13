//! Client prediction and reconciliation, ported from
//! `src/engine/network/prediction/net_prediction_impl.c`.
//!
//! This is its own crate, not part of `engine_net`, because it logs through
//! the C logger (`unified_logger_log`). Keeping it apart means binaries that
//! link `engine_rs` for other modules don't pick up that undefined symbol.

#![allow(
    clippy::missing_safety_doc,
    reason = "every export mirrors a C function; the C header is the contract"
)]

mod c;
pub mod prediction;
