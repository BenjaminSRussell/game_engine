//! The C library behaviour `config_load` depends on, reproduced exactly:
//! `fgets` into a 256-byte buffer, `sscanf(line, "%63[^=]=%63s", ...)`,
//! `atoi` and `atof` (`strtod`), all in the "C" locale.

use core::ffi::c_int;

/// `fgets(line, 256, file)`: each call returns at most 255 bytes, ending
/// after the first newline. A longer line comes back in several pieces.
pub(crate) fn fgets_chunks(data: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut rest = data;
    core::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        let limit = rest.len().min(255);
        let end = rest[..limit]
            .iter()
            .position(|&b| b == b'\n')
            .map_or(limit, |i| i + 1);
        let (chunk, tail) = rest.split_at(end);
        rest = tail;
        Some(chunk)
    })
}

/// `isspace` in the "C" locale.
fn is_c_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

/// `sscanf(line, "%63[^=]=%63s", key, value) == 2`: the key is 1 to 63
/// bytes up to an `=`, and the value is 1 to 63 non-space bytes after any
/// spaces. `sscanf` reads a C string, so the line ends at its first NUL.
pub(crate) fn scan_key_value(line: &[u8]) -> Option<(&[u8], &[u8])> {
    let line = line
        .iter()
        .position(|&b| b == 0)
        .map_or(line, |nul| &line[..nul]);
    let key_len = line.iter().take(63).take_while(|&&b| b != b'=').count();
    if key_len == 0 {
        return None;
    }
    let rest = line[key_len..].strip_prefix(b"=")?;
    let skip = rest.iter().take_while(|&&b| is_c_space(b)).count();
    let rest = &rest[skip..];
    let value_len = rest
        .iter()
        .take(63)
        .take_while(|&&b| !is_c_space(b))
        .count();
    if value_len == 0 {
        return None;
    }
    Some((&line[..key_len], &rest[..value_len]))
}

/// The optional sign `strtol` and `strtod` accept, and the bytes after it.
fn sign(s: &[u8]) -> (bool, &[u8]) {
    match s.first() {
        Some(b'-') => (true, &s[1..]),
        Some(b'+') => (false, &s[1..]),
        _ => (false, s),
    }
}

/// `atoi`. glibc and macOS return `(int)strtol(s, NULL, 10)`: the value
/// saturates at the 64-bit `long` range, then keeps its low 32 bits. The
/// Windows CRT saturates at the `int` range.
pub(crate) fn c_atoi(s: &[u8]) -> c_int {
    let skip = s.iter().take_while(|&&b| is_c_space(b)).count();
    let (negative, digits) = sign(&s[skip..]);
    let mut value: i128 = 0;
    for &b in digits.iter().take_while(|b| b.is_ascii_digit()) {
        // Past any `long`, so saturating here changes nothing.
        value = (value * 10 + i128::from(b - b'0')).min(1 << 70);
    }
    if negative {
        value = -value;
    }
    #[cfg(windows)]
    let value = value.clamp(i128::from(i32::MIN), i128::from(i32::MAX));
    #[cfg(not(windows))]
    let value = value.clamp(i128::from(i64::MIN), i128::from(i64::MAX));
    // C's conversion of the `long` to `int` keeps the low 32 bits.
    value as c_int
}

/// The length of the ASCII-case-insensitive prefix `word` at the start of
/// `s`, if `s` starts with it.
fn starts_with_word(s: &[u8], word: &[u8]) -> bool {
    s.len() >= word.len() && s[..word.len()].eq_ignore_ascii_case(word)
}

/// `atof`, which is `strtod(s, NULL)`: the longest prefix that is a decimal
/// or hexadecimal float, an infinity or a NaN, correctly rounded; 0 when
/// there is none. A NaN keeps its sign; its payload is not reproduced.
pub(crate) fn c_atof(s: &[u8]) -> f64 {
    let skip = s.iter().take_while(|&&b| is_c_space(b)).count();
    let (negative, body) = sign(&s[skip..]);
    let apply = |v: f64| if negative { -v } else { v };
    if starts_with_word(body, b"inf") {
        return apply(f64::INFINITY);
    }
    if starts_with_word(body, b"nan") {
        return apply(f64::NAN);
    }
    if body.len() >= 2
        && body[0] == b'0'
        && matches!(body[1], b'x' | b'X')
        && let Some(v) = hex_float(&body[2..])
    {
        return apply(v);
    }
    match decimal_prefix(body) {
        Some(text) => apply(text.parse::<f64>().unwrap_or(0.0)),
        // No conversion: strtod returns +0 whatever the sign.
        None => 0.0,
    }
}

/// The decimal float at the start of `s` (`digits[.digits][e[sign]digits]`,
/// at least one mantissa digit), rewritten for Rust's parser.
fn decimal_prefix(s: &[u8]) -> Option<String> {
    let int_len = s.iter().take_while(|b| b.is_ascii_digit()).count();
    let mut end = int_len;
    let mut frac_len = 0;
    if s.get(end) == Some(&b'.') {
        frac_len = s[end + 1..]
            .iter()
            .take_while(|b| b.is_ascii_digit())
            .count();
        end += 1 + frac_len;
    }
    if int_len + frac_len == 0 {
        return None;
    }
    let mut text = String::with_capacity(end + 8);
    text.push_str(core::str::from_utf8(&s[..int_len]).ok()?);
    text.push('.');
    text.push_str(core::str::from_utf8(&s[int_len + 1..int_len + 1 + frac_len]).ok()?);
    if text == "." {
        return None;
    }
    if text.starts_with('.') {
        text.insert(0, '0');
    }
    if matches!(s.get(end), Some(b'e' | b'E')) {
        let (exp_negative, exp_digits) = sign(&s[end + 1..]);
        let n = exp_digits.iter().take_while(|b| b.is_ascii_digit()).count();
        if n > 0 {
            // Saturate the exponent: anything past ±10^6 already over- or
            // underflows, whatever the mantissa's length (at most 63 bytes).
            let mut e: i64 = 0;
            for &b in &exp_digits[..n] {
                e = (e * 10 + i64::from(b - b'0')).min(1_000_000);
            }
            text.push('e');
            if exp_negative {
                text.push('-');
            }
            text.push_str(&e.to_string());
        }
    }
    Some(text)
}

/// The value of one hexadecimal digit.
fn hex_digit(b: u8) -> Option<u64> {
    (b as char).to_digit(16).map(u64::from)
}

/// A hexadecimal float after its `0x` (`h[.h][p[sign]digits]`, at least one
/// digit), correctly rounded to nearest even. `None` when no digit follows,
/// in which case strtod reads just the `0`.
fn hex_float(s: &[u8]) -> Option<f64> {
    let mut mantissa: u64 = 0;
    let mut sticky = false;
    let mut exp2: i64 = 0;
    let mut digits = 0usize;
    let mut i = 0;
    let mut after_point = false;
    loop {
        match s.get(i) {
            Some(&b'.') if !after_point => after_point = true,
            Some(&b) => {
                let Some(d) = hex_digit(b) else { break };
                digits += 1;
                if mantissa >> 60 == 0 {
                    mantissa = mantissa << 4 | d;
                    if after_point {
                        exp2 -= 4;
                    }
                } else {
                    sticky |= d != 0;
                    if !after_point {
                        exp2 += 4;
                    }
                }
            }
            None => break,
        }
        i += 1;
    }
    if digits == 0 {
        return None;
    }
    if matches!(s.get(i), Some(b'p' | b'P')) {
        let (exp_negative, exp_digits) = sign(&s[i + 1..]);
        let n = exp_digits.iter().take_while(|b| b.is_ascii_digit()).count();
        if n > 0 {
            let mut e: i64 = 0;
            for &b in &exp_digits[..n] {
                e = (e * 10 + i64::from(b - b'0')).min(1 << 40);
            }
            exp2 += if exp_negative { -e } else { e };
        }
    }
    Some(compose(mantissa, sticky, exp2))
}

/// `mantissa × 2^exp2` (plus a nonzero tail below the mantissa when
/// `sticky`), rounded to the nearest `f64`, ties to even.
fn compose(mantissa: u64, sticky: bool, exp2: i64) -> f64 {
    if mantissa == 0 {
        return 0.0;
    }
    let lz = mantissa.leading_zeros();
    let m = u128::from(mantissa << lz);
    // The value is m / 2^63 × 2^e, with m in [2^63, 2^64).
    let e = exp2 - i64::from(lz) + 63;
    if e > 1023 {
        return f64::INFINITY;
    }
    // Normal numbers keep 53 bits; below 2^-1022 the grid is 2^-1074.
    let normal = e >= -1022;
    let shift = if normal { 11 } else { -1011 - e };
    if shift > 120 {
        return 0.0;
    }
    let shift = shift as u32;
    let mut kept = m >> shift;
    let rem = m & ((1u128 << shift) - 1);
    let half = 1u128 << (shift - 1);
    if rem > half || (rem == half && (sticky || kept & 1 == 1)) {
        kept += 1;
    }
    let bits = if normal {
        let (mut kept, mut e) = (kept as u64, e);
        if kept == 1 << 53 {
            kept >>= 1;
            e += 1;
        }
        if e > 1023 {
            return f64::INFINITY;
        }
        ((e + 1023) as u64) << 52 | (kept & ((1 << 52) - 1))
    } else {
        // A subnormal count of 2^-1074 units; 2^52 units is the smallest
        // normal, whose bit pattern is the same number.
        kept as u64
    };
    f64::from_bits(bits)
}
