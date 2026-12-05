//! Port of `src/engine/network/replication/delta_compression.c`: a bit-packing
//! stream and a delta compressor that sends only the bytes that changed since
//! an earlier snapshot.
//!
//! The structs mirror `network/replication/delta_compression.h` field for
//! field; callers read and write their fields directly. They are allocated
//! with the C allocator, as in C.
//!
//! Delta format (bit-packed, least significant bit first): `u16` state size,
//! `u16` change count, then per change a `u16` offset and a `u8` value.
//!
//! The exported `unsafe` functions dereference the pointers they are given,
//! exactly as the C versions do, and have the same contract.

#![allow(
    clippy::missing_safety_doc,
    reason = "each export has the contract of the C function of the same name in delta_compression.h"
)]

use core::ffi::{c_char, c_void};
use core::ptr;

use crate::libc::{calloc, free, malloc, printf};

/// `DELTA_MAX_STATE_SIZE`.
pub const DELTA_MAX_STATE_SIZE: u32 = 4096;
/// `DELTA_MAX_DIFF_SIZE`.
pub const DELTA_MAX_DIFF_SIZE: u32 = 2048;
/// `DELTA_HISTORY_SIZE`.
pub const DELTA_HISTORY_SIZE: usize = 64;
/// `DELTA_QUANTIZATION_PRECISION`.
pub const DELTA_QUANTIZATION_PRECISION: f32 = 1000.0;

/// `StateSnapshot`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct StateSnapshot {
    /// `sequence`; 0 means the slot was never used.
    pub sequence: u32,
    /// `state_data`, `malloc`ed.
    pub state_data: *mut u8,
    /// `state_size`.
    pub state_size: u32,
    /// `timestamp` (always 0).
    pub timestamp: u64,
    /// `acknowledged`.
    pub acknowledged: bool,
}

/// `DeltaDiff` (declared in the header, unused by the implementation).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct DeltaDiff {
    /// `diff_data`.
    pub diff_data: *mut u8,
    /// `diff_size`.
    pub diff_size: u32,
    /// `base_sequence`.
    pub base_sequence: u32,
    /// `target_sequence`.
    pub target_sequence: u32,
    /// `timestamp`.
    pub timestamp: u64,
}

/// `DeltaCompressor`.
#[repr(C)]
#[derive(Debug)]
pub struct DeltaCompressor {
    /// `history`: a ring of the last `DELTA_HISTORY_SIZE` snapshots.
    pub history: [StateSnapshot; DELTA_HISTORY_SIZE],
    /// `history_head`: total snapshots taken.
    pub history_head: u32,
    /// `history_tail`.
    pub history_tail: u32,
    /// `history_count`.
    pub history_count: u32,
    /// `current_state`: `DELTA_MAX_STATE_SIZE` bytes.
    pub current_state: *mut u8,
    /// `current_state_size`.
    pub current_state_size: u32,
    /// `current_sequence`.
    pub current_sequence: u32,
    /// `enable_quantization` (unused).
    pub enable_quantization: bool,
    /// `enable_huffman` (unused).
    pub enable_huffman: bool,
    /// `quantization_precision` (unused).
    pub quantization_precision: f32,
    /// `snapshots_created`.
    pub snapshots_created: u32,
    /// `diffs_generated`.
    pub diffs_generated: u32,
    /// `bytes_saved`.
    pub bytes_saved: u32,
    /// `compression_ratio`: packed size as a percentage of the state size.
    pub compression_ratio: u32,
    /// `is_initialized`.
    pub is_initialized: bool,
}

/// `BitStream`.
#[repr(C)]
#[derive(Debug)]
pub struct BitStream {
    /// `buffer`, `calloc`ed.
    pub buffer: *mut u8,
    /// `buffer_size` in bytes.
    pub buffer_size: u32,
    /// `bit_position` within the current byte, 0..8.
    pub bit_position: u32,
    /// `byte_position`.
    pub byte_position: u32,
    /// `huffman_enabled` (unused).
    pub huffman_enabled: bool,
    /// `is_writing`.
    pub is_writing: bool,
}

#[cfg(target_pointer_width = "64")]
const _: () = {
    assert!(size_of::<StateSnapshot>() == 40);
    assert!(size_of::<DeltaDiff>() == 32);
    assert!(size_of::<DeltaCompressor>() == 2624);
    assert!(size_of::<BitStream>() == 24);
};

// ---------------------------------------------------------------------------
// BitStream
// ---------------------------------------------------------------------------

/// `BitStream *bitstream_create(u32 buffer_size, bool is_writing)`.
#[unsafe(no_mangle)]
pub extern "C" fn bitstream_create(buffer_size: u32, is_writing: bool) -> *mut BitStream {
    // SAFETY: fresh allocations, checked for NULL.
    unsafe {
        let stream = calloc(1, size_of::<BitStream>()).cast::<BitStream>();
        if stream.is_null() {
            return ptr::null_mut();
        }
        if buffer_size > 0 {
            (*stream).buffer = calloc(1, buffer_size as usize).cast();
            if (*stream).buffer.is_null() {
                free(stream.cast());
                return ptr::null_mut();
            }
        }
        (*stream).buffer_size = buffer_size;
        (*stream).is_writing = is_writing;
        stream
    }
}

/// `void bitstream_destroy(BitStream *stream)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bitstream_destroy(stream: *mut BitStream) {
    if stream.is_null() {
        return;
    }
    // SAFETY: `stream` and its buffer came from the C allocator.
    unsafe {
        free((*stream).buffer.cast());
        free(stream.cast());
    }
}

fn bits_used(s: &BitStream) -> u64 {
    u64::from(s.byte_position) * 8 + u64::from(s.bit_position)
}

fn advance_bit(s: &mut BitStream) {
    s.bit_position += 1;
    if s.bit_position == 8 {
        s.bit_position = 0;
        s.byte_position += 1;
    }
}

/// `bool bitstream_write_bits(BitStream *stream, u32 value, u32 bit_count)`.
/// Writes the low `bit_count` bits of `value`, least significant first; all
/// or nothing.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bitstream_write_bits(
    stream: *mut BitStream,
    value: u32,
    bit_count: u32,
) -> bool {
    // SAFETY: `stream` is NULL or a live stream whose buffer holds
    // buffer_size bytes; the capacity check keeps every write inside it.
    unsafe {
        if stream.is_null() {
            return false;
        }
        let s = &mut *stream;
        if s.buffer.is_null() || !s.is_writing || bit_count > 32 {
            return false;
        }
        if bits_used(s) + u64::from(bit_count) > u64::from(s.buffer_size) * 8 {
            return false;
        }
        for i in 0..bit_count {
            let byte = s.buffer.add(s.byte_position as usize);
            let mask = 1u8 << s.bit_position;
            if (value >> i) & 1 != 0 {
                *byte |= mask;
            } else {
                *byte &= !mask;
            }
            advance_bit(s);
        }
        true
    }
}

/// `bool bitstream_read_bits(BitStream *stream, u32 *value, u32 bit_count)`.
/// On failure `*value` and the position are unchanged.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bitstream_read_bits(
    stream: *mut BitStream,
    value: *mut u32,
    bit_count: u32,
) -> bool {
    // SAFETY: as for bitstream_write_bits; `value` checked for NULL.
    unsafe {
        if stream.is_null() {
            return false;
        }
        let s = &mut *stream;
        if s.buffer.is_null() || s.is_writing || value.is_null() || bit_count > 32 {
            return false;
        }
        if bits_used(s) + u64::from(bit_count) > u64::from(s.buffer_size) * 8 {
            return false;
        }
        let mut out = 0u32;
        for i in 0..bit_count {
            if (*s.buffer.add(s.byte_position as usize) >> s.bit_position) & 1 != 0 {
                out |= 1 << i;
            }
            advance_bit(s);
        }
        *value = out;
        true
    }
}

/// Byte-aligns `s` and returns the aligned start if `size` bytes fit there.
fn align_for_bytes(s: &mut BitStream, size: u32) -> Option<usize> {
    let pos = s.byte_position + u32::from(s.bit_position != 0);
    if u64::from(pos) + u64::from(size) > u64::from(s.buffer_size) {
        return None;
    }
    if s.bit_position != 0 {
        s.bit_position = 0;
        s.byte_position += 1;
    }
    Some(s.byte_position as usize)
}

/// `bool bitstream_write_bytes(BitStream *stream, const void *data, u32 size)`.
/// Pads to the next byte boundary first.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bitstream_write_bytes(
    stream: *mut BitStream,
    data: *const c_void,
    size: u32,
) -> bool {
    // SAFETY: `data` holds `size` bytes; align_for_bytes checked the room.
    unsafe {
        if stream.is_null() {
            return false;
        }
        let s = &mut *stream;
        if s.buffer.is_null() || !s.is_writing || data.is_null() {
            return false;
        }
        let Some(at) = align_for_bytes(s, size) else {
            return false;
        };
        ptr::copy(data.cast::<u8>(), s.buffer.add(at), size as usize);
        s.byte_position += size;
        true
    }
}

/// `bool bitstream_read_bytes(BitStream *stream, void *data, u32 size)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bitstream_read_bytes(
    stream: *mut BitStream,
    data: *mut c_void,
    size: u32,
) -> bool {
    // SAFETY: `data` has room for `size` bytes; align_for_bytes checked the
    // stream.
    unsafe {
        if stream.is_null() {
            return false;
        }
        let s = &mut *stream;
        if s.buffer.is_null() || s.is_writing || data.is_null() {
            return false;
        }
        let Some(at) = align_for_bytes(s, size) else {
            return false;
        };
        ptr::copy(s.buffer.add(at), data.cast::<u8>(), size as usize);
        s.byte_position += size;
        true
    }
}

/// `bool bitstream_flush(BitStream *stream)`: moves to the next byte boundary.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bitstream_flush(stream: *mut BitStream) -> bool {
    // SAFETY: NULL or a live stream.
    unsafe {
        if stream.is_null() {
            return false;
        }
        let s = &mut *stream;
        if s.bit_position > 0 {
            if s.byte_position >= s.buffer_size {
                return false;
            }
            s.bit_position = 0;
            s.byte_position += 1;
        }
        true
    }
}

// ---------------------------------------------------------------------------
// DeltaCompressor
// ---------------------------------------------------------------------------

/// `DeltaCompressor *delta_compressor_create(void)`.
#[unsafe(no_mangle)]
pub extern "C" fn delta_compressor_create() -> *mut DeltaCompressor {
    // SAFETY: fresh zeroed allocations (all-zero is a valid DeltaCompressor).
    unsafe {
        let c = calloc(1, size_of::<DeltaCompressor>()).cast::<DeltaCompressor>();
        if c.is_null() {
            return ptr::null_mut();
        }
        (*c).current_state = calloc(1, DELTA_MAX_STATE_SIZE as usize).cast();
        if (*c).current_state.is_null() {
            free(c.cast());
            return ptr::null_mut();
        }
        (*c).is_initialized = true;
        c
    }
}

/// `void delta_compressor_destroy(DeltaCompressor *compressor)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn delta_compressor_destroy(compressor: *mut DeltaCompressor) {
    if compressor.is_null() {
        return;
    }
    // SAFETY: every pointer inside came from the C allocator or is NULL.
    unsafe {
        for snap in &(*compressor).history {
            if !snap.state_data.is_null() {
                free(snap.state_data.cast());
            }
        }
        free((*compressor).current_state.cast());
        free(compressor.cast());
    }
}

/// `bool delta_compressor_set_state(DeltaCompressor *, const void *, u32)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn delta_compressor_set_state(
    compressor: *mut DeltaCompressor,
    state_data: *const c_void,
    state_size: u32,
) -> bool {
    // SAFETY: current_state holds DELTA_MAX_STATE_SIZE bytes; `state_data`
    // holds `state_size`.
    unsafe {
        if compressor.is_null()
            || (*compressor).current_state.is_null()
            || state_data.is_null()
            || state_size > DELTA_MAX_STATE_SIZE
        {
            return false;
        }
        ptr::copy(
            state_data.cast::<u8>(),
            (*compressor).current_state,
            state_size as usize,
        );
        (*compressor).current_state_size = state_size;
        true
    }
}

/// `bool delta_compressor_get_state(const DeltaCompressor *, void *, u32 *)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn delta_compressor_get_state(
    compressor: *const DeltaCompressor,
    state_data: *mut c_void,
    state_size: *mut u32,
) -> bool {
    // SAFETY: `state_data` has room for current_state_size bytes.
    unsafe {
        if compressor.is_null()
            || (*compressor).current_state.is_null()
            || state_data.is_null()
            || state_size.is_null()
        {
            return false;
        }
        let n = (*compressor).current_state_size;
        ptr::copy(
            (*compressor).current_state,
            state_data.cast::<u8>(),
            n as usize,
        );
        *state_size = n;
        true
    }
}

/// `bool delta_compressor_create_snapshot(DeltaCompressor *compressor)`:
/// copies the current state into the next history slot, replacing the oldest
/// once the ring is full.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn delta_compressor_create_snapshot(
    compressor: *mut DeltaCompressor,
) -> bool {
    // SAFETY: live compressor; the copy is a fresh allocation.
    unsafe {
        if compressor.is_null()
            || (*compressor).current_state.is_null()
            || (*compressor).current_state_size == 0
        {
            return false;
        }
        let c = &mut *compressor;
        let size = c.current_state_size as usize;
        let copy = malloc(size).cast::<u8>();
        if copy.is_null() {
            return false;
        }
        ptr::copy(c.current_state, copy, size);

        let snap = &mut c.history[c.history_head as usize % DELTA_HISTORY_SIZE];
        free(snap.state_data.cast());
        snap.state_data = copy;
        snap.state_size = c.current_state_size;
        c.current_sequence = c.current_sequence.wrapping_add(1);
        snap.sequence = c.current_sequence;
        snap.acknowledged = false;
        snap.timestamp = 0;

        c.history_head = c.history_head.wrapping_add(1);
        if (c.history_count as usize) < DELTA_HISTORY_SIZE {
            c.history_count += 1;
        } else {
            c.history_tail = c.history_tail.wrapping_add(1);
        }
        c.snapshots_created = c.snapshots_created.wrapping_add(1);
        true
    }
}

/// `delta_find_snapshot`: the first history slot holding `sequence`.
unsafe fn find_snapshot(compressor: *mut DeltaCompressor, sequence: u32) -> *mut StateSnapshot {
    if compressor.is_null() || sequence == 0 {
        return ptr::null_mut();
    }
    // SAFETY: live compressor.
    unsafe {
        for snap in &mut (*compressor).history {
            if snap.sequence == sequence && !snap.state_data.is_null() {
                return snap;
            }
        }
    }
    ptr::null_mut()
}

/// `bool delta_compressor_acknowledge_snapshot(DeltaCompressor *, u32)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn delta_compressor_acknowledge_snapshot(
    compressor: *mut DeltaCompressor,
    sequence: u32,
) -> bool {
    // SAFETY: find_snapshot returns NULL or a slot of `compressor`.
    unsafe {
        let snap = find_snapshot(compressor, sequence);
        if snap.is_null() {
            return false;
        }
        (*snap).acknowledged = true;
        true
    }
}

/// `bool delta_compressor_generate_delta(DeltaCompressor *, u32 base_sequence,
/// void *diff_data, u32 *diff_size)`. `*diff_size` is the capacity on entry
/// and the packed size on success. Bytes past the base snapshot's size count
/// as zero.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn delta_compressor_generate_delta(
    compressor: *mut DeltaCompressor,
    base_sequence: u32,
    diff_data: *mut c_void,
    diff_size: *mut u32,
) -> bool {
    // SAFETY: live compressor; `diff_data` has room for `*diff_size` bytes.
    unsafe {
        if compressor.is_null()
            || (*compressor).current_state.is_null()
            || diff_data.is_null()
            || diff_size.is_null()
        {
            return false;
        }
        let base = find_snapshot(compressor, base_sequence);
        if base.is_null() {
            return false;
        }
        let c = &mut *compressor;
        let capacity = *diff_size;
        let state_size = c.current_state_size;
        if state_size > 65535 {
            return false;
        }
        let base_data = (*base).state_data;
        let base_size = (*base).state_size;
        let old_byte = |i: u32| {
            if i < base_size {
                *base_data.add(i as usize)
            } else {
                0
            }
        };
        let cur_byte = |i: u32| *c.current_state.add(i as usize);

        let count = (0..state_size)
            .filter(|&i| cur_byte(i) != old_byte(i))
            .count() as u32;

        let out = bitstream_create(capacity, true);
        if out.is_null() {
            return false;
        }
        let written = (|| {
            if !bitstream_write_bits(out, state_size, 16) || !bitstream_write_bits(out, count, 16) {
                return false;
            }
            for i in 0..state_size {
                if cur_byte(i) == old_byte(i) {
                    continue;
                }
                if !bitstream_write_bits(out, i, 16)
                    || !bitstream_write_bits(out, u32::from(cur_byte(i)), 8)
                {
                    return false;
                }
            }
            bitstream_flush(out)
        })();
        let packed = (*out).byte_position;
        if !written || packed > capacity {
            bitstream_destroy(out);
            return false;
        }
        ptr::copy((*out).buffer, diff_data.cast::<u8>(), packed as usize);
        bitstream_destroy(out);

        *diff_size = packed;
        c.diffs_generated = c.diffs_generated.wrapping_add(1);
        if state_size > packed {
            c.bytes_saved = c.bytes_saved.wrapping_add(state_size - packed);
        }
        c.compression_ratio = packed
            .wrapping_mul(100)
            .checked_div(state_size)
            .unwrap_or(0);
        true
    }
}

/// `bool delta_compressor_apply_delta(DeltaCompressor *, const void *diff_data,
/// u32 diff_size, u32 base_sequence)`. With `base_sequence` 0 the patches
/// apply to the current state; otherwise to a copy of that snapshot.
/// Patches past the new size are ignored.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn delta_compressor_apply_delta(
    compressor: *mut DeltaCompressor,
    diff_data: *const c_void,
    diff_size: u32,
    base_sequence: u32,
) -> bool {
    // SAFETY: live compressor whose current_state holds DELTA_MAX_STATE_SIZE
    // bytes; target_size is checked against that; `diff_data` holds
    // `diff_size` bytes.
    unsafe {
        if compressor.is_null() || (*compressor).current_state.is_null() || diff_data.is_null() {
            return false;
        }
        let input = bitstream_create(diff_size, false);
        if input.is_null() {
            return false;
        }
        if diff_size > 0 {
            ptr::copy(diff_data.cast::<u8>(), (*input).buffer, diff_size as usize);
        }

        let mut target_size = 0u32;
        let mut count = 0u32;
        if !bitstream_read_bits(input, &raw mut target_size, 16)
            || !bitstream_read_bits(input, &raw mut count, 16)
            || target_size > DELTA_MAX_STATE_SIZE
            || count > DELTA_MAX_STATE_SIZE
        {
            bitstream_destroy(input);
            return false;
        }
        let mut patches = Vec::with_capacity(count as usize);
        for _ in 0..count {
            let mut offset = 0u32;
            let mut value = 0u32;
            if !bitstream_read_bits(input, &raw mut offset, 16)
                || !bitstream_read_bits(input, &raw mut value, 8)
            {
                bitstream_destroy(input);
                return false;
            }
            patches.push((offset, value as u8));
        }
        bitstream_destroy(input);

        let c = &mut *compressor;
        let state = c.current_state;
        if base_sequence > 0 {
            let base = find_snapshot(compressor, base_sequence);
            if base.is_null() {
                return false;
            }
            let copy_n = (*base).state_size.min(target_size);
            ptr::copy((*base).state_data, state, copy_n as usize);
            if target_size > copy_n {
                ptr::write_bytes(
                    state.add(copy_n as usize),
                    0,
                    (target_size - copy_n) as usize,
                );
            }
        } else if target_size > c.current_state_size {
            ptr::write_bytes(
                state.add(c.current_state_size as usize),
                0,
                (target_size - c.current_state_size) as usize,
            );
        }

        c.current_state_size = target_size;
        for (offset, value) in patches {
            if offset < target_size {
                *state.add(offset as usize) = value;
            }
        }
        true
    }
}

// ---------------------------------------------------------------------------
// Quantization and utilities
// ---------------------------------------------------------------------------

/// `f32 delta_quantize_float(f32 value, f32 precision)`: rounds to the
/// nearest multiple of 1/precision (C `roundf`: halves away from zero).
#[unsafe(no_mangle)]
pub extern "C" fn delta_quantize_float(value: f32, precision: f32) -> f32 {
    if precision == 0.0 {
        return value;
    }
    (value * precision).round() / precision
}

/// `f32 delta_dequantize_float(f32 quantized_value, f32 precision)`: returns
/// its input, as in C.
#[unsafe(no_mangle)]
pub extern "C" fn delta_dequantize_float(quantized_value: f32, _precision: f32) -> f32 {
    quantized_value
}

/// `delta_quantize_i32`: `roundf(value * precision)` saturated to `i32`.
/// NaN gives 0. (The C cast of NaN is undefined; x86-64 yields `i32::MIN`.)
fn quantize_i32(value: f32, precision: f32) -> i32 {
    // C compares against 2147483647.0f, which is 2^31 as an f32.
    let scaled = (value * precision).round();
    if scaled >= 2_147_483_648.0 {
        return i32::MAX;
    }
    if scaled <= -2_147_483_648.0 {
        return i32::MIN;
    }
    scaled as i32
}

/// `void delta_quantize_vector3(const f32 *vector, f32 precision, u32 *quantized)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn delta_quantize_vector3(
    vector: *const f32,
    precision: f32,
    quantized: *mut u32,
) {
    if vector.is_null() || quantized.is_null() {
        return;
    }
    // SAFETY: both point at three elements.
    unsafe {
        for i in 0..3 {
            *quantized.add(i) = if precision == 0.0 {
                0
            } else {
                quantize_i32(*vector.add(i), precision) as u32
            };
        }
    }
}

/// `void delta_dequantize_vector3(const u32 *quantized, f32 precision, f32 *vector)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn delta_dequantize_vector3(
    quantized: *const u32,
    precision: f32,
    vector: *mut f32,
) {
    if vector.is_null() || quantized.is_null() {
        return;
    }
    // SAFETY: both point at three elements.
    unsafe {
        for i in 0..3 {
            *vector.add(i) = if precision == 0.0 {
                0.0
            } else {
                *quantized.add(i) as i32 as f32 / precision
            };
        }
    }
}

/// `u32 delta_calculate_checksum(const void *data, u32 size)`: 32-bit FNV-1a.
/// NULL data gives the offset basis for size 0 and 0 otherwise.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn delta_calculate_checksum(data: *const c_void, size: u32) -> u32 {
    const BASIS: u32 = 2_166_136_261;
    if data.is_null() {
        return if size == 0 { BASIS } else { 0 };
    }
    // SAFETY: `data` holds `size` bytes.
    let bytes = unsafe { core::slice::from_raw_parts(data.cast::<u8>(), size as usize) };
    bytes
        .iter()
        .fold(BASIS, |h, &b| (h ^ u32::from(b)).wrapping_mul(16_777_619))
}

/// `bool delta_compare_states(const void *, const void *, u32 size)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn delta_compare_states(
    state1: *const c_void,
    state2: *const c_void,
    size: u32,
) -> bool {
    if state1.is_null() || state2.is_null() {
        return false;
    }
    // SAFETY: both hold `size` bytes.
    unsafe {
        core::slice::from_raw_parts(state1.cast::<u8>(), size as usize)
            == core::slice::from_raw_parts(state2.cast::<u8>(), size as usize)
    }
}

/// `void delta_print_stats(const DeltaCompressor *compressor)`: printed with
/// C `printf`, so it shares the C program's stdout buffer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn delta_print_stats(compressor: *const DeltaCompressor) {
    if compressor.is_null() {
        return;
    }
    // SAFETY: live compressor; the format consumes three unsigned ints.
    unsafe {
        printf(
            c"DeltaCompressor Stats: CurrentSize=%u, HistoryCount=%u, Sequence=%u\n"
                .as_ptr()
                .cast::<c_char>(),
            (*compressor).current_state_size,
            (*compressor).history_count,
            (*compressor).current_sequence,
        );
    }
}

#[cfg(test)]
mod tests;
