//! Port of `tests/entity_replication_test.c`. One #[test] runs the three C
//! test functions in order, because they check the process-wide "latest
//! system" pointer.

use super::*;
use core::ffi::c_void;

const TRANSFORM: u32 = 1 << 0;
const PHYSICS: u32 = 1 << 1;
const RENDER: u32 = 1 << 2;
const AUDIO: u32 = 1 << 3;
const AI: u32 = 1 << 4;
const CUSTOM: u32 = 1 << 5;

/// A C `Vec3`: 16 bytes, x y z then padding.
#[repr(C, align(16))]
struct Vec3([f32; 4]);

fn v3(x: f32, y: f32, z: f32) -> Vec3 {
    Vec3([x, y, z, 0.0])
}

fn p(v: &Vec3) -> *const f32 {
    v.0.as_ptr()
}

struct Parsed {
    id: u32,
    data: Vec<u8>,
}

/// Packet layout written by replication_generate_update_packet.
fn parse(buf: &[u8]) -> (u32, Vec<Parsed>) {
    let count = u32::from_ne_bytes(buf[..4].try_into().unwrap());
    let mut out = Vec::new();
    let mut o = 4;
    while (out.len() as u32) < count && o + 8 <= buf.len() {
        let id = u32::from_ne_bytes([buf[o], buf[o + 1], buf[o + 2], 0]);
        let n = u32::from_ne_bytes(buf[o + 4..o + 8].try_into().unwrap()) as usize;
        o += 8;
        assert!(n <= 256 && o + n <= buf.len());
        out.push(Parsed {
            id,
            data: buf[o..o + n].to_vec(),
        });
        o += n;
    }
    (count, out)
}

unsafe fn stats(s: *mut ReplicationSystem) -> (u32, u32, u32) {
    let (mut a, mut b, mut c) = (99, 99, 99);
    // SAFETY: live system, writable outputs.
    unsafe { replication_get_stats(s, &raw mut a, &raw mut b, &raw mut c, ptr::null_mut()) };
    (a, b, c)
}

unsafe fn replicate(s: *mut ReplicationSystem, max: u32, reference: Option<&Vec3>) -> Vec<u32> {
    let mut ids = [0u32; 8];
    // SAFETY: `ids` has room for 8 >= max.
    let n = unsafe {
        replication_get_entities_to_replicate(
            s,
            ids.as_mut_ptr(),
            max,
            reference.map_or(ptr::null(), p),
        )
    };
    ids[..n as usize].to_vec()
}

unsafe fn owners(s: *mut ReplicationSystem, owner: u32, max: u32) -> Vec<u32> {
    let mut ids = [0u32; 8];
    // SAFETY: as above.
    let n = unsafe { replication_find_entities_by_owner(s, owner, ids.as_mut_ptr(), max) };
    ids[..n as usize].to_vec()
}

unsafe fn update(s: *mut ReplicationSystem, id: u32, data: &[u8]) -> bool {
    // SAFETY: `data` holds data.len() bytes.
    unsafe { replication_update_entity(s, id, data.as_ptr().cast(), data.len() as u32) }
}

unsafe fn generate(s: *mut ReplicationSystem, cap: usize) -> Vec<u8> {
    let mut buf = vec![0u8; cap];
    // SAFETY: `buf` holds `cap` bytes.
    let n = unsafe { replication_generate_update_packet(s, buf.as_mut_ptr().cast(), cap as u32) };
    buf.truncate(n as usize);
    buf
}

unsafe fn create_and_lifecycle() {
    // SAFETY: systems created and destroyed here.
    unsafe {
        assert!(replication_get_system().is_null());
        assert!(replication_create(0).is_null());
        assert!(replication_create(4097).is_null());
        assert!(
            replication_get_system().is_null(),
            "failed create leaves global"
        );

        let s = replication_create(2);
        assert!(!s.is_null());
        assert_eq!(replication_get_system(), s);
        assert_eq!(stats(s), (0, 0, 0));
        replication_get_stats(
            ptr::null(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
        );
        replication_update(ptr::null_mut(), 1.0);
        replication_destroy(ptr::null_mut());

        let payload = b"spawn\0";
        let a = replication_spawn_entity(s, TRANSFORM, 7);
        let b = replication_spawn_entity(s, PHYSICS, 7);
        assert_eq!((a, b), (1, 2));
        assert_eq!(replication_spawn_entity(s, RENDER, 9), 0, "full");
        assert!(update(s, a, payload));
        assert!(!update(s, 0, &payload[..4]));
        assert!(!update(s, 3, &payload[..4]));
        assert!(replication_despawn_entity(s, a));
        assert!(!replication_despawn_entity(s, a));
        assert!(!update(s, a, &payload[..4]));
        assert_eq!(replication_spawn_entity(s, RENDER, 9), 1, "slot reused");
        assert_eq!(stats(s).0, 2);

        let full = replication_create(1);
        assert_eq!(replication_get_system(), full);
        replication_destroy(full);
        assert!(
            replication_get_system().is_null(),
            "destroy clears matching global"
        );
        replication_destroy(s);
    }
}

unsafe fn priority_and_relevancy() {
    // SAFETY: system created and destroyed here.
    unsafe {
        let s = replication_create(4);
        let origin = v3(0.0, 0.0, 0.0);
        let near_edge = v3(100.0, 0.0, 0.0);
        let far = v3(50.0, 0.0, 0.0);
        assert!(!replication_set_relevancy_distance(ptr::null_mut(), 10.0));
        assert!(!replication_set_reference_position(
            ptr::null_mut(),
            p(&origin)
        ));
        assert!(!replication_set_reference_position(s, ptr::null()));
        assert!(replication_set_reference_position(s, p(&origin)));
        assert!(replication_set_relevancy_distance(s, 100.0));

        let id1 = replication_spawn_entity(s, TRANSFORM, 7);
        let id2 = replication_spawn_entity(s, AI, 7);
        let id3 = replication_spawn_entity(s, AUDIO, 3);
        assert_eq!((id1, id2, id3), (1, 2, 3));
        assert!(replication_set_entity_priority(s, id1, 1));
        assert!(replication_set_entity_priority(s, id2, 10));
        assert!(replication_set_entity_priority(s, id3, 5));
        assert!(!replication_set_entity_priority(s, 0, 1));

        assert_eq!(replicate(s, 4, Some(&origin)), [id2, id3, id1]);
        assert_eq!(replicate(s, 1, Some(&origin)), [id2]);
        assert_eq!(
            replicate(s, 4, Some(&near_edge)).len(),
            3,
            "limit is inclusive"
        );
        assert!(replication_set_relevancy_distance(s, 10.0));
        assert!(replicate(s, 4, Some(&far)).is_empty());
        assert_eq!(
            replicate(s, 4, None).len(),
            3,
            "NULL reference skips culling"
        );
        assert!(replication_set_relevancy_distance(s, 0.0));
        assert_eq!(
            replicate(s, 4, Some(&far)).len(),
            3,
            "non-positive distance keeps all"
        );
        assert!(replication_set_relevancy_distance(s, 100.0));

        assert!(replication_set_entity_dormant(s, id2, true));
        assert_eq!(replicate(s, 4, Some(&origin)), [id3, id1]);
        assert!(replication_set_entity_dormant(s, id2, false));
        assert_eq!(replicate(s, 4, Some(&origin))[0], id2);

        let mut ids = [0u32; 4];
        assert_eq!(
            replication_get_entities_to_replicate(ptr::null_mut(), ids.as_mut_ptr(), 4, p(&origin)),
            0
        );
        assert_eq!(
            replication_get_entities_to_replicate(s, ptr::null_mut(), 4, p(&origin)),
            0
        );
        assert_eq!(
            replication_get_entities_to_replicate(s, ids.as_mut_ptr(), 0, p(&origin)),
            0
        );

        assert_eq!(owners(s, 7, 4), [id1, id2]);
        assert_eq!(owners(s, 7, 1), [id1]);
        assert_eq!(owners(s, 3, 4), [id3]);
        assert!(owners(s, 1, 4).is_empty());
        assert_eq!(
            replication_find_entities_by_owner(ptr::null_mut(), 7, ids.as_mut_ptr(), 4),
            0
        );

        replication_update(s, 0.016);
        replication_destroy(s);
    }
}

unsafe fn delta_packets() {
    // SAFETY: systems created and destroyed here.
    unsafe {
        let server = replication_create(4);
        let client = replication_create(4);
        assert_eq!(generate(server, 128).len(), 4, "empty packet is the count");
        assert_eq!(stats(server), (0, 4, 0));
        let mut packet = [0u8; 128];
        assert_eq!(
            replication_generate_update_packet(server, packet.as_mut_ptr().cast(), 7),
            0
        );
        assert_eq!(
            replication_generate_update_packet(ptr::null_mut(), packet.as_mut_ptr().cast(), 32),
            0
        );
        assert!(!replication_process_update_packet(
            server,
            packet.as_ptr().cast::<c_void>(),
            3
        ));
        assert!(!replication_process_update_packet(
            ptr::null_mut(),
            packet.as_ptr().cast::<c_void>(),
            4
        ));

        replication_reset_stats(server);
        assert_eq!(stats(server).1, 0);
        assert_eq!(stats(server).2, 0);

        let first = b"DELTA-1\0";
        let second = b"DELTA-2-xyz\0";
        let id = replication_spawn_entity(server, TRANSFORM | CUSTOM, 11);
        assert!(update(server, id, first));
        let pk = generate(server, 128);
        let (count, parsed) = parse(&pk);
        assert_eq!((count, parsed.len()), (1, 1));
        assert_eq!(
            (parsed[0].id, parsed[0].data.as_slice()),
            (id, first.as_slice())
        );

        assert!(replication_set_entity_dormant(server, id, true));
        let (count, parsed) = parse(&generate(server, 128));
        assert_eq!(
            (count, parsed.len()),
            (1, 0),
            "dormant entity omitted from the body"
        );
        assert!(replication_set_entity_dormant(server, id, false));

        let pk = generate(server, 128);
        assert_eq!(replication_spawn_entity(client, TRANSFORM, 11), id);
        assert!(replication_process_update_packet(
            client,
            pk.as_ptr().cast(),
            pk.len() as u32
        ));
        assert_eq!(
            generate(client, 128),
            pk,
            "processed state regenerates the same packet"
        );

        assert!(update(server, id, second));
        let pk = generate(server, 128);
        assert!(replication_process_update_packet(
            client,
            pk.as_ptr().cast(),
            pk.len() as u32
        ));
        let (_, parsed) = parse(&generate(client, 128));
        assert_eq!(parsed[0].data.as_slice(), second.as_slice());

        let (active, bytes, packets) = stats(server);
        assert_eq!((active, packets), (1, 3));
        assert!(bytes > 0);

        assert!(replication_despawn_entity(server, id));
        let pk = generate(server, 128);
        assert_eq!(pk.len(), 4);
        assert_eq!(parse(&pk).0, 0);

        replication_destroy(client);
        replication_destroy(server);
        assert!(replication_get_system().is_null());
    }
}

#[test]
fn entity_replication_c_test_port() {
    // SAFETY: the three steps run in order on one thread.
    unsafe {
        create_and_lifecycle();
        priority_and_relevancy();
        delta_packets();
    }
}

#[test]
fn sorting_an_empty_queue_is_a_no_op() {
    let mut s = ReplicationSystem {
        entities: vec![ReplicatedEntity::ZERO; 2],
        max_entities: 2,
        active_count: 0,
        bytes_sent: 0,
        packets_sent: 0,
        entities_replicated: 0,
        relevancy_distance: RELEVANCY_DISTANCE,
        reference_position: [0.0; 3],
        priority_queue: vec![0; MAX_ENTITIES as usize],
        queue_size: 0,
    };
    s.sort_queue();
    assert_eq!(s.queue_size, 0);
}
