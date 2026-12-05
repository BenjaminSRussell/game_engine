//! Port of `tests/delta_compression_test.c`.

use super::*;

fn fill_state(n: usize, seed: u8) -> Vec<u8> {
    (0..n)
        .map(|i| seed.wrapping_add((i as u8).wrapping_mul(3)))
        .collect()
}

unsafe fn buf(s: *mut BitStream) -> &'static mut [u8] {
    // SAFETY: a live stream's buffer holds buffer_size bytes.
    unsafe { core::slice::from_raw_parts_mut((*s).buffer, (*s).buffer_size as usize) }
}

#[test]
fn bitstream_bounds() {
    // SAFETY: streams created and destroyed here.
    unsafe {
        let w = bitstream_create(1, true);
        assert!(!w.is_null());
        assert!(!bitstream_write_bits(w, 0xFFFF, 9));
        assert_eq!(((*w).byte_position, (*w).bit_position), (0, 0));
        assert_eq!(buf(w)[0], 0);
        assert!(bitstream_write_bits(w, 0xA5, 8));
        assert_eq!(buf(w)[0], 0xA5);
        assert!(!bitstream_write_bits(w, 1, 1));
        assert!(!bitstream_write_bits(ptr::null_mut(), 1, 1));
        assert!(!bitstream_write_bits(w, 1, 33));
        bitstream_destroy(w);

        let r = bitstream_create(2, false);
        buf(r).copy_from_slice(&[0xFF, 0x0F]);
        let mut v = 123u32;
        assert!(!bitstream_read_bits(r, &raw mut v, 20));
        assert_eq!(v, 123);
        assert_eq!(((*r).byte_position, (*r).bit_position), (0, 0));
        assert!(bitstream_read_bits(r, &raw mut v, 8));
        assert_eq!(v, 0xFF);
        bitstream_destroy(r);

        let r = bitstream_create(1, false);
        buf(r)[0] = 0xA5;
        assert!(bitstream_read_bits(r, &raw mut v, 8));
        assert_eq!(v, 0xA5);
        assert!(!bitstream_read_bits(r, &raw mut v, 1));
        bitstream_destroy(r);
    }
}

#[test]
fn bitstream_roundtrip() {
    // SAFETY: streams created and destroyed here.
    unsafe {
        let w = bitstream_create(8, true);
        assert!(bitstream_write_bits(w, 0x5, 3));
        assert!(bitstream_write_bits(w, 0x8000_0001, 32));
        assert!(bitstream_flush(w));
        let packed = buf(w)[..(*w).byte_position as usize].to_vec();
        bitstream_destroy(w);

        let r = bitstream_create(packed.len() as u32, false);
        buf(r).copy_from_slice(&packed);
        let (mut low, mut high) = (0u32, 0u32);
        assert!(bitstream_read_bits(r, &raw mut low, 3));
        assert_eq!(low, 0x5);
        assert!(bitstream_read_bits(r, &raw mut high, 32));
        assert_eq!(high, 0x8000_0001);
        bitstream_destroy(r);

        let msg = b"delta";
        let w = bitstream_create(16, true);
        assert!(bitstream_write_bits(w, 0x3, 2));
        assert!(bitstream_write_bytes(w, msg.as_ptr().cast(), 5));
        assert!(bitstream_flush(w));
        let packed = buf(w)[..(*w).byte_position as usize].to_vec();
        bitstream_destroy(w);

        let r = bitstream_create(packed.len() as u32, false);
        buf(r).copy_from_slice(&packed);
        let mut bits = 0u32;
        let mut out = [0u8; 5];
        assert!(bitstream_read_bits(r, &raw mut bits, 2));
        assert_eq!(bits, 0x3);
        assert!(bitstream_read_bytes(r, out.as_mut_ptr().cast(), 5));
        assert_eq!(&out, msg);
        bitstream_destroy(r);
    }
}

unsafe fn set(c: *mut DeltaCompressor, s: &[u8]) -> bool {
    // SAFETY: `s` holds s.len() bytes.
    unsafe { delta_compressor_set_state(c, s.as_ptr().cast(), s.len() as u32) }
}

unsafe fn get(c: *mut DeltaCompressor) -> Vec<u8> {
    let mut out = vec![0u8; DELTA_MAX_STATE_SIZE as usize];
    let mut n = 0u32;
    // SAFETY: `out` holds the largest possible state.
    assert!(unsafe { delta_compressor_get_state(c, out.as_mut_ptr().cast(), &raw mut n) });
    out.truncate(n as usize);
    out
}

unsafe fn generate(c: *mut DeltaCompressor, base: u32, cap: u32) -> Option<Vec<u8>> {
    let mut diff = vec![0u8; cap as usize];
    let mut n = cap;
    // SAFETY: `diff` holds `cap` bytes.
    unsafe { delta_compressor_generate_delta(c, base, diff.as_mut_ptr().cast(), &raw mut n) }.then(
        || {
            diff.truncate(n as usize);
            diff
        },
    )
}

unsafe fn apply(c: *mut DeltaCompressor, diff: &[u8], base: u32) -> bool {
    // SAFETY: `diff` holds diff.len() bytes.
    unsafe { delta_compressor_apply_delta(c, diff.as_ptr().cast(), diff.len() as u32, base) }
}

#[test]
fn delta_roundtrip() {
    // SAFETY: compressors created and destroyed here.
    unsafe {
        let src = delta_compressor_create();
        let dst = delta_compressor_create();
        assert!(!src.is_null() && !dst.is_null());
        assert!(!delta_compressor_create_snapshot(src));
        assert!(!delta_compressor_acknowledge_snapshot(src, 0));

        let mut state = fill_state(64, 1);
        assert!(set(src, &state));
        assert!(delta_compressor_create_snapshot(src));
        assert_eq!((*src).snapshots_created, 1);
        assert_eq!((*src).current_sequence, 1);
        assert_eq!((*src).history_count, 1);
        assert!(delta_compressor_acknowledge_snapshot(src, 1));
        assert!((*src).history[0].acknowledged);
        assert!(!delta_compressor_acknowledge_snapshot(src, 99_999));

        let mut n = 1u32;
        let mut diff = [0u8; DELTA_MAX_DIFF_SIZE as usize];
        assert!(!delta_compressor_generate_delta(
            src,
            1,
            diff.as_mut_ptr().cast(),
            &raw mut n
        ));
        assert_eq!(n, 1, "size untouched on failure");

        assert_eq!(generate(src, 1, DELTA_MAX_DIFF_SIZE).unwrap().len(), 4);
        assert!(generate(src, 42, DELTA_MAX_DIFF_SIZE).is_none());

        state[3] = 0xFF;
        state[40] = 0x10;
        assert!(set(src, &state));
        let d = generate(src, 1, DELTA_MAX_DIFF_SIZE).unwrap();
        assert!(d.len() > 4 && d.len() < 64);
        assert!((*src).diffs_generated >= 1);
        assert!((*src).bytes_saved > 0);
        assert!((*src).compression_ratio < 100);

        assert!(set(dst, &fill_state(64, 1)));
        assert!(delta_compressor_create_snapshot(dst));
        assert!(apply(dst, &d, 1));
        let got = get(dst);
        assert_eq!(got, state);
        assert!(delta_compare_states(
            got.as_ptr().cast(),
            state.as_ptr().cast(),
            64
        ));
        assert_eq!(
            delta_calculate_checksum(got.as_ptr().cast(), 64),
            delta_calculate_checksum(state.as_ptr().cast(), 64)
        );
        assert!(!delta_compare_states(
            ptr::null(),
            state.as_ptr().cast(),
            64
        ));
        assert_eq!(delta_calculate_checksum(ptr::null(), 0), 2_166_136_261);

        let small = [9u8, 8, 7, 6];
        assert!(set(src, &small));
        let d = generate(src, 1, DELTA_MAX_DIFF_SIZE).unwrap();
        assert!(apply(dst, &d, 1));
        assert_eq!(get(dst), small);
        delta_compressor_destroy(src);
        delta_compressor_destroy(dst);

        let src = delta_compressor_create();
        let dst = delta_compressor_create();
        let tiny = [1u8, 2];
        let grown = [1u8, 9, 3, 4, 5];
        assert!(set(src, &tiny));
        assert!(delta_compressor_create_snapshot(src));
        assert!(set(src, &grown));
        let d = generate(src, 1, DELTA_MAX_DIFF_SIZE).unwrap();
        assert!(set(dst, &tiny));
        assert!(delta_compressor_create_snapshot(dst));
        assert!(apply(dst, &d, 1));
        assert_eq!(get(dst), grown);
        assert!(!apply(dst, &d, 99));
        assert!(!delta_compressor_set_state(
            src,
            tiny.as_ptr().cast(),
            DELTA_MAX_STATE_SIZE + 1
        ));
        delta_compressor_destroy(src);
        delta_compressor_destroy(dst);
    }
}

#[test]
fn history_ring_replaces_the_oldest_snapshot() {
    // SAFETY: compressor created and destroyed here.
    unsafe {
        let c = delta_compressor_create();
        for i in 0..(DELTA_HISTORY_SIZE as u8 + 3) {
            assert!(set(c, &[i]));
            assert!(delta_compressor_create_snapshot(c));
        }
        assert_eq!((*c).history_count, DELTA_HISTORY_SIZE as u32);
        assert_eq!((*c).history_tail, 3);
        assert!(!delta_compressor_acknowledge_snapshot(c, 3), "overwritten");
        assert!(delta_compressor_acknowledge_snapshot(c, 4));
        delta_compressor_destroy(c);
    }
}

#[test]
fn quantization() {
    assert_eq!(delta_quantize_float(1.5, 1.0), 2.0);
    assert_eq!(delta_quantize_float(-1.5, 1.0), -2.0);
    assert_eq!(delta_quantize_float(1.25, 4.0), 1.25);
    assert_eq!(delta_quantize_float(3.5, 0.0), 3.5);
    assert_eq!(delta_dequantize_float(1.5, 10.0), 1.5);

    let v = [-1.5f32, 2.25, 0.0];
    let mut q = [0u32; 3];
    let mut r = [0f32; 3];
    // SAFETY: three-element arrays.
    unsafe {
        delta_quantize_vector3(v.as_ptr(), 4.0, q.as_mut_ptr());
        delta_dequantize_vector3(q.as_ptr(), 4.0, r.as_mut_ptr());
        assert_eq!(r, v);
        delta_quantize_vector3([1e30f32, -1e30, 0.0].as_ptr(), 1.0, q.as_mut_ptr());
        assert_eq!(q, [i32::MAX as u32, i32::MIN as u32, 0], "saturates");
        delta_quantize_vector3(ptr::null(), 4.0, q.as_mut_ptr());
        delta_dequantize_vector3(q.as_ptr(), 0.0, r.as_mut_ptr());
        assert_eq!(r[0], 0.0);
    }
}
