use super::*;
use std::net::UdpSocket;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// Callback events, `"state id old new"` or `"down id reason"`.
static EVENTS: Mutex<Vec<String>> = Mutex::new(Vec::new());
static SERIAL: Mutex<()> = Mutex::new(());

fn serial() -> MutexGuard<'static, ()> {
    let g = SERIAL.lock().unwrap_or_else(PoisonError::into_inner);
    events().clear();
    g
}

fn events() -> MutexGuard<'static, Vec<String>> {
    EVENTS.lock().unwrap_or_else(PoisonError::into_inner)
}

unsafe extern "C" fn on_state(id: ConnectionId, old: c_int, new: c_int, _: *mut c_void) {
    events().push(format!("state {id} {old} {new}"));
}

unsafe extern "C" fn on_down(id: ConnectionId, reason: *const c_char, _: *mut c_void) {
    // SAFETY: the manager passes a C string literal.
    let reason = unsafe { CStr::from_ptr(reason) }.to_string_lossy();
    events().push(format!("down {id} {reason}"));
}

/// A manager that frees itself.
struct Manager(*mut ConnectionManager);

impl Drop for Manager {
    fn drop(&mut self) {
        // SAFETY: created by connection_manager_create.
        unsafe { connection_manager_destroy(self.0) };
    }
}

fn manager(max: u16) -> Manager {
    let m = Manager(connection_manager_create(max));
    // SAFETY: a live manager.
    unsafe {
        connection_manager_set_state_change_callback(m.0, Some(on_state), ptr::null_mut());
        connection_manager_set_disconnection_callback(m.0, Some(on_down), ptr::null_mut());
    }
    m
}

fn connect(m: &Manager, address: &CStr, port: u16, timeout_ms: u32) -> ConnectionId {
    // SAFETY: a live manager and a C string.
    unsafe { connection_manager_connect(m.0, address.as_ptr(), port, timeout_ms) }
}

fn state(m: &Manager, id: ConnectionId) -> c_int {
    // SAFETY: a live manager.
    unsafe { connection_manager_get_state(m.0, id) }
}

fn info(m: &Manager, id: ConnectionId) -> ConnectionInfo {
    // SAFETY: ConnectionInfo is plain data.
    let mut info: ConnectionInfo = unsafe { zeroed() };
    // SAFETY: a live manager and an out pointer.
    assert_eq!(
        unsafe { connection_manager_get_info(m.0, id, &mut info) },
        0
    );
    info
}

#[allow(
    clippy::mut_from_ref,
    reason = "the manager is behind a raw pointer; tests are serial and hold one borrow at a time"
)]
fn conn(m: &Manager, id: ConnectionId) -> &mut Connection {
    // SAFETY: a live manager; the tests are single-threaded.
    let m = unsafe { &mut *m.0 };
    let i = find_connection(m, id).expect("connection");
    &mut m.connections[i]
}

fn raw() -> UdpSocket {
    let s = UdpSocket::bind("127.0.0.1:0").expect("bind");
    s.set_read_timeout(Some(Duration::from_millis(500)))
        .expect("timeout");
    s
}

/// Binds a connection's socket to a loopback port, as the parity driver
/// does (the manager never binds it, so nothing could reach it).
fn bind_connection(m: &Manager, id: ConnectionId) -> u16 {
    let fd = conn(m, id).socket;
    // SAFETY: sockaddr_in is plain data.
    let mut a: libc::sockaddr_in = unsafe { zeroed() };
    a.sin_family = libc::AF_INET as libc::sa_family_t;
    a.sin_addr.s_addr = u32::from_ne_bytes([127, 0, 0, 1]);
    let mut len = size_of::<libc::sockaddr_in>() as libc::socklen_t;
    // SAFETY: a live socket and an address of the length passed.
    unsafe {
        assert_eq!(libc::bind(fd, (&raw const a).cast(), len), 0);
        assert_eq!(libc::getsockname(fd, (&raw mut a).cast(), &mut len), 0);
    }
    u16::from_be(a.sin_port)
}

fn datagram(r#type: c_int, delivery: c_int, sequence: u32, size: u32, payload: &[u8]) -> Vec<u8> {
    let mut d = header(r#type as u16, delivery as u8, sequence, size).to_vec();
    d.extend_from_slice(payload);
    d
}

fn packet(data: &mut [u8], r#type: c_int, delivery: c_int) -> TransportPacket {
    TransportPacket {
        data: data.as_mut_ptr(),
        size: data.len(),
        r#type,
        delivery_type: delivery,
        sequence_number: 0,
        timestamp: zero_timespec(),
    }
}

fn send(m: &Manager, id: ConnectionId, p: &TransportPacket) -> c_int {
    // SAFETY: a live manager and packet.
    unsafe { connection_manager_send_packet(m.0, id, p) }
}

fn update(m: &Manager) {
    // SAFETY: a live manager.
    assert_eq!(unsafe { connection_manager_update(m.0, 0.016) }, 0);
}

/// Payload, type and delivery of each queued packet.
fn take(m: &Manager, id: ConnectionId) -> Vec<(Vec<u8>, c_int, c_int, u32)> {
    let mut packets = ptr::null_mut();
    let mut count = 7u32;
    // SAFETY: a live manager and out pointers.
    assert_eq!(
        unsafe { connection_manager_receive_packets(m.0, id, &mut packets, &mut count) },
        0
    );
    let mut out = Vec::new();
    for i in 0..count as usize {
        // SAFETY: `count` packets.
        let p = unsafe { &*packets.add(i) };
        // SAFETY: `size` bytes (or none).
        let data = if p.size == 0 {
            Vec::new()
        } else {
            unsafe { core::slice::from_raw_parts(p.data, p.size) }.to_vec()
        };
        out.push((data, p.r#type, p.delivery_type, p.sequence_number));
    }
    // SAFETY: from receive_packets.
    unsafe { connection_manager_free_packets(packets, count) };
    out
}

/// Updates until `id` has queued packets (loopback delivery may lag).
fn pump(m: &Manager, id: ConnectionId) -> Vec<(Vec<u8>, c_int, c_int, u32)> {
    for _ in 0..200 {
        update(m);
        let got = take(m, id);
        if !got.is_empty() {
            return got;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    Vec::new()
}

fn recv(s: &UdpSocket) -> Vec<u8> {
    let mut b = [0u8; 70000];
    let n = s.recv(&mut b).expect("datagram");
    b[..n].to_vec()
}

/// A connected connection whose peer is `peer`, and its own port.
fn connected(m: &Manager, peer: &UdpSocket) -> (ConnectionId, u16) {
    let id = connect(m, c"127.0.0.1", peer.local_addr().unwrap().port(), 5000);
    assert_ne!(id, 0);
    let port = bind_connection(m, id);
    peer.send_to(&datagram(3, 0, 1, 2, b"hi"), ("127.0.0.1", port))
        .unwrap();
    let got = pump(m, id);
    assert_eq!(got, vec![(b"hi".to_vec(), 3, 0, 1)]);
    assert_eq!(state(m, id), CONNECTION_CONNECTED);
    (id, port)
}

#[test]
fn null_and_defaults() {
    let _g = serial();
    let m = manager(0);
    let mut stats = ConnectionStats::default();
    // SAFETY: null and live pointers, as each call allows.
    unsafe {
        assert_eq!(connection_manager_get_statistics(m.0, &mut stats), 0);
        assert_eq!((stats.total_connections, stats.active_connections), (32, 0));
        assert_eq!(
            connection_manager_get_statistics(ptr::null_mut(), &mut stats),
            -1
        );
        assert_eq!(connection_manager_get_statistics(m.0, ptr::null_mut()), -1);
        assert_eq!(connection_manager_update(ptr::null_mut(), 0.0), -1);
        assert!(!connection_manager_is_server(ptr::null_mut()));
        assert!(!connection_manager_is_server(m.0));
        assert_eq!(
            connection_manager_connect(ptr::null_mut(), c"127.0.0.1".as_ptr(), 9, 1),
            0
        );
        assert_eq!(connection_manager_connect(m.0, ptr::null(), 9, 1), 0);
        assert_eq!(connection_manager_disconnect(ptr::null_mut(), 1), -1);
        assert_eq!(
            connection_manager_get_state(ptr::null_mut(), 1),
            CONNECTION_DISCONNECTED
        );
        assert_eq!(
            connection_manager_get_state(m.0, 0),
            CONNECTION_DISCONNECTED
        );
        connection_manager_destroy(ptr::null_mut());
        connection_manager_free_packet(ptr::null_mut());
        connection_manager_free_packets(ptr::null_mut(), 3);
    }
}

#[test]
fn connect_info_capacity_and_reuse() {
    let _g = serial();
    let m = manager(2);
    assert_eq!(connect(&m, c"not-an-ip", 9, 1000), 0);
    assert_eq!(connect(&m, c"999.1.1.1", 9, 1000), 0);
    let first = connect(&m, c"127.0.0.1", 9, 0);
    let second = connect(&m, c"192.168.1.50", 24444, 5000);
    assert_eq!((first, second), (1, 2));
    assert_eq!(connect(&m, c"127.0.0.1", 11, 5000), 0);
    assert_eq!(state(&m, first), CONNECTION_CONNECTING);
    let i = info(&m, second);
    // SAFETY: points into the manager.
    let text = unsafe { CStr::from_ptr(i.remote_address) };
    assert_eq!(
        (text, i.remote_port, i.state),
        (c"192.168.1.50", 24444, CONNECTION_CONNECTING)
    );
    assert_eq!(conn(&m, first).timeout_ms, DEFAULT_TIMEOUT_MS);
    // SAFETY: live manager, null out pointer.
    unsafe {
        assert_eq!(connection_manager_get_info(m.0, first, ptr::null_mut()), -1);
        let mut i: ConnectionInfo = zeroed();
        assert_eq!(connection_manager_get_info(m.0, 0, &mut i), -2);
        assert_eq!(connection_manager_disconnect(m.0, 99999), -2);
    }

    // Disconnect frees the slot without resetting it.
    conn(&m, first).packets_sent = 41;
    // SAFETY: a live manager.
    assert_eq!(unsafe { connection_manager_disconnect(m.0, first) }, 0);
    assert_eq!(state(&m, first), CONNECTION_DISCONNECTED);
    // SAFETY: a live manager.
    assert_eq!(unsafe { connection_manager_disconnect(m.0, first) }, -2);
    let reused = connect(&m, c"127.0.0.1", 12, 5000);
    assert_eq!(reused, 3);
    assert_eq!(info(&m, reused).packets_sent, 41);
    assert_eq!(
        *events(),
        [
            "state 1 0 1",
            "state 2 0 1",
            "state 1 1 0",
            "down 1 Manual disconnect",
            "state 3 0 1"
        ]
    );
}

#[test]
fn send_rejected_until_connected() {
    let _g = serial();
    let m = manager(1);
    let id = connect(&m, c"127.0.0.1", 9, 5000);
    let mut data = *b"abcd";
    let p = packet(&mut data, 3, 0);
    // SAFETY: null pointers where allowed.
    unsafe {
        assert_eq!(connection_manager_send_packet(ptr::null_mut(), id, &p), -1);
        assert_eq!(connection_manager_send_packet(m.0, id, ptr::null()), -1);
        let mut packets = ptr::null_mut();
        let mut count = 0;
        assert_eq!(
            connection_manager_receive_packets(m.0, id, ptr::null_mut(), &mut count),
            -1
        );
        assert_eq!(
            connection_manager_receive_packets(m.0, 77, &mut packets, &mut count),
            -2
        );
    }
    assert_eq!(send(&m, id, &p), -2);
    assert!(take(&m, id).is_empty());
    // Nothing can reach an unbound socket, so it stays connecting.
    update(&m);
    assert_eq!(state(&m, id), CONNECTION_CONNECTING);
}

#[test]
fn wire_format_ack_and_filtering() {
    let _g = serial();
    let m = manager(2);
    let peer = raw();
    let (id, port) = connected(&m, &peer);
    let to = ("127.0.0.1", port);

    // Unreliable send: a header datagram, then the data.
    let mut data = *b"payload!";
    assert_eq!(send(&m, id, &packet(&mut data, 4, 0)), 0);
    let h = recv(&peer);
    assert_eq!(h, header(4, 0, 1, 8));
    assert_eq!(recv(&peer), b"payload!");
    let i = info(&m, id);
    assert_eq!(
        (i.packets_sent, i.bytes_sent, i.packets_received),
        (1, 24, 1)
    );

    // Reliable send: stored until acked.
    assert_eq!(send(&m, id, &packet(&mut data, 5, 1)), 0);
    assert_eq!(recv(&peer), header(5, 1, 2, 8));
    recv(&peer);
    assert!(conn(&m, id).reliable_buffer[2].active);

    // An ack for sequence 2 frees the slot and measures the RTT.
    let mut ack = Vec::new();
    ack.extend_from_slice(&2u32.to_ne_bytes());
    ack.extend_from_slice(&0u32.to_ne_bytes());
    peer.send_to(&datagram(PACKET_TYPE_ACK, 0, 2, 8, &ack), to)
        .unwrap();
    for _ in 0..200 {
        update(&m);
        if !conn(&m, id).reliable_buffer[2].active {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(!conn(&m, id).reliable_buffer[2].active);
    assert!(conn(&m, id).latency_ms >= 0.0);

    // Sequence 5 reliable: queued and acked straight away.
    peer.send_to(&datagram(6, 1, 5, 3, b"abc"), to).unwrap();
    assert_eq!(pump(&m, id), vec![(b"abc".to_vec(), 6, 1, 5)]);
    let ack_header = recv(&peer);
    assert_eq!(ack_header, header(PACKET_TYPE_ACK as u16, 0, 3, 8));
    let ack_payload = recv(&peer);
    assert_eq!(&ack_payload[..4], &5u32.to_ne_bytes());
    // Bits after 1, 2 and 5: 2 and 1 are 3 and 4 behind, and the bit C
    // sets on each jump (`1 << (shift - 1)`) marks 4.
    assert_eq!(&ack_payload[4..], &0b11100u32.to_ne_bytes());
    let c = conn(&m, id);
    assert_eq!((c.remote_sequence_number, c.ack_bits), (5, 0b11100));

    // Duplicates, sequenced stale packets and the current sequence drop.
    peer.send_to(&datagram(6, 0, 5, 1, b"x"), to).unwrap();
    peer.send_to(&datagram(6, 2, 4, 1, b"y"), to).unwrap();
    // Old but unseen: accepted and its bit set.
    peer.send_to(&datagram(7, 0, 4, 1, b"z"), to).unwrap();
    assert_eq!(pump(&m, id), vec![(b"z".to_vec(), 7, 0, 4)]);
    peer.send_to(&datagram(7, 0, 4, 1, b"z"), to).unwrap();
    // Too short to be a header: skipped.
    peer.send_to(b"short", to).unwrap();
    // A size field over 64 KiB: skipped.
    peer.send_to(&datagram(7, 0, 9, 70000, b"big"), to).unwrap();
    // A jump of 32 or more clears the bits.
    peer.send_to(&datagram(8, 0, 40, 1, b"w"), to).unwrap();
    assert_eq!(pump(&m, id), vec![(b"w".to_vec(), 8, 0, 40)]);
    let c = conn(&m, id);
    assert_eq!((c.remote_sequence_number, c.ack_bits), (40, 0));
    assert_eq!(c.packet_loss, 1.0);
}

#[test]
fn fragments_out_and_in() {
    let _g = serial();
    let m = manager(1);
    let peer = raw();
    let (id, port) = connected(&m, &peer);
    let mut big: Vec<u8> = (0..2500u32).map(|i| (i % 251) as u8).collect();
    assert_eq!(send(&m, id, &packet(&mut big, 9, 0)), 0);
    let mut joined = Vec::new();
    for i in 0..3u16 {
        let h = recv(&peer);
        let size = if i < 2 { 1034 } else { 462 };
        assert_eq!(
            h,
            header(PACKET_TYPE_FRAGMENT as u16, 0, 1 + u32::from(i), size)
        );
        let d = recv(&peer);
        assert_eq!(u32_at(&d, 0), 0);
        assert_eq!((u16_at(&d, 4), u16_at(&d, 6), u16_at(&d, 8)), (i, 3, 9));
        joined.extend_from_slice(&d[10..]);
    }
    assert_eq!(joined, big);
    let mut stats = ConnectionStats::default();
    // SAFETY: a live manager.
    unsafe { connection_manager_get_statistics(m.0, &mut stats) };
    assert_eq!(
        (
            stats.total_bytes_sent,
            stats.total_packets_sent,
            stats.active_connections
        ),
        (2500, 1, 1)
    );

    // Two fragments in, out of order, reassemble into one packet.
    let frag = |index: u16, body: &[u8]| {
        let mut f = Vec::new();
        f.extend_from_slice(&77u32.to_ne_bytes());
        f.extend_from_slice(&index.to_ne_bytes());
        f.extend_from_slice(&2u16.to_ne_bytes());
        f.extend_from_slice(&12u16.to_ne_bytes());
        f.extend_from_slice(body);
        f
    };
    let to = ("127.0.0.1", port);
    let second = frag(1, b"tail");
    peer.send_to(
        &datagram(PACKET_TYPE_FRAGMENT, 0, 3, second.len() as u32, &second),
        to,
    )
    .unwrap();
    let first = frag(0, &[b'h'; 1024]);
    peer.send_to(
        &datagram(PACKET_TYPE_FRAGMENT, 0, 2, first.len() as u32, &first),
        to,
    )
    .unwrap();
    let got = pump(&m, id);
    assert_eq!(got.len(), 1);
    let mut want = vec![b'h'; 1024];
    want.extend_from_slice(b"tail");
    assert_eq!(got[0], (want, 12, 0, 0));
}

#[test]
fn timeout_bandwidth_and_resend() {
    let _g = serial();
    let m = manager(2);
    let peer = raw();
    let (id, _) = connected(&m, &peer);

    // 10 bytes a second cannot carry 100 bytes now.
    // SAFETY: a live manager.
    unsafe { connection_manager_set_bandwidth_limit(m.0, id, 10) };
    let mut data = [1u8; 100];
    assert_eq!(send(&m, id, &packet(&mut data, 3, 0)), -4);
    // SAFETY: a live manager.
    unsafe { connection_manager_set_bandwidth_limit(m.0, id, 0) };

    // An unacked reliable packet goes out again after 100 ms.
    assert_eq!(send(&m, id, &packet(&mut data[..4], 3, 1)), 0);
    recv(&peer);
    recv(&peer);
    std::thread::sleep(Duration::from_millis(120));
    update(&m);
    assert_eq!(recv(&peer), header(3, 1, 1, 4));
    assert_eq!(recv(&peer), [1; 4]);
    assert_eq!(conn(&m, id).reliable_buffer[1].resend_count, 1);

    // A 1 ms timeout: disconnected, but the slot keeps its id.
    let short = connect(&m, c"127.0.0.1", 9, 1);
    std::thread::sleep(Duration::from_millis(5));
    events().clear();
    update(&m);
    assert_eq!(state(&m, short), CONNECTION_DISCONNECTED);
    assert_eq!(
        *events(),
        [
            format!("state {short} 1 0"),
            format!("down {short} Timeout")
        ]
    );
    assert_eq!(connect(&m, c"127.0.0.1", 9, 1), 0);
}

#[test]
fn server_bind() {
    let _g = serial();
    let m = manager(1);
    let busy = raw();
    // SAFETY: a live manager and C strings.
    unsafe {
        assert_eq!(
            connection_manager_create_server(ptr::null_mut(), c"127.0.0.1".as_ptr(), 0),
            -1
        );
        assert_eq!(connection_manager_create_server(m.0, ptr::null(), 0), -1);
        assert_eq!(
            connection_manager_create_server(m.0, c"nope".as_ptr(), 0),
            -3
        );
        let port = busy.local_addr().unwrap().port();
        assert_eq!(
            connection_manager_create_server(m.0, c"127.0.0.1".as_ptr(), port),
            -4
        );
        assert!(!connection_manager_is_server(m.0));
        assert_eq!(
            connection_manager_create_server(m.0, c"127.0.0.1".as_ptr(), 0),
            0
        );
        assert!(connection_manager_is_server(m.0));
        assert_eq!(connection_manager_shutdown_server(m.0), 0);
        assert!(!connection_manager_is_server(m.0));
        assert_eq!(connection_manager_shutdown_server(ptr::null_mut()), -1);
    }
}

#[test]
fn double_to_int_matches_the_hardware() {
    assert_eq!(c_double_to_i32(12.9), 12);
    assert_eq!(c_double_to_i32(-3.5), -3);
    #[cfg(target_arch = "x86_64")]
    assert_eq!(c_double_to_i32(3e9), i32::MIN);
    #[cfg(target_arch = "aarch64")]
    assert_eq!(c_double_to_i32(3e9), i32::MAX);
}

#[test]
fn payload_length_must_match_the_declared_size() {
    // C drops a datagram whose payload differs from its header's size field
    // (#581): one declaring less would overflow the packet buffer.
    let _g = serial();
    let m = manager(1);
    let peer = raw();
    let (id, port) = connected(&m, &peer);
    let to = ("127.0.0.1", port);
    let before = info(&m, id).bytes_received;
    peer.send_to(&datagram(7, 0, 2, 1, b"long"), to).unwrap();
    peer.send_to(&datagram(7, 0, 3, 9, b"short"), to).unwrap();
    peer.send_to(&datagram(PACKET_TYPE_ACK, 0, 4, 4, &[0; 8]), to)
        .unwrap();
    // A matching datagram after them proves the others were read and dropped.
    peer.send_to(&datagram(7, 0, 5, 2, b"ok"), to).unwrap();
    assert_eq!(pump(&m, id), vec![(b"ok".to_vec(), 7, 0, 5)]);
    let c = conn(&m, id);
    assert_eq!((c.remote_sequence_number, c.ack_bits), (5, 0b11000));
    assert_eq!(
        info(&m, id).bytes_received,
        before + (PACKET_HEADER_SIZE as u32) + 2
    );
}
