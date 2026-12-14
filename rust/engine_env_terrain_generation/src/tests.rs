use super::*;
use std::sync::Mutex;

/// The parameters are global, so tests that set them run one at a time.
static LOCK: Mutex<()> = Mutex::new(());

fn heightmap(w: i32, h: i32, ox: f32, oy: f32) -> Vec<f32> {
    let mut out = vec![f32::from_bits(0xDEAD_BEEF); (w.max(0) * h.max(0)) as usize];
    unsafe { terrain_generate_heightmap(out.as_mut_ptr(), w, h, ox, oy) };
    out
}

#[test]
fn noise_is_zero_on_lattice_origin() {
    assert_eq!(
        simplex_noise2(12345.0, 0.0, 0.0).to_bits(),
        0.0f64.to_bits()
    );
}

#[test]
fn noise_stays_in_range() {
    for k in 0..2000 {
        let x = f64::from(k) * 0.173 - 150.0;
        let y = f64::from(k) * -0.291 + 77.0;
        let n = simplex_noise2(f64::from(k % 300), x, y);
        assert!(n.is_finite() && n.abs() <= 1.0, "{n} at {x},{y}");
    }
}

#[test]
fn fast_floor_matches_floor_in_range() {
    for v in [-2.5, -2.0, -0.1, 0.0, 0.1, 1.0, 1.9, 1e9, -1e9] {
        assert_eq!(f64::from(fast_floor(v)), v.floor());
    }
    // Saturating where C is undefined.
    assert_eq!(fast_floor(f64::NAN), 0);
    assert_eq!(fast_floor(1e300), i32::MAX);
    assert_eq!(fast_floor(-1e300), i32::MIN.wrapping_sub(1));
}

#[test]
fn seed_offset_saturates_for_huge_seeds() {
    // (float)4000000000u is far past INT_MAX: offset 255 here (aarch64 too),
    // C on x86-64 would use 0.
    let big = simplex_noise2(f64::from(4_000_000_000u32 as f32), 3.3, 7.7);
    let as255 = simplex_noise2(255.0, 3.3, 7.7);
    assert_eq!(big.to_bits(), as255.to_bits());
}

#[test]
fn generate_heightmap_basic() {
    let _g = LOCK.lock().unwrap();
    terrain_set_params(12345, 0.01);

    unsafe { terrain_generate_heightmap(std::ptr::null_mut(), 4, 4, 0.0, 0.0) };

    let empty = heightmap(0, 5, 0.0, 0.0);
    assert!(empty.is_empty());
    let mut one = [7.0f32];
    unsafe { terrain_generate_heightmap(one.as_mut_ptr(), -3, 1, 0.0, 0.0) };
    assert_eq!(one[0], 7.0);

    let a = heightmap(16, 9, 10.0, -20.0);
    assert!(a.iter().all(|h| h.is_finite() && h.abs() <= 1.0));
    // Origin sample is (0,0) noise at every octave, so exactly 0.
    let origin = heightmap(1, 1, 0.0, 0.0);
    assert_eq!(origin[0].to_bits(), 0.0f32.to_bits());

    // Deterministic, and a window is a sub-rectangle of a bigger one.
    let b = heightmap(16, 9, 10.0, -20.0);
    assert_eq!(a, b);
    let c = heightmap(4, 3, 13.0, -18.0);
    for y in 0..3 {
        for x in 0..4 {
            assert_eq!(c[y * 4 + x].to_bits(), a[(y + 2) * 16 + x + 3].to_bits());
        }
    }

    terrain_set_params(7, 0.05);
    let d = heightmap(16, 9, 10.0, -20.0);
    assert_ne!(a, d);
    terrain_set_params(12345, 0.01);
}
