//! The easing curves from `ui_animation.c`, in the C operation order. Integer
//! literals in the C expressions are converted to `float` there, so every
//! operation below is an `f32` operation; only the elastic constants start
//! from the double `M_PI` and are rounded to `f32` once, as C does.

use crate::c::{powf, sinf};

/// `(2 * M_PI) / 3`, computed in double and stored in a `float`.
const C4: f32 = ((2.0 * core::f64::consts::PI) / 3.0) as f32;
/// `(2 * M_PI) / 4.5f`, computed in double and stored in a `float`.
const C5: f32 = ((2.0 * core::f64::consts::PI) / 4.5) as f32;

/// `powf(2, x)` through the C library. The call goes through an opaque
/// function pointer: LLVM otherwise recognises the `powf` libcall and
/// rewrites `powf(2, x)` as `exp2f(x)`, which rounds differently from the
/// C build (GCC keeps the `powf` call unless `-funsafe-math-optimizations`).
fn pow2(x: f32) -> f32 {
    let f: unsafe extern "C" fn(f32, f32) -> f32 = core::hint::black_box(powf);
    // SAFETY: plain libm call.
    unsafe { f(2.0, x) }
}

/// `sinf(x)` through the C library, opaque for the same reason as [`pow2`].
fn sin(x: f32) -> f32 {
    let f: unsafe extern "C" fn(f32) -> f32 = core::hint::black_box(sinf);
    // SAFETY: plain libm call.
    unsafe { f(x) }
}

fn in_quad(t: f32) -> f32 {
    t * t
}

fn out_quad(t: f32) -> f32 {
    t * (2.0 - t)
}

fn in_out_quad(t: f32) -> f32 {
    if t < 0.5 {
        2.0 * t * t
    } else {
        -1.0 + (4.0 - 2.0 * t) * t
    }
}

fn in_cubic(t: f32) -> f32 {
    t * t * t
}

fn out_cubic(t: f32) -> f32 {
    let f = t - 1.0;
    f * f * f + 1.0
}

fn in_out_cubic(t: f32) -> f32 {
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        (t - 1.0) * (2.0 * t - 2.0) * (2.0 * t - 2.0) + 1.0
    }
}

fn in_elastic(t: f32) -> f32 {
    if t == 0.0 {
        0.0
    } else if t == 1.0 {
        1.0
    } else {
        -pow2(10.0 * t - 10.0) * sin((t * 10.0 - 10.75) * C4)
    }
}

fn out_elastic(t: f32) -> f32 {
    if t == 0.0 {
        0.0
    } else if t == 1.0 {
        1.0
    } else {
        pow2(-10.0 * t) * sin((t * 10.0 - 0.75) * C4) + 1.0
    }
}

fn in_out_elastic(t: f32) -> f32 {
    if t == 0.0 {
        0.0
    } else if t == 1.0 {
        1.0
    } else if t < 0.5 {
        -(pow2(20.0 * t - 10.0) * sin((20.0 * t - 11.125) * C5)) / 2.0
    } else {
        (pow2(-20.0 * t + 10.0) * sin((20.0 * t - 11.125) * C5)) / 2.0 + 1.0
    }
}

fn out_bounce(mut t: f32) -> f32 {
    let n1: f32 = 7.5625;
    let d1: f32 = 2.75;
    if t < 1.0 / d1 {
        n1 * t * t
    } else if t < 2.0 / d1 {
        t -= 1.5 / d1;
        n1 * t * t + 0.75
    } else if t < 2.5 / d1 {
        t -= 2.25 / d1;
        n1 * t * t + 0.9375
    } else {
        t -= 2.625 / d1;
        n1 * t * t + 0.984375
    }
}

fn in_bounce(t: f32) -> f32 {
    1.0 - out_bounce(1.0 - t)
}

fn in_out_bounce(t: f32) -> f32 {
    if t < 0.5 {
        (1.0 - out_bounce(1.0 - 2.0 * t)) / 2.0
    } else {
        (1.0 + out_bounce(2.0 * t - 1.0)) / 2.0
    }
}

/// `cubic_bezier_component`.
fn cubic_bezier_component(t: f32, p0: f32, p1: f32, p2: f32, p3: f32) -> f32 {
    let u = 1.0 - t;
    u * u * u * p0 + 3.0 * u * u * t * p1 + 3.0 * u * t * t * p2 + t * t * t * p3
}

/// `solve_cubic_bezier_x`: eight clamped Newton steps.
fn solve_cubic_bezier_x(x: f32, x1: f32, x2: f32) -> f32 {
    let mut t = x;
    for _ in 0..8 {
        let x_est = cubic_bezier_component(t, 0.0, x1, x2, 1.0);
        let slope = (3.0 * (1.0 - t) * (1.0 - t) * x1)
            + (6.0 * (1.0 - t) * t * (x2 - x1))
            + (3.0 * t * t * (1.0 - x2));
        if slope.abs() < 1e-6 {
            break;
        }
        t -= (x_est - x) / slope;
        // Same as C's two `if`s: -0.0 and NaN pass through unchanged.
        t = t.clamp(0.0, 1.0);
    }
    t
}

/// `evaluate_cubic_bezier`.
pub(crate) fn evaluate_cubic_bezier(time: f32, x1: f32, y1: f32, x2: f32, y2: f32) -> f32 {
    let t = solve_cubic_bezier_x(time, x1, x2);
    cubic_bezier_component(t, 0.0, y1, y2, 1.0)
}

/// `apply_easing` for every type except `UI_EASE_CUSTOM_BEZIER`; unknown
/// types return `t`.
pub(crate) fn ease(t: f32, kind: u32) -> f32 {
    match kind {
        1 => in_quad(t),
        2 => out_quad(t),
        3 => in_out_quad(t),
        4 => in_cubic(t),
        5 => out_cubic(t),
        6 => in_out_cubic(t),
        7 => in_elastic(t),
        8 => out_elastic(t),
        9 => in_out_elastic(t),
        10 => in_bounce(t),
        11 => out_bounce(t),
        12 => in_out_bounce(t),
        _ => t,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoints() {
        for kind in 0..13 {
            assert!(ease(0.0, kind).abs() < 1e-6, "kind {kind} at 0");
            assert!((ease(1.0, kind) - 1.0).abs() < 1e-6, "kind {kind} at 1");
        }
        assert_eq!(ease(0.3, 99), 0.3);
    }

    #[test]
    fn known_values() {
        assert_eq!(ease(0.5, 1), 0.25);
        assert_eq!(ease(0.5, 2), 0.75);
        assert_eq!(ease(0.25, 3), 0.125);
        assert_eq!(ease(0.5, 4), 0.125);
        assert_eq!(ease(0.5, 5), 0.875);
        assert_eq!(
            ease(0.5, 11),
            7.5625 * (0.5 - 1.5 / 2.75) * (0.5 - 1.5 / 2.75) + 0.75
        );
        assert!(ease(f32::NAN, 7).is_nan());
    }

    #[test]
    fn bezier_linear_and_ease() {
        // A straight bezier is the identity curve.
        for i in 0..=10 {
            let x = i as f32 / 10.0;
            assert!((evaluate_cubic_bezier(x, 0.25, 0.25, 0.75, 0.75) - x).abs() < 1e-5);
        }
        // CSS `ease` is above the diagonal in the middle.
        assert!(evaluate_cubic_bezier(0.5, 0.25, 0.1, 0.25, 1.0) > 0.7);
    }
}
