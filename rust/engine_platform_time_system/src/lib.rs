//! The frame clock, timers and timestamp helpers from
//! `src/engine/platform/time_system.c`, ported to Rust. Every export keeps its
//! C name and ABI (`core/time_system.h`).
//!
//! The OS clocks are read exactly as the C file reads them, through the same
//! C functions (not `std::time`): `QueryPerformanceCounter` on Windows,
//! `mach_absolute_time` on Apple targets and `clock_gettime` elsewhere. That
//! keeps the arithmetic identical and lets the parity driver replace
//! `clock_gettime` with a scripted clock that both sides see.

#![allow(
    clippy::missing_safety_doc,
    reason = "every export mirrors a C function; the C header is the contract"
)]

pub mod clock;
#[cfg(test)]
mod tests;
pub mod time_system;
pub mod timestamp;
