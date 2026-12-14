//! The fBm simplex heightmap generator from
//! `src/engine/environment/landscape/terrain/landscape/procedural/terrain_generation.c`,
//! ported to Rust. Both exports keep their C names and ABI:
//!
//! ```c
//! void terrain_set_params(uint32_t seed, float scale);
//! void terrain_generate_heightmap(float *out_heights, int width, int height,
//!                                 float ox, float oy);
//! ```
//!
//! (C declares neither in a header; `terrain_generation.h` next to the C file
//! describes a different, never-implemented `landscape_terrain_generation_*`
//! API.)
//!
//! The arithmetic follows the C code operation by operation, in the same
//! order and the same precision (`float` for the fBm loop, `double` inside
//! the noise), so results match C built with `-ffp-contract=off` bit for bit.
//! `sqrt` is IEEE correctly rounded on both sides, so the two noise constants
//! are identical.
//!
//! Deliberate differences from the C code (all where C has undefined
//! behaviour):
//! - `fast_floor` converts with Rust's saturating `as i32`. C's `(int)x` is
//!   undefined when `x` is NaN or outside the `int` range; x86-64 gives
//!   `INT_MIN` there, aarch64 saturates like Rust. The same applies to the
//!   seed: C computes `(int)(double)(float)seed & 255`, and seeds that round
//!   to 2^31 or more as a `float` (seed >= 2147483584) give offset 0 on
//!   x86-64 but 255 here and on aarch64. For noise coordinates the result only
//!   differs when `|x + s|` reaches 2^31, far outside any sensible terrain.
//! - Integer sums that C could overflow (`i + j`, the output index
//!   `y * width + x`) wrap instead of being undefined.
//!
//! The parameters are process-global, as in C (`g_terrain_params`); the C
//! version is not thread-safe, here `seed` and `scale` are atomics so
//! concurrent use is at least memory-safe.

#![allow(
    clippy::missing_safety_doc,
    reason = "every export mirrors a C function; the C code is the contract"
)]

use std::sync::atomic::{AtomicU32, Ordering};

#[cfg(test)]
mod tests;

/// `GRAD3` from C: the 12 gradient directions of 3D simplex noise (only the
/// x and y components are used in 2D).
const GRAD3: [[i32; 3]; 12] = [
    [1, 1, 0],
    [-1, 1, 0],
    [1, -1, 0],
    [-1, -1, 0],
    [1, 0, 1],
    [-1, 0, 1],
    [1, 0, -1],
    [-1, 0, -1],
    [0, 1, 1],
    [0, -1, 1],
    [0, 1, -1],
    [0, -1, -1],
];

/// The first half of C's `PERM` (Ken Perlin's permutation); C stores it twice
/// in a 512-entry table, [`perm`] indexes it modulo 256 instead.
const PERM_256: [u8; 256] = [
    151, 160, 137, 91, 90, 15, 131, 13, 201, 95, 96, 53, 194, 233, 7, 225, 140, 36, 103, 30, 69,
    142, 8, 99, 37, 240, 21, 10, 23, 190, 6, 148, 247, 120, 234, 75, 0, 26, 197, 62, 94, 252, 219,
    203, 117, 35, 11, 32, 57, 177, 33, 88, 237, 149, 56, 87, 174, 20, 125, 136, 171, 168, 68, 175,
    74, 165, 71, 134, 139, 48, 27, 166, 77, 146, 158, 231, 83, 111, 229, 122, 60, 211, 133, 230,
    220, 105, 92, 41, 55, 46, 245, 40, 244, 102, 143, 54, 65, 25, 63, 161, 1, 216, 80, 73, 209, 76,
    132, 187, 208, 89, 18, 169, 200, 196, 135, 130, 116, 188, 159, 86, 164, 100, 109, 198, 173,
    186, 3, 64, 52, 217, 226, 250, 124, 123, 5, 202, 38, 147, 118, 126, 255, 82, 85, 212, 207, 206,
    59, 227, 47, 16, 58, 17, 182, 189, 28, 42, 223, 183, 170, 213, 119, 248, 152, 2, 44, 154, 163,
    70, 221, 153, 101, 155, 167, 43, 172, 9, 129, 22, 39, 253, 19, 98, 108, 110, 79, 113, 224, 232,
    178, 185, 112, 104, 218, 246, 97, 228, 251, 34, 242, 193, 238, 210, 144, 12, 191, 179, 162,
    241, 81, 51, 145, 235, 249, 14, 239, 107, 49, 192, 214, 31, 181, 199, 106, 157, 184, 84, 204,
    176, 115, 121, 50, 45, 127, 4, 150, 254, 138, 236, 205, 93, 222, 114, 67, 29, 24, 72, 243, 141,
    128, 195, 78, 66, 215, 61, 156, 180,
];

/// `PERM[idx]` for `idx` in `0..512` (C's doubled table).
#[inline]
fn perm(idx: i32) -> i32 {
    // Every index C forms is in 0..=511 (at most 256 + 255), so `& 255`
    // reproduces the repeated second half exactly.
    i32::from(PERM_256[(idx & 255) as usize])
}

/// C's `fast_floor`: truncate, then step down for negative non-integers.
/// `as i32` saturates where C's `(int)` is undefined (see the crate docs).
#[inline]
fn fast_floor(x: f64) -> i32 {
    let xi = x as i32;
    if x < f64::from(xi) {
        xi.wrapping_sub(1)
    } else {
        xi
    }
}

/// C's `dot(g, x, y)`: `g[0] * x + g[1] * y` in `double`.
#[inline]
fn dot(g: &[i32; 3], x: f64, y: f64) -> f64 {
    f64::from(g[0]) * x + f64::from(g[1]) * y
}

/// C's `simplex_noise2`: 2D simplex noise in roughly `[-1, 1]`, with the
/// seed folded into the hash as `(int)curr_seed & 255`.
pub fn simplex_noise2(curr_seed: f64, x: f64, y: f64) -> f64 {
    let sqrt3 = 3.0f64.sqrt();
    let f2 = 0.5 * (sqrt3 - 1.0);
    let g2 = (3.0 - sqrt3) / 6.0;

    let s = (x + y) * f2;
    let i = fast_floor(x + s);
    let j = fast_floor(y + s);

    let t = f64::from(i.wrapping_add(j)) * g2;
    let x0_cell = f64::from(i) - t;
    let y0_cell = f64::from(j) - t;
    let x0 = x - x0_cell;
    let y0 = y - y0_cell;

    let (i1, j1) = if x0 > y0 { (1, 0) } else { (0, 1) };

    let x1 = x0 - f64::from(i1) + g2;
    let y1 = y0 - f64::from(j1) + g2;
    let x2 = x0 - 1.0 + 2.0 * g2;
    let y2 = y0 - 1.0 + 2.0 * g2;

    let seed_offset = (curr_seed as i32) & 255;
    let ii = i & 255;
    let jj = j & 255;
    let gi0 = perm(ii + perm(jj + seed_offset) % 256) % 12;
    let gi1 = perm(ii + i1 + perm(jj + j1 + seed_offset) % 256) % 12;
    let gi2 = perm(ii + 1 + perm(jj + 1 + seed_offset) % 256) % 12;

    let corner = |gi: i32, cx: f64, cy: f64| -> f64 {
        let mut tc = 0.5 - cx * cx - cy * cy;
        if tc < 0.0 {
            0.0
        } else {
            tc *= tc;
            tc * tc * dot(&GRAD3[gi as usize], cx, cy)
        }
    };
    let n0 = corner(gi0, x0, y0);
    let n1 = corner(gi1, x1, y1);
    let n2 = corner(gi2, x2, y2);

    70.0 * (n0 + n1 + n2)
}

/// C's `g_terrain_params.seed` (initially 12345).
static SEED: AtomicU32 = AtomicU32::new(12345);
/// C's `g_terrain_params.scale` as `f32` bits (initially `0.01f`).
static SCALE_BITS: AtomicU32 = AtomicU32::new(0x3C23_D70A);
/// C's `g_terrain_params.octaves`; nothing changes it.
const OCTAVES: i32 = 8;
/// C's `g_terrain_params.persistence`; nothing changes it.
const PERSISTENCE: f32 = 0.5;
/// C's `g_terrain_params.lacunarity`; nothing changes it.
const LACUNARITY: f32 = 2.0;

/// Sets the global seed and the coordinate scale used by
/// [`terrain_generate_heightmap`].
#[unsafe(no_mangle)]
pub extern "C" fn terrain_set_params(seed: u32, scale: f32) {
    SEED.store(seed, Ordering::Relaxed);
    SCALE_BITS.store(scale.to_bits(), Ordering::Relaxed);
}

/// Fills `out_heights[y * width + x]` for `0 <= x < width`, `0 <= y < height`
/// with 8-octave fBm simplex noise sampled at `((x + ox) * scale,
/// (y + oy) * scale)`, normalised by the sum of the amplitudes. NULL is a
/// no-op; non-positive sizes write nothing.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn terrain_generate_heightmap(
    out_heights: *mut f32,
    width: i32,
    height: i32,
    ox: f32,
    oy: f32,
) {
    if out_heights.is_null() {
        return;
    }

    let seed = SEED.load(Ordering::Relaxed) as f32;
    let scale = f32::from_bits(SCALE_BITS.load(Ordering::Relaxed));

    for y in 0..height {
        for x in 0..width {
            let nx = (x as f32 + ox) * scale;
            let ny = (y as f32 + oy) * scale;

            let mut total = 0.0f32;
            let mut amplitude = 1.0f32;
            let mut frequency = 1.0f32;
            let mut max_value = 0.0f32;

            for _ in 0..OCTAVES {
                let noise_val = simplex_noise2(
                    f64::from(seed),
                    f64::from(nx * frequency),
                    f64::from(ny * frequency),
                );
                total += (noise_val as f32) * amplitude;
                max_value += amplitude;
                amplitude *= PERSISTENCE;
                frequency *= LACUNARITY;
            }

            let h = total / max_value;
            let idx = y.wrapping_mul(width).wrapping_add(x);
            // SAFETY: the caller provides `width * height` floats, as in C.
            unsafe { *out_heights.offset(idx as isize) = h };
        }
    }
}
