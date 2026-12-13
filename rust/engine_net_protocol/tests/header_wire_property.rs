//! Seeded property test for the 15-byte packet header wire codec.
//!
//! The C side's packet fuzzer found defects in field offsets and length bounds of
//! the header read path. This test checks the Rust codec exactly, in both
//! directions, over random inputs:
//!
//! - every 15-byte image decodes and re-encodes to the same bytes (the codec loses
//!   nothing and reads no field from the wrong offset), and
//! - every header encodes and decodes back to the same fields, and
//! - `deserialize_packet_header` (the C-facing decoder) agrees with
//!   `header_from_wire` on the same bytes.
//!
//! One seed, so a failure reproduces.

use engine_net_protocol::protocol::{
    PACKET_HEADER_WIRE_SIZE, PacketHeader, deserialize_packet_header, header_from_wire,
    header_to_wire,
};

/// The C logger the library calls. An integration test links the library without
/// its `cfg(test)` stubs, so the test supplies a no-op with the declared signature.
#[unsafe(no_mangle)]
extern "C" fn unified_logger_log(
    _level: std::ffi::c_int,
    _category: std::ffi::c_int,
    _file: *const std::ffi::c_char,
    _line: std::ffi::c_int,
    _function: *const std::ffi::c_char,
    _format: *const std::ffi::c_char,
) {
}

const ITERATIONS: u32 = 200_000;
const SEED: u64 = 0x9E37_79B9_7F4A_7C15;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        // xorshift64*
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn bytes(&mut self) -> [u8; PACKET_HEADER_WIRE_SIZE] {
        let mut b = [0u8; PACKET_HEADER_WIRE_SIZE];
        for chunk in b.chunks_mut(8) {
            let word = self.next().to_le_bytes();
            chunk.copy_from_slice(&word[..chunk.len()]);
        }
        b
    }
}

fn header_from_fields(rng: &mut Rng) -> PacketHeader {
    let w = rng.next();
    PacketHeader {
        protocol_version: w as u8,
        message_type: (w >> 8) as u8,
        sequence_number: (w >> 16) as u16,
        ack_number: (w >> 32) as u16,
        timestamp: (w >> 16) as u32 ^ (w >> 40) as u32,
        flags: (w >> 48) as u8,
        data_size: (w >> 24) as u16,
        checksum: (w >> 56) as u16 ^ 0x5A5A,
    }
}

fn same_fields(a: &PacketHeader, b: &PacketHeader) -> bool {
    a.protocol_version == b.protocol_version
        && a.message_type == b.message_type
        && a.sequence_number == b.sequence_number
        && a.ack_number == b.ack_number
        && a.timestamp == b.timestamp
        && a.flags == b.flags
        && a.data_size == b.data_size
        && a.checksum == b.checksum
}

#[test]
fn header_wire_codec_is_exact_in_both_directions() {
    let mut rng = Rng(SEED);
    for it in 0..ITERATIONS {
        // Bytes -> header -> bytes must be the identity.
        let wire = rng.bytes();
        let decoded = header_from_wire(&wire);
        assert_eq!(
            header_to_wire(&decoded),
            wire,
            "iteration {it}: decode then encode changed the 15 wire bytes"
        );

        // Header -> bytes -> header must be the identity.
        let header = header_from_fields(&mut rng);
        let back = header_from_wire(&header_to_wire(&header));
        assert!(
            same_fields(&back, &header),
            "iteration {it}: encode then decode changed a header field"
        );

        // The C-facing decoder must agree with the Rust codec on the same bytes.
        let mut via_c = PacketHeader {
            protocol_version: 0,
            message_type: 0,
            sequence_number: 0,
            ack_number: 0,
            timestamp: 0,
            flags: 0,
            data_size: 0,
            checksum: 0,
        };
        let ok = unsafe { deserialize_packet_header(wire.as_ptr(), &mut via_c) };
        assert!(
            ok,
            "iteration {it}: deserialize_packet_header rejected 15 readable bytes"
        );
        assert!(
            same_fields(&via_c, &decoded),
            "iteration {it}: deserialize_packet_header disagrees with header_from_wire"
        );
    }
    eprintln!("header wire property: {ITERATIONS} iterations, codec exact both ways");
}

/// Golden layout: the round trip above cannot catch an offset error shared by the
/// encoder and decoder, so this pins the bytes to the C header's layout. Each field
/// has a distinct value, so a wrong offset, width or byte order changes the bytes.
#[test]
fn header_wire_layout_matches_the_c_layout() {
    let h = PacketHeader {
        protocol_version: 0x11,
        message_type: 0x22,
        sequence_number: 0x3344,
        ack_number: 0x5566,
        timestamp: 0x7788_99AA,
        flags: 0xBB,
        data_size: 0xCCDD,
        checksum: 0xEEFF,
    };
    let expected: [u8; PACKET_HEADER_WIRE_SIZE] = [
        0x11, // protocol_version
        0x22, // message_type
        0x44, 0x33, // sequence_number, little endian
        0x66, 0x55, // ack_number, little endian
        0xAA, 0x99, 0x88, 0x77, // timestamp, little endian
        0xBB, // flags
        0xDD, 0xCC, // data_size, little endian
        0xFF, 0xEE, // checksum, little endian
    ];
    assert_eq!(
        header_to_wire(&h),
        expected,
        "encoded layout differs from the C layout"
    );
    assert_eq!(
        header_from_wire(&expected).checksum,
        0xEEFF,
        "decoded checksum offset"
    );
    assert_eq!(
        header_from_wire(&expected).timestamp,
        0x7788_99AA,
        "decoded timestamp offset"
    );
}
