//! Loopback tests: the manager against plain UDP sockets that play the
//! other side.

use super::*;
use crate::test_stubs::{logs, serial};
use std::net::{SocketAddr, UdpSocket};
use std::time::Duration;

/// Stops whatever an earlier test left running.
fn reset() {
    network_server_stop();
    network_client_disconnect();
    logs().clear();
}

/// The port the manager's socket is bound to.
fn manager_port() -> u16 {
    // SAFETY: a live socket while the manager runs.
    let fd = unsafe { (*(*g()).socket).handle };
    // SAFETY: zero is a valid sockaddr_storage; the length matches.
    unsafe {
        let mut addr: libc::sockaddr_storage = zeroed();
        let mut len = core::mem::size_of::<libc::sockaddr_storage>() as libc::socklen_t;
        assert_eq!(
            libc::getsockname(fd, (&raw mut addr).cast(), &raw mut len),
            0
        );
        if c_int::from(addr.ss_family) == libc::AF_INET6 {
            u16::from_be((*(&raw const addr).cast::<libc::sockaddr_in6>()).sin6_port)
        } else {
            u16::from_be((*(&raw const addr).cast::<libc::sockaddr_in>()).sin_port)
        }
    }
}

fn raw() -> UdpSocket {
    let s = UdpSocket::bind("127.0.0.1:0").unwrap();
    s.set_read_timeout(Some(Duration::from_millis(500)))
        .unwrap();
    s
}

fn recv(s: &UdpSocket) -> (Vec<u8>, SocketAddr) {
    let mut buf = [0u8; 2048];
    let (n, from) = s.recv_from(&mut buf).expect("a datagram");
    (buf[..n].to_vec(), from)
}

fn nothing_waiting(s: &UdpSocket) -> bool {
    s.set_nonblocking(true).unwrap();
    let mut buf = [0u8; 2048];
    let none = s.recv_from(&mut buf).is_err();
    s.set_nonblocking(false).unwrap();
    none
}

/// A finalized packet of `packet_type` with the given strings and u32s.
fn packet(packet_type: c_int, strings: &[&core::ffi::CStr], u32s: &[u32]) -> Vec<u8> {
    let mut p = Packet::ZERO;
    // SAFETY: a live packet and NUL-terminated strings.
    unsafe {
        packet_init_write(&raw mut p, packet_type as u8, 0);
        for s in strings {
            packet_write_string(&raw mut p, s.as_ptr());
        }
        for &v in u32s {
            packet_write_u32(&raw mut p, v);
        }
        let n = packet_finalize(&raw mut p);
        p.buffer[..usize::from(n)].to_vec()
    }
}

/// Runs `network_update(0)` until `done` holds (loopback is quick, but not
/// always done when `send_to` returns on every OS).
fn pump_until(mut done: impl FnMut() -> bool) {
    for _ in 0..200 {
        assert_eq!(network_update(0.0), 0);
        if done() {
            return;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    panic!("condition not reached");
}

fn to_server(s: &UdpSocket, bytes: &[u8]) {
    s.send_to(bytes, ("127.0.0.1", manager_port())).unwrap();
}

/// Sends CONNECT and returns (client id, success) from the AUTH_RESPONSE.
fn connect(s: &UdpSocket, name: &core::ffi::CStr) -> (u32, u8) {
    to_server(s, &packet(PACKET_TYPE_CONNECT, &[name], &[]));
    let mut got = None;
    s.set_nonblocking(true).unwrap();
    pump_until(|| {
        let mut buf = [0u8; 2048];
        if let Ok((n, _)) = s.recv_from(&mut buf) {
            got = Some(buf[..n].to_vec());
        }
        got.is_some()
    });
    s.set_nonblocking(false).unwrap();
    let r = got.unwrap();
    assert_eq!(c_int::from(r[4]), PACKET_TYPE_AUTH_RESPONSE);
    (u32::from_be_bytes([r[16], r[17], r[18], r[19]]), r[20])
}

fn logged(text: &str) -> bool {
    logs().iter().any(|(_, f)| f == text)
}

#[test]
fn utilities() {
    assert!(unsafe { network_is_valid_address(c"127.0.0.1".as_ptr()) });
    assert!(unsafe { network_is_valid_address(c"::1".as_ptr()) });
    assert!(!unsafe { network_is_valid_address(c"not an address".as_ptr()) });
    // inet_addr's error value is also the broadcast address.
    assert!(!unsafe { network_is_valid_address(c"255.255.255.255".as_ptr()) });
    assert!(!unsafe { network_is_valid_address(ptr::null()) });
    assert!(!network_is_valid_port(0));
    assert!(network_is_valid_port(1) && network_is_valid_port(65535));
    assert_eq!(network_get_local_ip().to_ne_bytes(), [127, 0, 0, 1]);
    assert!(!network_get_error_string(0).is_null());
}

#[test]
fn server_handshake_sends_and_disconnect() {
    let _s = serial();
    reset();
    assert_eq!(
        unsafe { network_server_send_to_client(1, 3, ptr::null(), 0) },
        -1
    );
    assert_eq!(
        unsafe { network_server_start(c"s".as_ptr(), 0, 8, ptr::null()) },
        0
    );
    assert_eq!(
        unsafe { network_server_start(c"s".as_ptr(), 0, 8, ptr::null()) },
        -1
    );
    assert!(logged("Network server already running"));
    assert_eq!(unsafe { network_server_broadcast(3, ptr::null(), 0) }, -1);

    let a = raw();
    assert_eq!(connect(&a, c"alice"), (1, 1));
    // A repeated CONNECT keeps the slot.
    assert_eq!(connect(&a, c"alice"), (1, 1));
    assert_eq!(network_server_get_client_count(), 1);
    let b = raw();
    assert_eq!(connect(&b, c"bob"), (2, 1));
    let mut ids = [0u32; 4];
    assert_eq!(
        unsafe { network_server_get_clients(ids.as_mut_ptr(), 4) },
        2
    );
    assert_eq!(&ids[..2], &[1, 2]);
    assert_eq!(
        unsafe { network_server_get_clients(ids.as_mut_ptr(), 1) },
        1
    );
    assert_eq!(unsafe { network_server_get_clients(ptr::null_mut(), 4) }, 0);

    // Two sends to one client: sequence 0, then 1.
    for seq in 0u16..2 {
        assert_eq!(
            unsafe { network_server_send_to_client(1, 3, b"hi".as_ptr().cast(), 2) },
            0
        );
        let (d, _) = recv(&a);
        assert_eq!(d[4], 3);
        assert_eq!(u16::from_ne_bytes([d[6], d[7]]), seq);
        assert_eq!(&d[16..], b"hi");
    }
    assert_eq!(
        unsafe { network_server_send_to_client(99, 3, b"x".as_ptr().cast(), 1) },
        -1
    );
    assert!(logged("Client %u not found"));

    // A payload larger than one packet goes as fragments.
    let big: Vec<u8> = (0..3000u32).map(|i| (i * 7 % 251) as u8).collect();
    assert_eq!(
        unsafe { network_server_send_to_client(2, 3, big.as_ptr().cast(), big.len()) },
        0
    );
    // 3000 bytes at 1374 per fragment: three.
    for _ in 0..3 {
        let (d, _) = recv(&b);
        assert_ne!(d[5] & NET_PACKET_FLAG_FRAGMENT, 0);
    }
    assert!(nothing_waiting(&b));

    assert_eq!(
        unsafe { network_server_broadcast(3, b"x".as_ptr().cast(), 1) },
        0
    );
    assert_eq!(recv(&a).0[16..], *b"x");
    assert_eq!(recv(&b).0[16..], *b"x");

    let before = stats();
    assert!(before.packets_sent >= 6 && before.packets_received >= 3);

    to_server(&a, &packet(PACKET_TYPE_DISCONNECT, &[], &[1]));
    pump_until(|| network_server_get_client_count() == 1);
    assert!(logged("Client disconnected: %s (ID: %u)"));

    assert_eq!(network_server_stop(), 0);
    // The remaining client is told.
    let (d, _) = recv(&b);
    assert_eq!(c_int::from(d[4]), PACKET_TYPE_DISCONNECT);
    assert_eq!(network_server_stop(), -1);
    assert_eq!(network_update(0.0), -1);
    // The count is not reset by stop, as in C.
    assert_eq!(network_server_get_client_count(), 1);
}

#[test]
fn server_caps_slots_per_address_and_drops_reassembled_junk() {
    let _s = serial();
    reset();
    assert_eq!(
        unsafe { network_server_start(c"s".as_ptr(), 0, 8, ptr::null()) },
        0
    );
    let socks: Vec<UdpSocket> = (0..5).map(|_| raw()).collect();
    for (i, s) in socks.iter().take(4).enumerate() {
        assert_eq!(connect(s, c"p"), (i as u32 + 1, 1));
    }
    assert_eq!(connect(&socks[4], c"p"), (0, 0));
    assert!(logged(
        "Refusing CONNECT: %u slots already held by that address"
    ));
    assert_eq!(network_server_get_client_count(), 4);

    // A reassembled body too large for one packet, of a type the server
    // does not take that way, is dropped with a warning.
    let big = vec![9u8; 2000];
    let mut frags = vec![Packet::ZERO; MAX_FRAGMENTS];
    let count = unsafe {
        packet_fragment_data(
            big.as_ptr().cast(),
            2000,
            3,
            0,
            frags.as_mut_ptr(),
            MAX_FRAGMENTS as u16,
        )
    };
    assert_eq!(count, 2);
    for f in frags.iter().take(2) {
        to_server(&socks[0], &f.buffer[..usize::from(f.length)]);
    }
    pump_until(|| logged("Dropping reassembled packet type %u of %u bytes"));
    assert_eq!(network_server_stop(), 0);
}

#[test]
fn server_heartbeats_and_times_out_silent_clients() {
    let _s = serial();
    reset();
    assert_eq!(
        unsafe { network_server_start(c"s".as_ptr(), 0, 8, ptr::null()) },
        0
    );
    let a = raw();
    assert_eq!(connect(&a, c"quiet").1, 1);
    assert_eq!(network_update(6.0), 0);
    let (d, _) = recv(&a);
    assert_eq!(c_int::from(d[4]), PACKET_TYPE_HEARTBEAT);
    assert_eq!(network_server_get_client_count(), 1);
    assert_eq!(network_update(4.5), 0);
    assert_eq!(network_server_get_client_count(), 0);
    assert!(logged("Client timed out: %s (ID: %u)"));
    assert_eq!(network_server_stop(), 0);
}

#[test]
fn client_connects_sends_times_out_and_fails_over() {
    let _s = serial();
    reset();
    assert_eq!(
        unsafe {
            network_client_connect(c"not an address".as_ptr(), 1, c"bob".as_ptr(), ptr::null())
        },
        -1
    );
    assert!(logged("Invalid server address: %s"));

    let server = raw();
    let port = server.local_addr().unwrap().port();
    assert_eq!(
        unsafe {
            network_client_connect(c"127.0.0.1".as_ptr(), port, c"bob".as_ptr(), c"pw".as_ptr())
        },
        0
    );
    let (d, client) = recv(&server);
    assert_eq!(c_int::from(d[4]), PACKET_TYPE_CONNECT);
    assert!(!network_client_is_connected());
    assert_eq!(
        unsafe { network_client_send(3, b"x".as_ptr().cast(), 1) },
        -1
    );

    // A refusal leaves it unconnected.
    let mut refuse = Packet::ZERO;
    unsafe {
        packet_init_write(&raw mut refuse, PACKET_TYPE_AUTH_RESPONSE as u8, 0);
        packet_write_u32(&raw mut refuse, 0);
        packet_write_u8(&raw mut refuse, 0);
        packet_write_string(&raw mut refuse, c"no".as_ptr());
        let n = packet_finalize(&raw mut refuse);
        server
            .send_to(&refuse.buffer[..usize::from(n)], client)
            .unwrap();
    }
    pump_until(|| logged("Connection failed: %s"));
    assert!(!network_client_is_connected());

    let mut accept = Packet::ZERO;
    unsafe {
        packet_init_write(&raw mut accept, PACKET_TYPE_AUTH_RESPONSE as u8, 0);
        packet_write_u32(&raw mut accept, 7);
        packet_write_u8(&raw mut accept, 1);
        packet_write_string(&raw mut accept, c"Connected".as_ptr());
        let n = packet_finalize(&raw mut accept);
        server
            .send_to(&accept.buffer[..usize::from(n)], client)
            .unwrap();
    }
    pump_until(|| network_client_is_connected());
    assert_eq!(network_client_get_id(), 7);
    assert_eq!(
        unsafe { network_client_send(3, b"x".as_ptr().cast(), 1) },
        0
    );
    let (d, _) = recv(&server);
    assert_eq!((d[4], &d[16..]), (3, &b"x"[..]));

    // Silence for longer than the timeout: failover to the backup.
    let backup = raw();
    let backup_port = backup.local_addr().unwrap().port();
    unsafe { network_client_add_backup(c"127.0.0.1".as_ptr(), backup_port) };
    assert_eq!(network_update(5.0), 0);
    assert_eq!(c_int::from(recv(&server).0[4]), PACKET_TYPE_HEARTBEAT);
    assert_eq!(network_update(5.5), 0);
    assert!(logged("Connection timed out"));
    assert!(!network_client_is_connected());
    assert_eq!(c_int::from(recv(&backup).0[4]), PACKET_TYPE_CONNECT);

    // No more backups: the manager stops.
    assert_eq!(network_update(10.5), 0);
    assert!(logged("Connection lost. No more backup servers available."));
    assert_eq!(network_update(0.0), -1);
    assert_eq!(network_client_disconnect(), -1);
}
