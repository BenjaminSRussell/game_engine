//! Port of the scenarios in `tests/network_replication_test.c`, plus checks
//! of the wire format and the edge cases the C code keeps.

use super::*;
use crate::test_stubs::{Sent, net, serial};

/// Starts a fresh server or client with `clients` connected.
fn reset(is_server: bool, rate: u32, clients: &[u32]) {
    network_replication_shutdown();
    let mut n = net();
    n.clients = clients.to_vec();
    n.sent.clear();
    drop(n);
    assert!(network_replication_init(is_server, rate, true));
}

fn take_sent() -> Vec<Sent> {
    core::mem::take(&mut net().sent)
}

fn snapshots_to(sent: &[Sent], client: u32) -> Vec<Vec<u8>> {
    sent.iter()
        .filter(|s| s.kind == 1 && s.client_id == client && s.packet_type == PACKET_TYPE_SNAPSHOT)
        .map(|s| s.data.clone())
        .collect()
}

/// (sequence, records) of a snapshot body.
fn parse(body: &[u8]) -> (u16, Vec<Entity>) {
    let sequence = read_u16_be(&body[1..]);
    let mut off = 7;
    let mut out = Vec::new();
    while off < body.len() {
        let (e, used) = decode_entity_record(&body[off..]).expect("well-formed record");
        out.push(e);
        off += used as usize;
    }
    (sequence, out)
}

/// A received buffer: a zeroed `PacketHeader` with `packet_type`, then `body`.
fn wrap(packet_type: u8, body: &[u8]) -> Vec<u8> {
    let mut p = vec![0u8; PACKET_HEADER_SIZE as usize];
    p[4] = packet_type;
    p.extend_from_slice(body);
    p
}

fn update(id: u32, mask: u32, data: &[u8]) {
    // SAFETY: `data.len()` readable bytes.
    unsafe {
        network_replication_update_entity(id, mask, data.as_ptr().cast(), data.len() as u16);
    }
}

fn process_snapshot(packet: &[u8]) -> bool {
    // SAFETY: a live buffer of that length.
    unsafe { network_replication_process_snapshot(packet.as_ptr(), packet.len() as u32) }
}

#[test]
fn ownership() {
    let _g = serial();
    reset(true, 20, &[]);
    assert_eq!(network_replication_add_entity(10, false), 1);
    assert_eq!(network_replication_get_owner(10), 0);
    network_replication_set_owner(10, 9);
    assert_eq!(network_replication_get_owner(10), 9);
    network_replication_set_owner(10, 9);
    assert_eq!(network_replication_get_owner(10), 9);
    assert_eq!(network_replication_get_owner(77), 0);
}

#[test]
fn deltas_advance_only_on_ack_per_client() {
    let _g = serial();
    reset(true, 20, &[3, 4]);
    network_replication_set_relevancy_distance(1000.0);
    assert_ne!(network_replication_add_entity(10, false), 0);
    assert_ne!(network_replication_add_entity(11, false), 0);
    network_replication_set_owner(10, 3);
    update(10, 0x5, b"ab");
    network_replication_update(1.0);
    let sent = take_sent();
    let to_a = snapshots_to(&sent, 3);
    assert_eq!(to_a.len(), 1);
    assert_eq!(snapshots_to(&sent, 4).len(), 1);
    assert_eq!(to_a[0][0], 0x01, "compression flag");
    let (sequence, records) = parse(&to_a[0]);
    assert_eq!(
        u32::from(sequence),
        network_replication_get_last_sequence_number()
    );
    assert_eq!(records.len(), 2);

    network_replication_process_ack(3, sequence);
    network_replication_update(1.0);
    let sent = take_sent();
    assert!(snapshots_to(&sent, 3).is_empty());
    let to_b = snapshots_to(&sent, 4);
    let (sequence_b, records) = parse(&to_b[0]);
    assert_eq!(records.len(), 2);

    network_replication_process_ack(4, sequence_b);
    network_replication_update(1.0);
    assert!(take_sent().is_empty());

    update(11, 0x2, b"z");
    network_replication_update(1.0);
    let sent = take_sent();
    let (_, records) = parse(&snapshots_to(&sent, 3)[0]);
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].entity_id, 11);
    assert_eq!(records[0].field_mask, 0x2);
    assert_eq!(
        &records[0].field_data[..usize::from(records[0].data_size)],
        b"z"
    );
}

#[test]
fn relevancy_uses_the_owned_entity_as_view() {
    let _g = serial();
    reset(true, 20, &[8]);
    network_replication_set_relevancy_distance(10.0);
    network_replication_add_entity(1, false);
    network_replication_add_entity(2, false);
    network_replication_add_entity(3, true);
    network_replication_set_entity_position(1, 0.0, 0.0, 0.0);
    network_replication_set_entity_position(2, 100.0, 0.0, 0.0);
    network_replication_set_entity_position(3, 100.0, 0.0, 0.0);
    network_replication_update(1.0);
    let (_, records) = parse(&snapshots_to(&take_sent(), 8)[0]);
    let ids: Vec<u32> = records.iter().map(|e| e.entity_id).collect();
    assert_eq!(ids, [1, 3]);

    reset(true, 20, &[7]);
    network_replication_set_relevancy_distance(5.0);
    network_replication_add_entity(10, false);
    network_replication_add_entity(11, false);
    network_replication_set_owner(10, 7);
    network_replication_set_entity_position(10, 50.0, 0.0, 0.0);
    network_replication_set_entity_position(11, 0.0, 0.0, 0.0);
    network_replication_update(1.0);
    let (sequence, records) = parse(&snapshots_to(&take_sent(), 7)[0]);
    assert_eq!(records.len(), 1);
    assert_eq!((records[0].entity_id, records[0].owner_id), (10, 7));
    assert_eq!(records[0].position, [50.0, 0.0, 0.0]);
    // A NaN distance is never relevant.
    network_replication_process_ack(7, sequence);
    network_replication_set_entity_position(11, f32::NAN, 0.0, 0.0);
    network_replication_update(1.0);
    assert!(take_sent().is_empty());
}

#[test]
fn destroy_and_client_roundtrip() {
    let _g = serial();
    reset(true, 20, &[5]);
    network_replication_add_entity(42, true);
    network_replication_set_owner(42, 5);
    update(42, 0x11, b"xyz");
    network_replication_update(1.0);
    let snapshot = snapshots_to(&take_sent(), 5).remove(0);
    let (sequence, _) = parse(&snapshot);

    network_replication_remove_entity(42);
    let sent = take_sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(
        (sent[0].kind, sent[0].packet_type),
        (2, PACKET_TYPE_ENTITY_DESTROY)
    );
    assert_eq!(sent[0].data, [0, 0, 0, 42]);
    let destroy = sent[0].data.clone();

    reset(false, 20, &[]);
    assert!(process_snapshot(&wrap(18, &snapshot)));
    assert_eq!(network_replication_get_entity_count(), 1);
    assert_eq!(network_replication_get_owner(42), 5);
    let sent = take_sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(
        (sent[0].kind, sent[0].packet_type),
        (3, PACKET_TYPE_SNAPSHOT_ACK)
    );
    assert_eq!(sent[0].data, sequence.to_be_bytes());
    // An older sequence does not overwrite; a newer one does.
    let mut stale = snapshot.clone();
    stale[1..3].copy_from_slice(&sequence.wrapping_sub(1).to_be_bytes());
    stale[7 + 4..7 + 8].copy_from_slice(&99u32.to_be_bytes());
    assert!(process_snapshot(&wrap(18, &stale)));
    assert_eq!(network_replication_get_owner(42), 5);
    let mut fresh = stale.clone();
    fresh[1..3].copy_from_slice(&sequence.wrapping_add(1).to_be_bytes());
    assert!(process_snapshot(&wrap(18, &fresh)));
    assert_eq!(network_replication_get_owner(42), 99);

    // SAFETY: live buffers of those lengths.
    unsafe {
        assert!(!network_replication_process_destroy(destroy.as_ptr(), 4));
        let packet = wrap(7, &destroy);
        assert!(network_replication_process_destroy(
            packet.as_ptr(),
            packet.len() as u32
        ));
        assert!(!network_replication_process_destroy(
            packet.as_ptr(),
            packet.len() as u32
        ));
    }
    assert_eq!(network_replication_get_entity_count(), 0);
}

#[test]
fn malformed_snapshots_are_refused() {
    let _g = serial();
    reset(false, 20, &[]);
    let errors = net().logs[4];
    assert!(!process_snapshot(&wrap(18, &[1, 0, 1, 0, 0])));
    assert!(!process_snapshot(&wrap(17, &[1, 0, 1, 0, 0, 0, 0])));
    // A record cut short, a data size over 64, and a 65th record.
    let mut body = vec![0u8, 0, 9, 0, 0, 0, 0];
    body.extend_from_slice(&[0u8; 29]);
    assert!(!process_snapshot(&wrap(18, &body)));
    let mut body = vec![0u8, 0, 9, 0, 0, 0, 0];
    let mut record = [0u8; 30];
    record[28..30].copy_from_slice(&65u16.to_be_bytes());
    body.extend_from_slice(&record);
    assert!(!process_snapshot(&wrap(18, &body)));
    let mut body = vec![0u8, 0, 9, 0, 0, 0, 0];
    for id in 0..65u32 {
        let mut record = [0u8; 30];
        record[..4].copy_from_slice(&id.to_be_bytes());
        body.extend_from_slice(&record);
    }
    assert!(!process_snapshot(&wrap(18, &body)));
    assert_eq!(net().logs[4], errors + 5);
    assert_eq!(network_replication_get_entity_count(), 0);
    // SAFETY: null is refused before any read.
    assert!(!unsafe { network_replication_process_snapshot(core::ptr::null(), 100) });
    // A header-only snapshot is fine and acknowledged.
    assert!(process_snapshot(&wrap(18, &[0, 0, 5, 0, 0, 0, 0])));
    assert_eq!(take_sent().len(), 1);
}

#[test]
fn removal_moves_the_last_slot_and_its_versions() {
    let _g = serial();
    reset(true, 20, &[1]);
    network_replication_set_relevancy_distance(1e6);
    for id in [10, 20, 30] {
        network_replication_add_entity(id, false);
    }
    network_replication_update(1.0);
    let (sequence, _) = parse(&snapshots_to(&take_sent(), 1)[0]);
    network_replication_process_ack(1, sequence);
    network_replication_remove_entity(10);
    take_sent();
    // 30 moved into slot 0 with its acknowledged version: nothing to send.
    network_replication_update(1.0);
    assert!(take_sent().is_empty());
    update(30, 1, b"q");
    network_replication_update(1.0);
    let (_, records) = parse(&snapshots_to(&take_sent(), 1)[0]);
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].entity_id, 30);
}

#[test]
fn packets_hold_what_fits_and_rate_gates_ticks() {
    let _g = serial();
    reset(true, 4, &[2]);
    network_replication_set_relevancy_distance(1e6);
    for id in 0..30 {
        network_replication_add_entity(id, false);
        update(id, 1, &[7u8; 64]);
    }
    network_replication_update(0.2);
    assert!(take_sent().is_empty(), "0.2 s is under the 0.25 s interval");
    network_replication_update(0.1);
    let body = snapshots_to(&take_sent(), 2).remove(0);
    // 94-byte records after the 7-byte prefix, within 1384 bytes.
    assert_eq!(body.len(), 7 + 14 * 94);
    assert_eq!(parse(&body).1.len(), 14);

    // No clients: every tracking slot is released.
    net().clients.clear();
    network_replication_update(1.0);
    assert!(take_sent().is_empty());
    network_replication_set_replication_rate(0);
    net().clients = vec![2];
    network_replication_update(10.0);
    assert!(take_sent().is_empty());
}

#[test]
fn client_side_and_statistics() {
    let _g = serial();
    reset(false, 20, &[]);
    assert!(!network_replication_is_server());
    assert_eq!(network_replication_add_entity(1, true), 0);
    update(1, 1, b"x");
    network_replication_remove_entity(1);
    assert!(take_sent().is_empty());
    network_replication_set_compression_enabled(false);
    let (mut a, mut b, mut c, mut d) = (9u32, 9u32, 9u32, true);
    // SAFETY: writable locals, then nulls.
    unsafe {
        network_replication_get_statistics(&mut a, &mut b, &mut c, &mut d);
        network_replication_get_statistics(
            core::ptr::null_mut(),
            core::ptr::null_mut(),
            core::ptr::null_mut(),
            core::ptr::null_mut(),
        );
    }
    assert_eq!((a, b, c, d), (0, 0, 0, false));
    reset(true, 20, &[]);
    let warns = net().logs[3];
    update(5, 1, b"x");
    assert_eq!(net().logs[3], warns + 1);
    network_replication_add_entity(5, false);
    network_replication_clear_all_entities();
    assert_eq!(network_replication_get_entity_count(), 0);
}
