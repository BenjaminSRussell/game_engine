//! printf-style `%.Nf` for the reports and the CSV export.
//!
//! Rust's `{:.N}` and C's `%.Nf` both print the exact binary value rounded
//! half to even, and both keep the sign of negative zero. They differ only on
//! infinities and NaN, which this module spells the way the C library does.

use core::fmt::Write as _;

/// Appends `value` as C's `printf("%.<precision>f", value)` would print it.
pub(crate) fn fixed(out: &mut String, value: f64, precision: usize) {
    if value.is_nan() {
        // glibc prints the sign of a NaN; Apple's libc and the MSVC CRT's
        // plain "nan" spelling do not.
        if cfg!(target_os = "linux") && value.is_sign_negative() {
            out.push_str("-nan");
        } else {
            out.push_str("nan");
        }
    } else if value.is_infinite() {
        out.push_str(if value < 0.0 { "-inf" } else { "inf" });
    } else {
        let _ = write!(out, "{value:.precision$}");
    }
}

/// `fixed` for an `f32` argument, which C promotes to `double`.
pub(crate) fn fixed32(out: &mut String, value: f32, precision: usize) {
    fixed(out, f64::from(value), precision);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(v: f64, p: usize) -> String {
        let mut s = String::new();
        fixed(&mut s, v, p);
        s
    }

    #[test]
    fn matches_c_printf() {
        // Values glibc and Apple's libc print this way.
        assert_eq!(f(0.125, 2), "0.12");
        assert_eq!(f(0.375, 2), "0.38");
        assert_eq!(f(2.5, 0), "2");
        assert_eq!(f(3.5, 0), "4");
        assert_eq!(f(-0.0, 2), "-0.00");
        assert_eq!(f(-0.001, 2), "-0.00");
        assert_eq!(f(16.67, 2), "16.67");
        assert_eq!(f(f64::from(16.67_f32), 2), "16.67");
        assert_eq!(f(1e20, 1), "100000000000000000000.0");
        assert_eq!(f(f64::INFINITY, 2), "inf");
        assert_eq!(f(f64::NEG_INFINITY, 1), "-inf");
        assert_eq!(f(f64::NAN, 2), "nan");
    }
}
