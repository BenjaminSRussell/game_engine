//! The two `sscanf` conversions the C file's results depend on, `%63s` and
//! `%f`, as glibc (2.39 and later) implements them in the C locale.
//!
//! glibc's `%f` collects the longest run of characters that can start a
//! number (sign, `nan` with an optional `(n-char-sequence)`, `inf` /
//! `infinity`, decimal or `0x` hex digits, one point, an exponent marker and
//! its sign and digits), then converts that run with `strtof`. It can push
//! back only one character, so a run it has started but cannot finish is a
//! matching failure and nothing is assigned: `"1e"`, `"1e+"`, `"100ergs"`,
//! `"0x"`, `"0x."`, `"0x1p"`, `"infinite"` and `"nan("` all fail, where
//! `strtof` alone would read a prefix. `"nan(1)"` carries its sequence into
//! the NaN payload, as glibc's `strtof` does.

/// `isspace` in the C locale. Bytes 0x80 and up are never space.
pub(crate) fn is_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

/// `%<max>s`: skips whitespace, then reads up to `max` non-space bytes.
/// Returns the token and the position after it, or `None` at the end of the
/// input (sscanf's input failure).
pub(crate) fn scan_token(s: &[u8], mut pos: usize, max: usize) -> Option<(&[u8], usize)> {
    while pos < s.len() && is_space(s[pos]) {
        pos += 1;
    }
    if pos >= s.len() {
        return None;
    }
    let start = pos;
    while pos < s.len() && !is_space(s[pos]) && pos - start < max {
        pos += 1;
    }
    Some((&s[start..pos], pos))
}

/// `%f` starting at `pos` (after leading whitespace). `None` when the
/// conversion fails.
pub(crate) fn scan_float(s: &[u8], mut pos: usize) -> Option<f32> {
    while pos < s.len() && is_space(s[pos]) {
        pos += 1;
    }
    // `inchar()`: the next byte, or None at the end of the string.
    let mut next = || {
        let c = s.get(pos).copied();
        pos += 1;
        c
    };
    let mut c = next()?;
    let mut negative = false;
    if c == b'-' || c == b'+' {
        negative = c == b'-';
        c = next()?;
    }
    let signed = |v: f32| if negative { -v } else { v };

    // "nan" and "inf" / "infinity", case-insensitively. glibc requires the
    // whole word once it has started it; after "inf" an 'i' commits it to
    // "infinity".
    match c.to_ascii_lowercase() {
        b'n' => {
            if !expect_word(b"an", &mut next) {
                return None;
            }
            // Optional "(n-char-sequence)": letters, digits and '_' up to a
            // closing ')'; anything else inside, or the end, fails.
            if next() != Some(b'(') {
                return Some(signed(f32::NAN));
            }
            let mut seq = Vec::new();
            loop {
                match next() {
                    Some(b')') => break,
                    Some(ch) if ch.is_ascii_alphanumeric() || ch == b'_' => seq.push(ch),
                    _ => return None,
                }
            }
            return Some(signed(nan_with_payload(&seq)));
        }
        b'i' => {
            if !expect_word(b"nf", &mut next) {
                return None;
            }
            if next().is_some_and(|c| c.eq_ignore_ascii_case(&b'i'))
                && !expect_word(b"nity", &mut next)
            {
                return None;
            }
            return Some(signed(f32::INFINITY));
        }
        _ => {}
    }

    let mut hex = false;
    let mut exp_char = b'e';
    let mut got_digit = false;
    let mut got_dot = false;
    let mut got_e = false;
    // The collected run, without the sign and the "0x".
    let mut buf: Vec<u8> = Vec::new();
    let mut cur = Some(c);
    if c == b'0' {
        cur = next();
        if cur.is_some_and(|x| x.eq_ignore_ascii_case(&b'x')) {
            hex = true;
            exp_char = b'p';
            cur = next();
        } else {
            buf.push(b'0');
            got_digit = true;
        }
    }
    while let Some(ch) = cur {
        if ch.is_ascii_digit() || (!got_e && hex && ch.is_ascii_hexdigit()) {
            buf.push(ch);
            got_digit = true;
        } else if got_e && buf.last() == Some(&exp_char) && (ch == b'-' || ch == b'+') {
            buf.push(ch);
        } else if got_digit && !got_e && ch.eq_ignore_ascii_case(&exp_char) {
            buf.push(exp_char);
            got_e = true;
            got_dot = true;
        } else if !got_dot && ch == b'.' {
            buf.push(ch);
            got_dot = true;
        } else {
            break;
        }
        cur = next();
    }
    // A run glibc started but could not finish is a matching failure: no
    // mantissa digit ("0x", "0x.", "."), or an exponent marker (and sign)
    // without exponent digits ("1e", "1e+", "0x1p").
    if !got_digit || (got_e && !buf.last().is_some_and(u8::is_ascii_digit)) {
        return None;
    }
    if hex {
        return Some(signed(hex_to_f32(&buf)));
    }
    decimal_to_f32(&buf).map(signed)
}

/// glibc's `strtof` of `nan(seq)`: the default quiet NaN, with the low 22
/// mantissa bits set from `seq` read as `strtoull(seq, &end, 0)` when that
/// reads all of it (decimal, `0` octal or `0x` hex; saturating on overflow).
fn nan_with_payload(seq: &[u8]) -> f32 {
    let (radix, digits) = match seq {
        [b'0', x, rest @ ..] if x.eq_ignore_ascii_case(&b'x') && !rest.is_empty() => (16, rest),
        [b'0', rest @ ..] if !rest.is_empty() => (8, rest),
        _ => (10, seq),
    };
    let mut mant: u64 = 0;
    for &d in digits {
        let Some(v) = char::from(d).to_digit(radix) else {
            // strtoull stops before the end: no payload.
            return f32::NAN;
        };
        mant = mant
            .checked_mul(u64::from(radix))
            .and_then(|m| m.checked_add(u64::from(v)))
            .unwrap_or(u64::MAX);
    }
    if seq.is_empty() {
        return f32::NAN;
    }
    f32::from_bits(f32::NAN.to_bits() | (mant as u32 & 0x3f_ffff))
}

/// Reads `word` (lowercase) case-insensitively; false at the first byte
/// that differs or at the end of the input.
fn expect_word(word: &[u8], next: &mut dyn FnMut() -> Option<u8>) -> bool {
    word.iter()
        .all(|&w| next().is_some_and(|c| c.eq_ignore_ascii_case(&w)))
}

/// Splits `digits[.digits][<exp_char>[sign]digits]` into the mantissa's
/// integer and fraction digits and the exponent (saturated), as `strtof`
/// reads it: an exponent marker without digits is not part of the number.
fn split_number(buf: &[u8], exp_char: u8) -> (&[u8], &[u8], i64) {
    let (mant, exp) = match buf.iter().position(|&b| b == exp_char) {
        Some(i) => (&buf[..i], &buf[i + 1..]),
        None => (buf, &[][..]),
    };
    let (int, frac) = match mant.iter().position(|&b| b == b'.') {
        Some(i) => (&mant[..i], &mant[i + 1..]),
        None => (mant, &[][..]),
    };
    let (eneg, edigits) = match exp.first() {
        Some(b'-') => (true, &exp[1..]),
        Some(b'+') => (false, &exp[1..]),
        _ => (false, exp),
    };
    let mut e: i64 = 0;
    for &d in edigits {
        e = (e * 10 + i64::from(d - b'0')).min(1_000_000_000);
    }
    (int, frac, if eneg { -e } else { e })
}

/// `strtof` of a decimal run. `None` when it has no mantissa digit (".").
fn decimal_to_f32(buf: &[u8]) -> Option<f32> {
    let (int, frac, exp) = split_number(buf, b'e');
    if int.is_empty() && frac.is_empty() {
        return None;
    }
    let mut text = String::with_capacity(int.len() + frac.len() + 16);
    text.push('0');
    text.extend(int.iter().map(|&b| char::from(b)));
    text.push('.');
    text.extend(frac.iter().map(|&b| char::from(b)));
    text.push('0');
    text.push_str(&format!("e{exp}"));
    // Rust's parse is correctly rounded (half to even), as glibc's strtof.
    text.parse::<f32>().ok()
}

/// `strtof` of a hex run (after "0x"), correctly rounded, half to even. A run
/// with no hex digit ("0x." or "0xp1") converts the leading "0": zero.
fn hex_to_f32(buf: &[u8]) -> f32 {
    let (int, frac, pexp) = split_number(buf, b'p');
    // Up to 16 significant hex digits in `m`; anything nonzero beyond them
    // is folded into `sticky`.
    let mut m: u64 = 0;
    let mut sticky = false;
    let mut exp: i64 = pexp;
    for (i, &d) in int.iter().chain(frac.iter()).enumerate() {
        let is_frac = i >= int.len();
        let v = u64::from(hex_value(d));
        if m >> 60 == 0 {
            m = m * 16 + v;
            if is_frac {
                exp -= 4;
            }
        } else {
            sticky |= v != 0;
            if !is_frac {
                exp += 4;
            }
        }
    }
    if m == 0 {
        return 0.0;
    }
    let lz = m.leading_zeros();
    m <<= lz;
    // Unbiased binary exponent of the leading bit.
    let e = exp - i64::from(lz) + 63;
    if e > 127 {
        return f32::INFINITY;
    }
    // Bits of `m` that fit: 24, fewer for subnormals.
    let keep = if e >= -126 { 24 } else { 24 + 126 + e };
    if keep < 0 {
        // Below half the smallest subnormal.
        return 0.0;
    }
    let shift = (64 - keep) as u32;
    let (q, rem) = if shift == 64 {
        (0, m)
    } else {
        (m >> shift, m & ((1u64 << shift) - 1))
    };
    let half = 1u64 << (shift - 1);
    let up = rem > half || (rem == half && (sticky || q & 1 == 1));
    let mut q = q + u64::from(up);
    if e >= -126 {
        let mut e = e;
        if q == 1 << 24 {
            q >>= 1;
            e += 1;
        }
        if e > 127 {
            return f32::INFINITY;
        }
        let biased = (e + 127) as u32;
        f32::from_bits((biased << 23) | (q as u32 & 0x7f_ffff))
    } else {
        // Subnormal: the bits are the mantissa; 1 << 23 is the smallest
        // normal, which the encoding gives for free.
        f32::from_bits(q as u32)
    }
}

/// Value of an ASCII hex digit.
fn hex_value(d: u8) -> u8 {
    match d {
        b'0'..=b'9' => d - b'0',
        b'a'..=b'f' => d - b'a' + 10,
        _ => d - b'A' + 10,
    }
}
