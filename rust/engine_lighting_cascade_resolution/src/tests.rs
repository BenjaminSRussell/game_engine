//! The cases of `tests/cascade_resolution_test.c`, plus the C quirks.

use super::*;

#[test]
fn resolution_matches_the_c_test() {
    let cases: [(f32, f32, u32); 13] = [
        (128.0, 0.0, 1024),
        (4096.0, -3.0, 1024),
        (0.0, 4.0, 256),
        (10.0, 1.0, 256),
        (256.0, 1.0, 256),
        (257.0, 1.0, 512),
        (300.2, 1.0, 512),
        (100.0, 1.5, 256),
        (4096.0, 1.0, 4096),
        (4097.0, 1.0, 8192),
        (8192.0, 1.0, 8192),
        (8193.0, 1.0, 8192),
        (100_000.0, 2.0, 8192),
    ];
    for (size, density, want) in cases {
        assert_eq!(
            cascade_calculate_resolution(size, density),
            want,
            "{size} x {density}"
        );
    }
    let res = cascade_calculate_resolution(180.0, 3.0);
    assert!(res.is_power_of_two() && (256..=8192).contains(&res));
    assert!(cascade_calculate_texel_density(res, 180.0) + 0.001 >= 3.0);
    assert_eq!(cascade_calculate_resolution(100_000.0, 4.0), 8192);
}

#[test]
fn next_power_of_two_wraps_like_c() {
    assert_eq!(next_power_of_two(0), 0);
    assert_eq!(next_power_of_two(1), 1);
    assert_eq!(next_power_of_two(3), 4);
    assert_eq!(next_power_of_two(1 << 31), 1 << 31);
    assert_eq!(next_power_of_two((1 << 31) + 1), 0);
    assert_eq!(next_power_of_two(u32::MAX), 0);
}

#[test]
fn huge_requests_wrap_to_the_minimum() {
    // 3e9 pixels fits uint32_t, but next_power_of_two wraps it to 0.
    assert_eq!(cascade_calculate_resolution(3.0e9, 1.0), 256);
    // NaN, infinities and negatives all end at the minimum.
    assert_eq!(cascade_calculate_resolution(f32::NAN, 1.0), 256);
    assert_eq!(cascade_calculate_resolution(f32::INFINITY, 1.0), 256);
    assert_eq!(cascade_calculate_resolution(-5.0, 1.0), 256);
    // A NaN density is not <= 0, so it computes too.
    assert_eq!(cascade_calculate_resolution(1.0, f32::NAN), 256);
}

#[test]
fn float_to_u32_follows_the_target() {
    assert_eq!(float_to_u32(-0.5), 0);
    assert_eq!(float_to_u32(4_294_967_040.0), 4_294_967_040);
    #[cfg(not(target_arch = "aarch64"))]
    {
        assert_eq!(float_to_u32(-5.0), 0xFFFF_FFFB);
        // 5e9 is exact in f32; its low 32 bits are 705_032_704.
        assert_eq!(float_to_u32(5.0e9), 705_032_704);
        assert_eq!(float_to_u32(f32::NAN), 0);
        assert_eq!(float_to_u32(f32::INFINITY), 0);
        assert_eq!(cascade_calculate_resolution(5.0e9, 1.0), 8192);
    }
    #[cfg(target_arch = "aarch64")]
    {
        assert_eq!(float_to_u32(-5.0), 0);
        assert_eq!(float_to_u32(5.0e9), u32::MAX);
        assert_eq!(cascade_calculate_resolution(5.0e9, 1.0), 256);
    }
}

#[test]
fn texel_density_matches_the_c_test() {
    assert_eq!(cascade_calculate_texel_density(2048, 0.0).to_bits(), 0);
    assert_eq!(cascade_calculate_texel_density(2048, 0.001).to_bits(), 0);
    assert_eq!(cascade_calculate_texel_density(512, -8.0).to_bits(), 0);
    assert_eq!(cascade_calculate_texel_density(1024, 64.0), 16.0);
    assert_eq!(cascade_calculate_texel_density(512, 0.0011), 512.0 / 0.0011);
    assert!(cascade_calculate_texel_density(512, f32::NAN).is_nan());
}

fn uniform(preset: CascadeQualityPreset, count: u32, want: u32) {
    let mut values = [0xA5A5_A5A5_u32; 8];
    // SAFETY: values has room for 8 >= count entries.
    unsafe { cascade_apply_quality_preset(preset, values.as_mut_ptr(), count) };
    for (i, v) in values.iter().enumerate() {
        let expect = if i < count as usize {
            want
        } else {
            0xA5A5_A5A5
        };
        assert_eq!(*v, expect, "preset {preset} slot {i}");
    }
}

#[test]
fn quality_presets_match_the_c_test() {
    // SAFETY: NULL is checked before any write.
    unsafe { cascade_apply_quality_preset(CASCADE_QUALITY_HIGH, core::ptr::null_mut(), 4) };
    let mut sentinel = 0x1111_1111_u32;
    // SAFETY: a zero count writes nothing.
    unsafe { cascade_apply_quality_preset(CASCADE_QUALITY_ULTRA, &mut sentinel, 0) };
    assert_eq!(sentinel, 0x1111_1111);
    uniform(CASCADE_QUALITY_LOW, 3, 512);
    uniform(CASCADE_QUALITY_MEDIUM, 1, 1024);
    uniform(CASCADE_QUALITY_HIGH, 4, 2048);
    uniform(CASCADE_QUALITY_ULTRA, 5, 4096);
    uniform(99, 2, 1024);
    uniform(-1, 8, 1024);
}
