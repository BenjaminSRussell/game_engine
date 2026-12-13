//! Port of `tests/network_protocol_test.c`, plus checks of the bookkeeping
//! the C test leaves out.

use super::*;
use crate::test_stubs::{logs, serial};
use core::sync::atomic::{AtomicU32, Ordering};

static CHAT_HITS: AtomicU32 = AtomicU32::new(0);

unsafe extern "C" fn on_chat(packet: *const NetworkPacket, user_data: *mut c_void) -> bool {
    // SAFETY: the packet and counter the test passed.
    unsafe {
        let p = &*packet;
        assert_eq!(c_uint::from(p.header.message_type), 11);
        assert_eq!(p.header.data_size, 4);
        assert_eq!(&p.data[..4], b"ping");
        *user_data.cast::<u32>() += 1;
    }
    CHAT_HITS.fetch_add(1, Ordering::Relaxed);
    true
}

fn empty_packet() -> NetworkPacket {
    // SAFETY: plain C data; all zeros is valid.
    unsafe { core::mem::zeroed() }
}

/// `seal_packet` from the C test: header bytes before the checksum, XOR the
/// payload's checksum.
fn seal(p: &mut NetworkPacket) {
    p.header.checksum = 0;
    // SAFETY: a live header and payload.
    unsafe {
        let head = calculate_checksum((&raw const p.header).cast(), 16);
        p.header.checksum =
            calculate_checksum(p.data.as_ptr().cast(), usize::from(p.header.data_size)) ^ head;
    }
}

fn parse(s: &core::ffi::CStr) -> NetworkAddress {
    // SAFETY: a C string.
    unsafe { parse_address(s.as_ptr()) }
}

#[test]
fn checksum_words() {
    let _g = serial();
    // SAFETY: live buffers of the stated sizes, or NULL.
    unsafe {
        assert_eq!(calculate_checksum(ptr::null(), 0), 0);
        assert_eq!(calculate_checksum([1u8].as_ptr().cast(), 0), 0);
    }
    let even = [0x01u8, 0x02, 0x03, 0x04];
    let odd = [0x01u8, 0x02, 0x03];
    let le = |w: u16| {
        if cfg!(target_endian = "little") {
            w
        } else {
            w.swap_bytes()
        }
    };
    assert_eq!(checksum(&even), !(le(0x0201) + le(0x0403)));
    assert_eq!(checksum(&odd), !(le(0x0201) + 0x03));
    // Carries fold back in.
    assert_eq!(checksum(&[0xFF; 6]), !0xFFFFu16);
}

#[test]
fn header_codec() {
    let _g = serial();
    let header = PacketHeader {
        protocol_version: NETWORK_PROTOCOL_VERSION,
        message_type: 11,
        sequence_number: 0x1234,
        ack_number: 0x00AB,
        timestamp: 0x0102_0304,
        flags: PACKET_FLAG_RELIABLE,
        data_size: 5,
        checksum: 0xBEEF,
    };
    let expect = [
        1u8, 11, 0x34, 0x12, 0xAB, 0, 4, 3, 2, 1, 4, 5, 0, 0xEF, 0xBE,
    ];
    let mut wire = [0xA5u8; PACKET_HEADER_WIRE_SIZE];
    let mut decoded = PacketHeader::default();
    // SAFETY: live buffers, or NULL.
    unsafe {
        serialize_packet_header(&raw const header, wire.as_mut_ptr());
        assert_eq!(wire, expect);
        assert!(deserialize_packet_header(wire.as_ptr(), &raw mut decoded));
        assert_eq!(decoded, header);
        assert!(!deserialize_packet_header(ptr::null(), &raw mut decoded));
        assert!(!deserialize_packet_header(wire.as_ptr(), ptr::null_mut()));
        serialize_packet_header(ptr::null(), wire.as_mut_ptr());
        serialize_packet_header(&raw const header, ptr::null_mut());
    }
}

#[test]
fn validate_and_addresses() {
    let _g = serial();
    let mut p = empty_packet();
    p.header.protocol_version = NETWORK_PROTOCOL_VERSION;
    p.header.message_type = 11;
    p.header.sequence_number = 7;
    p.header.timestamp = 1000;
    p.header.flags = PACKET_FLAG_RELIABLE;
    p.header.data_size = 4;
    p.data[..4].copy_from_slice(b"ping");
    // SAFETY: live packets, or NULL.
    unsafe {
        assert!(!validate_packet(&raw const p), "zero checksum");
        seal(&mut p);
        assert!(validate_packet(&raw const p));
        p.header.checksum ^= 0x00FF;
        assert!(!validate_packet(&raw const p));
        p.header.checksum ^= 0x00FF;
        p.header.protocol_version = 9;
        assert!(!validate_packet(&raw const p));
        p.header.protocol_version = NETWORK_PROTOCOL_VERSION;
        p.header.data_size = (MAX_PAYLOAD + 1) as u16;
        assert!(!validate_packet(&raw const p));
        assert!(!validate_packet(ptr::null()));
    }

    let parsed = parse(c"10.1.2.3:27015");
    assert_eq!(parsed.address, (10 << 24) | (1 << 16) | (2 << 8) | 3);
    assert_eq!(parsed.port, 27015);
    let other = parse(c"10.1.2.3:27016");
    // SAFETY: live addresses, or NULL.
    unsafe {
        assert!(address_equals(&raw const parsed, &raw const parsed));
        assert!(!address_equals(&raw const parsed, &raw const other));
        assert!(!address_equals(ptr::null(), &raw const parsed));
        assert!(!address_equals(&raw const parsed, ptr::null()));
        assert_eq!(
            address_hash(&raw const parsed),
            parsed.address ^ (u32::from(parsed.port) << 16)
        );
        assert_eq!(address_hash(ptr::null()), 0);
        assert_eq!(parse_address(ptr::null()), NetworkAddress::default());
    }
    // No port, junk, and characters past the 63rd are ignored.
    assert_eq!(
        parse(c"1.2.3.4"),
        NetworkAddress {
            address: 0x0102_0304,
            port: 0
        }
    );
    assert_eq!(
        parse(c"1.2.3:80"),
        NetworkAddress {
            address: 0,
            port: 80
        }
    );
    let mut long = vec![b' '; 62];
    long.extend_from_slice(b"1:80");
    let long = std::ffi::CString::new(long).unwrap();
    assert_eq!(parse(&long), NetworkAddress::default());
}

fn new_server(max: u32) -> *mut NetworkProtocol {
    let config = ProtocolConfig {
        port: 7777,
        max_connections: max,
        heartbeat_interval: 30.0,
        connection_timeout: 60.0,
        rtt_smoothing_factor: 0.1,
        ..ProtocolConfig::default()
    };
    // SAFETY: a live config.
    let s = unsafe { protocol_create(&raw const config, true) };
    assert!(!s.is_null());
    s
}

#[test]
fn session() {
    let _g = serial();
    // SAFETY: protocols from protocol_create, live packets and buffers.
    unsafe {
        let client = protocol_create(ptr::null(), false);
        assert!(!client.is_null());
        assert!(!(*client).is_server);
        assert_eq!((*client).config.port, 0);
        assert_eq!((*client).config.max_connections, 1);
        protocol_destroy(client);

        let server = new_server(4);
        assert!(protocol_initialize(server) && (*server).is_initialized);

        let peer = parse(c"10.0.0.8:27015");
        let id = protocol_add_connection(server, &raw const peer);
        assert_ne!(id, u32::MAX);
        assert!(!protocol_get_connection(server, id).is_null());
        let mut hits = 0u32;
        protocol_register_handler(server, 11, Some(on_chat), (&raw mut hits).cast());

        let mut p = empty_packet();
        p.header.protocol_version = NETWORK_PROTOCOL_VERSION;
        p.header.message_type = 11;
        p.header.sequence_number = 4;
        p.header.data_size = 4;
        p.data[..4].copy_from_slice(b"ping");
        seal(&mut p);
        p.from_address = peer;
        p.receive_time = 1.0;
        protocol_process_packet(server, &raw const p);
        assert_eq!(hits, 1);
        let conn = *protocol_get_connection(server, id);
        assert_eq!((conn.packets_received, conn.remote_sequence), (1, 4));
        assert_eq!(conn.last_heartbeat_time, 1.0);

        let warns = logs(3);
        p.header.checksum ^= 0x00FF;
        protocol_process_packet(server, &raw const p);
        assert_eq!(hits, 1, "a bad packet is not dispatched");
        assert_eq!(logs(3), warns + 1);

        let stranger = parse(c"10.0.0.9:27016");
        let mut p = empty_packet();
        p.header.protocol_version = NETWORK_PROTOCOL_VERSION;
        p.header.message_type = MSG_CONNECT as u8;
        seal(&mut p);
        p.from_address = stranger;
        let sent_before = (*server).stats.packets_sent;
        protocol_process_packet(server, &raw const p);
        let conn = protocol_find_connection_by_address(server, &raw const stranger);
        assert!(!conn.is_null());
        assert_eq!((*conn).state, CONN_CONNECTED);
        assert_eq!(
            (*server).stats.packets_sent,
            sent_before + 1,
            "connect reply"
        );

        assert!(protocol_send_reliable(
            server,
            id,
            11,
            b"hi".as_ptr().cast(),
            2
        ));
        assert!(protocol_send_unreliable(
            server,
            id,
            MSG_HEARTBEAT,
            ptr::null(),
            0
        ));
        let too_big = (MAX_PAYLOAD + 1) as u16;
        assert!(!protocol_send_packet(
            server,
            id,
            11,
            b"x".as_ptr().cast(),
            too_big,
            0
        ));
        assert!(!protocol_send_packet(
            ptr::null_mut(),
            0,
            0,
            ptr::null(),
            0,
            0
        ));
        assert!(!protocol_receive_packet(server, &raw mut p));

        let mut stats = ProtocolStats::default();
        protocol_get_stats(server, &raw mut stats);
        assert!(stats.packets_received >= 1 && stats.packets_sent >= 1);
        assert_eq!(stats.connections_active, 2);
        protocol_reset_stats(server);
        protocol_get_stats(server, &raw mut stats);
        assert_eq!((stats.packets_sent, stats.packets_received), (0, 0));

        protocol_unregister_handler(server, 11);
        protocol_shutdown(server);
        assert!(!(*server).is_initialized);
        assert!(protocol_get_connection(server, id).is_null());
        assert_eq!((*server).connection_count, 0);
        protocol_destroy(server);
    }
}

#[test]
fn heartbeats_timeouts_and_capacity() {
    let _g = serial();
    // SAFETY: a protocol from protocol_create.
    unsafe {
        let server = new_server(2);
        let a = NetworkAddress {
            address: 1,
            port: 1,
        };
        let b = NetworkAddress {
            address: 2,
            port: 2,
        };
        assert_eq!(protocol_add_connection(server, &raw const a), 0);
        assert_eq!(protocol_add_connection(server, &raw const b), 1);
        let warns = logs(3);
        assert_eq!(protocol_add_connection(server, &raw const a), u32::MAX);
        assert_eq!(logs(3), warns + 1, "server full");

        // Not initialized: update does nothing.
        protocol_update(server, 1000.0);
        assert_eq!((*server).connection_count, 2);

        protocol_initialize(server);
        let seq = (*server).next_sequence;
        protocol_update(server, 31.0);
        assert_eq!(
            (*server).next_sequence,
            seq.wrapping_add(2),
            "two heartbeats"
        );
        assert_eq!((*server).connections()[0].last_heartbeat_time, 31.0);
        protocol_update(server, 50.0);
        assert_eq!((*server).next_sequence, seq.wrapping_add(2), "too early");
        protocol_update(server, 91.5);
        assert_eq!((*server).connection_count, 0, "timed out");
        assert!(!protocol_remove_connection(server, 0));
        assert!(!protocol_remove_connection(server, 7));

        // Broadcast fails if any send fails.
        protocol_add_connection(server, &raw const a);
        assert!(protocol_broadcast_packet(server, 11, ptr::null(), 0, 0));
        let big = (MAX_PAYLOAD + 1) as u16;
        assert!(!protocol_broadcast_packet(server, 11, ptr::null(), big, 0));
        assert!(!protocol_broadcast_packet(
            ptr::null_mut(),
            11,
            ptr::null(),
            0,
            0
        ));

        // Handlers outside the table are ignored.
        protocol_register_handler(server, 64, Some(on_chat), ptr::null_mut());
        assert!((*server).message_handlers.iter().all(Option::is_none));
        protocol_destroy(server);
    }
}

#[test]
fn rtt_smoothing_and_fragments() {
    let _g = serial();
    // SAFETY: a protocol from protocol_create and live packets.
    unsafe {
        let server = new_server(1);
        let peer = NetworkAddress {
            address: 9,
            port: 9,
        };
        protocol_add_connection(server, &raw const peer);
        let mut hits = 0u32;
        protocol_register_handler(server, 11, Some(on_chat), (&raw mut hits).cast());
        let mut p = empty_packet();
        p.header.protocol_version = NETWORK_PROTOCOL_VERSION;
        p.header.message_type = 11;
        p.header.ack_number = 3;
        p.header.data_size = 4;
        p.header.flags = PACKET_FLAG_FRAGMENTED;
        p.data[..4].copy_from_slice(b"ping");
        seal(&mut p);
        p.from_address = peer;
        protocol_process_packet(server, &raw const p);
        let rtt = (*server).connections()[0].rtt;
        assert_eq!(rtt, 0.0f32 * (1.0 - 0.1) + 0.1 * 0.1);
        assert_eq!(hits, 0, "fragmented packets are not dispatched");
        assert_eq!((*server).stats.bytes_received, 24);
        protocol_destroy(server);
    }
}
