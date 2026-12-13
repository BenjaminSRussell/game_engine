//! The string helpers (`src/engine/core/string_utils.c`), ported to Rust.
//! Every exported function keeps its C name and ABI. `string_format` is
//! variadic, which stable Rust cannot define, so it stays in C
//! (`src/engine/core/string_format.c`).
//!
//! The ports call the platform's own `strlen`, `strchr`, `strstr`, `strspn`,
//! `strcspn`, `tolower`, `toupper` and `isspace`, so results match the C file
//! byte for byte on every platform (including the C locale's character
//! classes and the signedness of `char`).

#![allow(
    clippy::missing_safety_doc,
    reason = "every export mirrors a C function; the C header is the contract"
)]

pub mod strings;
#[cfg(test)]
mod tests;
