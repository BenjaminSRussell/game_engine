//! Packet serialization, RLE and fragmentation (the packet parts of
//! `tests/network_mvp_test.c`, plus byte-order and bounds checks).

use super::*;

fn payload_packet(bytes: &[u8]) -> Packet {
    let mut p = Packet::ZERO;
    p.init_write(7, 0);
    let at = usize::from(p.write_pos);
    p.buffer[at..at + bytes.len()].copy_from_slice(bytes);
    p.write_pos += bytes.len() as u16;
    p.finalize();
    p
}

#[test]
fn values_round_trip_in_network_byte_order() {
    let mut p = Packet::ZERO;
    p.init_write(3, 1);
    assert_eq!(usize::from(p.write_pos), HEADER_SIZE);
    assert!(p.write_u16(0x1234) && p.write_u32(0xA1B2_C3D4) && p.write_u64(0x0102_0304_0506_0708));
    assert!(p.write_string(b"hi") && p.write_bytes(&[9, 8, 7]));
    let start = HEADER_SIZE;
    assert_eq!(
        &p.buffer[start..start + 6],
        &[0x12, 0x34, 0xA1, 0xB2, 0xC3, 0xD4]
    );
    assert_eq!(p.finalize(), p.write_pos);
    assert_eq!(p.header().data_size, p.write_pos - HEADER_SIZE as u16);
    assert_eq!((p.header().packet_type, p.header().flags), (3, 1));

    let mut r = Packet::ZERO;
    // SAFETY: valid packet and buffer.
    assert!(unsafe { packet_init_read(&raw mut r, p.buffer.as_ptr().cast(), p.length) });
    assert_eq!(r.read_u16(), Some(0x1234));
    assert_eq!(r.read_u32(), Some(0xA1B2_C3D4));
    assert_eq!(r.read_u64(), Some(0x0102_0304_0506_0708));
    let mut s = [0u8; 2];
    assert!(r.read_string(&mut s), "truncates to the buffer");
    assert_eq!(s, [b'h', 0]);
    let mut b = [0u8; 2];
    assert!(r.read_bytes(&mut b));
    assert_eq!(b, [9, 8]);
    assert_eq!(r.read_u8(), None, "everything was consumed");
}

#[test]
fn writes_stop_at_the_buffer_end() {
    let mut p = Packet::ZERO;
    p.write_pos = (MAX_PACKET_SIZE - 3) as u16;
    assert!(!p.write_u32(1));
    assert!(p.write_u16(1) && p.write_u8(1) && !p.write_u8(1));
    let mut q = Packet::ZERO;
    assert!(
        !q.write_bytes(&vec![0u8; MAX_PACKET_SIZE]),
        "2-byte length plus data does not fit"
    );
    assert!(
        !q.write_bytes(&vec![0u8; 65534]),
        "C would overflow here; the port refuses"
    );
    // A 300-byte string is cut to 255 bytes.
    assert!(q.write_string(&[b'x'; 300]));
    assert_eq!((q.buffer[0], q.write_pos), (255, 256));
}

#[test]
fn rle_round_trip() {
    let mut p = payload_packet(&[b'A'; 200]);
    assert!(p.compress());
    assert_ne!(p.header().flags & NET_PACKET_FLAG_COMPRESSED, 0);
    assert!(usize::from(p.length) < HEADER_SIZE + 200);
    assert!(!p.compress(), "already compressed");
    assert!(p.decompress());
    assert_eq!(p.header().flags & NET_PACKET_FLAG_COMPRESSED, 0);
    assert_eq!(usize::from(p.length), HEADER_SIZE + 200);
    assert!(
        p.buffer[HEADER_SIZE..HEADER_SIZE + 200]
            .iter()
            .all(|&b| b == b'A')
    );

    let noisy: Vec<u8> = (0..200u32).map(|i| (i * 17) as u8).collect();
    let mut q = payload_packet(&noisy);
    let before = q.length;
    assert!(!q.compress());
    assert_eq!(q.length, before);
    assert!(!q.decompress(), "not compressed");

    let mut empty = payload_packet(&[]);
    assert!(empty.compress(), "an empty payload counts as done");
    assert_eq!(empty.header().flags & NET_PACKET_FLAG_COMPRESSED, 0);
}

#[test]
fn fragments_reassemble_in_any_order() {
    let data: Vec<u8> = (0..3000u32).map(|i| (i * 3) as u8).collect();
    let mut fragments = [Packet::ZERO; MAX_FRAGMENTS];
    // SAFETY: valid buffers of the stated sizes.
    let count = unsafe {
        packet_fragment_data(
            data.as_ptr().cast(),
            3000,
            9,
            0,
            fragments.as_mut_ptr(),
            MAX_FRAGMENTS as u16,
        )
    };
    assert_eq!(count, 3);
    for f in &fragments[..3] {
        assert_eq!(f.header().packet_type, 9);
        assert_ne!(f.header().flags & NET_PACKET_FLAG_FRAGMENT, 0);
    }
    // SAFETY: valid buffers; too few slots is refused.
    assert_eq!(
        unsafe {
            packet_fragment_data(data.as_ptr().cast(), 3000, 9, 0, fragments.as_mut_ptr(), 2)
        },
        0
    );

    let mut buffer: Box<FragmentBuffer> = {
        // SAFETY: an all-zero FragmentBuffer is valid.
        unsafe { Box::new(core::mem::zeroed()) }
    };
    let mut done = false;
    for f in fragments[..3].iter().rev() {
        let mut view = Packet::ZERO;
        // SAFETY: valid packets.
        unsafe {
            assert!(packet_init_read(
                &raw mut view,
                f.buffer.as_ptr().cast(),
                f.length
            ));
            done = packet_reassemble_fragment(&raw mut *buffer, &raw const view);
        }
    }
    assert!(done);
    assert_eq!(buffer.total_size, 3000);
    assert_eq!(&buffer.buffer[..3000], data.as_slice());
}
