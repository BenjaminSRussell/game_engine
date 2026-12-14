use std::ffi::{CStr, c_char};
use std::mem::{offset_of, size_of};
use std::ptr;

use crate::clock::*;
use crate::time_system::*;
use crate::timestamp::*;

fn zeroed() -> TimeSystem {
    // SAFETY: every field of TimeSystem is valid as all-zero bytes.
    unsafe { std::mem::zeroed() }
}

fn fresh(fixed: f32, now: f64) -> TimeSystem {
    let mut t = zeroed();
    init_at(&mut t, fixed, now);
    t
}

#[test]
fn layout_matches_the_c_struct() {
    assert_eq!(offset_of!(TimeSystem, delta_time), 24);
    assert_eq!(offset_of!(TimeSystem, paused), 36);
    assert_eq!(offset_of!(TimeSystem, accumulator), 40);
    assert_eq!(offset_of!(TimeSystem, frame_count), 64);
    assert_eq!(offset_of!(TimeSystem, slow_motion_factor), 72);
    assert_eq!(offset_of!(TimeSystem, slow_motion_active), 76);
    assert_eq!(offset_of!(TimeSystem, interpolation_factor), 80);
    assert_eq!(size_of::<TimeSystem>(), 88);
    assert_eq!(size_of::<DateTime>(), 28);
}

#[test]
fn init_sets_the_documented_defaults() {
    let t = fresh(1.0 / 60.0, 12.5);
    assert_eq!(t.start_time, 12.5);
    assert_eq!(t.current_time, 12.5);
    assert_eq!(t.last_frame_time, 12.5);
    assert_eq!(t.fixed_delta_time, 1.0 / 60.0);
    assert_eq!(t.fixed_step, 1.0 / 60.0);
    assert_eq!(t.time_scale, 1.0);
    assert_eq!(t.fps, 60.0);
    assert_eq!(t.min_frame_time_ms, 1000.0);
    assert_eq!(t.max_frame_time_ms, 0.0);
    assert_eq!(t.frame_count, 0);
    assert_eq!(t.slow_motion_factor, 0.0);
    assert!(!t.paused && !t.slow_motion_active);
}

#[test]
fn update_computes_delta_accumulator_and_stats() {
    let mut t = fresh(0.1, 100.0);
    update_at(&mut t, 100.05);
    let delta = (100.05f64 - 100.0) as f32;
    assert_eq!(t.delta_time, delta);
    assert_eq!(t.accumulator, delta);
    assert_eq!(t.interpolation_factor, delta / 0.1);
    assert_eq!(t.frame_count, 1);
    assert_eq!(t.frame_time_ms, delta * 1000.0);
    assert_eq!(t.fps, 60.0 * (1.0 - 0.1f32) + (1.0 / delta) * 0.1);
    assert_eq!(t.min_frame_time_ms, delta * 1000.0);
    assert_eq!(t.max_frame_time_ms, delta * 1000.0);
    update_at(&mut t, 100.15);
    assert_eq!(t.interpolation_factor, 1.0);
    assert_eq!(t.frame_count, 2);
}

#[test]
fn update_clamps_long_frames_and_keeps_backward_jumps() {
    let mut t = fresh(1.0 / 60.0, 0.0);
    update_at(&mut t, 10.0);
    assert_eq!(t.delta_time, 0.25);
    update_at(&mut t, 9.0);
    assert_eq!(t.delta_time, -1.0);
    assert_eq!(t.min_frame_time_ms, -1000.0);
    // A zero frame divides by zero: instant FPS is infinite.
    update_at(&mut t, 9.0);
    assert_eq!(t.delta_time, 0.0);
    assert!(t.fps.is_infinite());
}

#[test]
fn time_scale_and_slow_motion_apply_in_c_order() {
    let mut t = fresh(1.0, 0.0);
    unsafe { time_system_set_time_scale(&raw mut t, 2.0) };
    unsafe { time_system_set_slow_motion(&raw mut t, 0.5, true) };
    update_at(&mut t, 0.1);
    let scaled = 0.1f32 * 2.0;
    // The stats see the scaled delta; slow motion applies afterwards.
    assert_eq!(t.frame_time_ms, scaled * 1000.0);
    assert_eq!(t.accumulator, scaled);
    assert_eq!(t.delta_time, scaled * 0.5);
}

#[test]
fn time_scale_clamps_and_passes_nan() {
    let mut t = fresh(1.0, 0.0);
    for (scale, want) in [(-1.0f32, 0.0f32), (11.0, 10.0), (3.5, 3.5), (-0.0, -0.0)] {
        unsafe { time_system_set_time_scale(&raw mut t, scale) };
        assert_eq!(t.time_scale.to_bits(), want.to_bits());
    }
    unsafe { time_system_set_time_scale(&raw mut t, f32::NAN) };
    assert!(t.time_scale.is_nan());
}

#[test]
fn pause_blocks_updates_and_resume_spans_the_gap() {
    let mut t = zeroed();
    unsafe { time_system_init(&raw mut t, 1.0 / 60.0) };
    unsafe { time_system_pause(&raw mut t) };
    assert!(unsafe { time_system_is_paused(&raw const t) });
    let before = t;
    unsafe { time_system_update(&raw mut t) };
    assert_eq!(t.frame_count, before.frame_count);
    assert_eq!(t.current_time, before.current_time);
    unsafe { time_system_resume(&raw mut t) };
    assert!(!unsafe { time_system_is_paused(&raw const t) });
}

#[test]
fn null_pointers_are_ignored() {
    unsafe {
        time_system_init(ptr::null_mut(), 1.0);
        time_system_shutdown(ptr::null_mut());
        time_system_update(ptr::null_mut());
        time_system_pause(ptr::null_mut());
        time_system_resume(ptr::null_mut());
        time_system_set_time_scale(ptr::null_mut(), 2.0);
        time_system_set_slow_motion(ptr::null_mut(), 2.0, true);
        assert_eq!(time_system_get_delta_time(ptr::null()), 0.0);
        assert_eq!(time_system_get_fixed_delta_time(ptr::null()), 0.0);
        assert_eq!(time_system_get_time(ptr::null()), 0.0);
        assert_eq!(time_system_get_total_time(ptr::null()), 0.0);
        assert_eq!(time_system_get_fps(ptr::null()), 0.0);
        assert_eq!(time_system_get_interpolation_factor(ptr::null()), 0.0);
        assert!(!time_system_is_paused(ptr::null()));
    }
}

#[test]
fn getters_read_the_fields() {
    let mut t = fresh(0.02, 5.0);
    update_at(&mut t, 5.01);
    unsafe {
        assert_eq!(time_system_get_delta_time(&raw const t), t.delta_time);
        assert_eq!(time_system_get_fixed_delta_time(&raw const t), 0.02);
        assert_eq!(time_system_get_time(&raw const t), 5.01);
        assert_eq!(time_system_get_total_time(&raw const t), 5.01 - 5.0);
        assert_eq!(time_system_get_fps(&raw const t), t.fps);
        assert_eq!(
            time_system_get_interpolation_factor(&raw const t),
            t.interpolation_factor
        );
    }
}

#[test]
fn real_clock_moves_forward() {
    let a = time_get_high_res_time();
    let n = get_time_nanos();
    let b = time_get_high_res_time();
    assert!(b >= a);
    assert!(get_time_nanos() >= n);
    assert!(time_get_elapsed_seconds(a) >= 0.0);
    assert!(time_get_current_ms() >= (a * 1000.0) as u64);
}

#[test]
fn nanos_to_ms_rounds_through_f32() {
    assert_eq!(nanos_to_ms(0), 0.0);
    assert_eq!(nanos_to_ms(1_500_000), 1.5);
    assert_eq!(nanos_to_ms(u64::MAX), u64::MAX as f32 / 1_000_000.0);
    assert_eq!(nanos_to_ms(16_666_667), 16_666_667f32 / 1_000_000.0);
}

fn format(ts: &DateTime, size: u32) -> (bool, Vec<u8>) {
    let mut buf = [b'#' as c_char; 48];
    let ret = unsafe { time_format_timestamp(ts, buf.as_mut_ptr(), size) };
    let bytes = buf.iter().map(|&c| c as u8).collect();
    (ret == buf.as_ptr(), bytes)
}

#[test]
fn format_matches_snprintf() {
    let ts = DateTime {
        year: 2026,
        month: 12,
        day: 4,
        hour: 7,
        minute: 5,
        second: 9,
        millisecond: 42,
    };
    let (ok, buf) = format(&ts, 48);
    assert!(ok);
    let text = CStr::from_bytes_until_nul(&buf).unwrap();
    assert_eq!(text.to_bytes(), b"2026-12-04 07:05:09.042");

    let odd = DateTime {
        year: -5,
        month: 123,
        day: -1,
        hour: i32::MIN,
        minute: 0,
        second: 60,
        millisecond: 1000,
    };
    assert_eq!(format_date_time(&odd), "-005-123--1 -2147483648:00:60.1000");
}

#[test]
fn format_truncates_like_snprintf() {
    let ts = DateTime {
        year: 2026,
        month: 1,
        day: 2,
        hour: 3,
        minute: 4,
        second: 5,
        millisecond: 6,
    };
    let (ok, buf) = format(&ts, 5);
    assert!(ok);
    assert_eq!(&buf[..6], b"2026\0#");
    let (ok, buf) = format(&ts, 1);
    assert!(ok);
    assert_eq!(&buf[..2], b"\0#");
    let (ok, buf) = format(&ts, 0);
    assert!(!ok);
    assert_eq!(buf[0], b'#');
    let mut b = [0 as c_char; 4];
    assert!(unsafe { time_format_timestamp(ptr::null(), b.as_mut_ptr(), 4) }.is_null());
    assert!(unsafe { time_format_timestamp(&ts, ptr::null_mut(), 4) }.is_null());
}

#[test]
fn timestamp_fields_are_in_range() {
    let ts = time_get_timestamp();
    assert!(ts.year >= 2000);
    assert!((1..=12).contains(&ts.month));
    assert!((1..=31).contains(&ts.day));
    assert!((0..=23).contains(&ts.hour));
    assert!((0..=999).contains(&ts.millisecond));
}

/// Inputs on both sides of every branch of the x86_64 cast, with what GCC's
/// code returns for them (values from the CI mismatches included).
const GCC_X86_64_CASTS: &[(f64, u64)] = &[
    (0.0, 0),
    (-0.0, 0),
    (1.9, 1),
    (-0.5, 0),
    (-1.5, 0xffff_ffff_ffff_ffff),
    (-1129.7, 0xffff_ffff_ffff_fb97),
    (-9_223_372_036_854_775_808.0, 0x8000_0000_0000_0000),
    (-1e19, 0x8000_0000_0000_0000),
    (f64::NEG_INFINITY, 0x8000_0000_0000_0000),
    (f64::NAN, 0x8000_0000_0000_0000),
    (9_223_372_036_854_774_784.0, 0x7fff_ffff_ffff_fc00),
    (9_223_372_036_854_775_808.0, 0x8000_0000_0000_0000),
    (9_223_372_036_854_777_856.0, 0x8000_0000_0000_0800),
    (18_446_744_073_709_549_568.0, 0xffff_ffff_ffff_f800),
    (18_446_744_073_709_551_616.0, 0),
    (1e20, 0),
    (f64::INFINITY, 0),
];

#[test]
fn gcc_x86_64_cast_matches_the_disassembled_sequence() {
    for &(x, want) in GCC_X86_64_CASTS {
        assert_eq!(gcc_x86_64_f64_to_u64(x), want, "x = {x:e}");
    }
}

#[test]
fn c_cast_follows_the_target() {
    for &(x, gcc) in GCC_X86_64_CASTS {
        let want = if cfg!(target_arch = "x86_64") {
            gcc
        } else {
            x as u64 // aarch64 fcvtzu saturates, NaN to 0
        };
        assert_eq!(c_f64_to_u64(x), want, "x = {x:e}");
    }
}

/// On an x86_64 host, checks the emulation against the real `cvttsd2si`
/// instruction in GCC's branch structure, over random bit patterns.
#[cfg(target_arch = "x86_64")]
#[test]
fn gcc_x86_64_cast_matches_the_hardware() {
    use std::arch::x86_64::{_mm_cvttsd_si64, _mm_set_sd};
    #[allow(unused_unsafe, reason = "the intrinsic is safe on newer toolchains")]
    fn hardware(x: f64) -> u64 {
        const TWO_63: f64 = 9_223_372_036_854_775_808.0;
        // SAFETY: SSE2 is part of the x86_64 baseline.
        let cvt = |v: f64| unsafe { _mm_cvttsd_si64(_mm_set_sd(v)) } as u64;
        if x >= TWO_63 {
            cvt(x - TWO_63) ^ (1 << 63)
        } else {
            cvt(x)
        }
    }
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    for i in 0..200_000u32 {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        // Half raw bit patterns, half magnitudes near the i64/u64 limits.
        let x = if i % 2 == 0 {
            f64::from_bits(state)
        } else {
            let sign = if state & 1 == 0 { 1.0 } else { -1.0 };
            sign * (state >> 1) as f64 * f64::from(1u32 << (state % 3))
        };
        assert_eq!(gcc_x86_64_f64_to_u64(x), hardware(x), "x = {x:e}");
    }
    for &(x, _) in GCC_X86_64_CASTS {
        assert_eq!(gcc_x86_64_f64_to_u64(x), hardware(x), "x = {x:e}");
    }
}

/// Negative x86 default NaN, as an invalid SSE operation produces it.
const NEG_NAN: u32 = 0xffc0_0000;
/// The C `NAN` constant.
const POS_NAN: u32 = 0x7fc0_0000;

#[test]
fn fps_add_keeps_the_first_operand_nan() {
    let neg = f32::from_bits(NEG_NAN);
    let pos = f32::from_bits(POS_NAN);
    assert_eq!(add_first_operand_nan(1.5, 2.25), 3.75);
    assert_eq!(add_first_operand_nan(pos, 1.0).to_bits(), POS_NAN);
    assert_eq!(add_first_operand_nan(1.0, neg).to_bits(), NEG_NAN);
    if cfg!(target_arch = "x86_64") {
        assert_eq!(add_first_operand_nan(neg, pos).to_bits(), NEG_NAN);
        assert_eq!(add_first_operand_nan(pos, neg).to_bits(), POS_NAN);
    } else {
        assert!(add_first_operand_nan(neg, pos).is_nan());
    }
}

/// The CI case: `fps` holds a hardware NaN and the time scale is the C
/// `NAN`, so both terms of the smoothing are NaN. The `fps` term wins.
#[test]
fn nan_fps_survives_a_nan_frame_like_the_c_reference() {
    // Make the NaN by a real invalid operation at run time.
    let inf = std::hint::black_box(f32::INFINITY);
    let hardware_nan = inf - inf;
    let mut t = fresh(0.1, 100.0);
    t.fps = hardware_nan;
    t.time_scale = f32::from_bits(POS_NAN);
    update_at(&mut t, 100.05);
    assert_eq!(t.delta_time.to_bits(), POS_NAN);
    assert_eq!(t.fps.to_bits(), hardware_nan.to_bits());
    if cfg!(target_arch = "x86_64") {
        assert_eq!(t.fps.to_bits(), NEG_NAN);
    }
}
