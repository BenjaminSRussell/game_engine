//! `printf("%g")` for a `float` promoted to `double`, as glibc prints it.

/// Significant digits of `%g` (the default precision, 6).
const PRECISION: usize = 6;

/// Digits after the point that hold the exact decimal value of any `f32`
/// (the smallest subnormal, 2^-149, has 105 significant digits).
const EXACT_DIGITS: usize = 120;

/// `%g` of `v`: six significant digits, round-half-even on the exact value,
/// `%e` style when the exponent is below -4 or at least 6, trailing zeros
/// and a trailing point removed, and a two-digit minimum exponent.
pub(crate) fn format_g(v: f32) -> String {
    let v = f64::from(v);
    let sign = if v.is_sign_negative() { "-" } else { "" };
    if v.is_nan() {
        return format!("{sign}nan");
    }
    if v.is_infinite() {
        return format!("{sign}inf");
    }
    if v == 0.0 {
        return format!("{sign}0");
    }
    let (digits, exp) = round_significant(v.abs(), PRECISION);
    let body = if !(-4..PRECISION as i32).contains(&exp) {
        let mut m = String::new();
        m.push(char::from(digits[0]));
        m.push('.');
        m.extend(digits[1..].iter().map(|&d| char::from(d)));
        let m = strip_zeros(m);
        let esign = if exp < 0 { '-' } else { '+' };
        format!("{m}e{esign}{:02}", exp.unsigned_abs())
    } else {
        let mut s = String::new();
        if exp >= 0 {
            let int_len = exp as usize + 1;
            s.extend(digits[..int_len].iter().map(|&d| char::from(d)));
            s.push('.');
            s.extend(digits[int_len..].iter().map(|&d| char::from(d)));
        } else {
            s.push_str("0.");
            for _ in 0..(-exp - 1) {
                s.push('0');
            }
            s.extend(digits.iter().map(|&d| char::from(d)));
        }
        strip_zeros(s)
    };
    format!("{sign}{body}")
}

/// Removes trailing zeros after the point, then the point itself.
fn strip_zeros(s: String) -> String {
    if !s.contains('.') {
        return s;
    }
    s.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// Rounds the positive, finite, nonzero `a` to `sig` significant decimal
/// digits, half to even on its exact value. Returns the ASCII digits and the
/// decimal exponent of the first one.
fn round_significant(a: f64, sig: usize) -> (Vec<u8>, i32) {
    // Rust prints the exact expansion when asked for enough digits.
    let s = format!("{a:.prec$e}", prec = EXACT_DIGITS);
    let (mant, exp) = s.split_once('e').expect("`{:e}` always has an exponent");
    let mut exp: i32 = exp.parse().expect("`{:e}` exponent is an integer");
    let all: Vec<u8> = mant.bytes().filter(u8::is_ascii_digit).collect();
    let mut digits = all[..sig].to_vec();
    let rest = &all[sig..];
    let round_up = match rest.first() {
        Some(b'6'..=b'9') => true,
        Some(b'5') => rest[1..].iter().any(|&d| d != b'0') || (digits[sig - 1] - b'0') % 2 == 1,
        _ => false,
    };
    if round_up {
        let mut i = sig;
        loop {
            if i == 0 {
                // Every digit was 9: 999.. rounds to 1000..
                digits.insert(0, b'1');
                digits.truncate(sig);
                exp += 1;
                break;
            }
            i -= 1;
            if digits[i] == b'9' {
                digits[i] = b'0';
            } else {
                digits[i] += 1;
                break;
            }
        }
    }
    (digits, exp)
}
