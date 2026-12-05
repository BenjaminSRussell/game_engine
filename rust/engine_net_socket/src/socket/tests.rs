use super::*;
use crate::test_stubs::{logs, serial};

/// An open socket, closed on drop.
struct Sock(*mut NetSocket);
impl Drop for Sock {
    fn drop(&mut self) {
        // SAFETY: from `socket_create_typed`.
        unsafe { socket_close(self.0) };
    }
}

fn open(port: u16, kind: NetAddressType) -> Sock {
    let s = socket_create_typed(port, kind);
    assert!(!s.is_null());
    Sock(s)
}

/// The port the system picked for a socket bound to port 0.
fn bound_port(s: &Sock) -> u16 {
    // SAFETY: plain C data and a live descriptor.
    unsafe {
        let mut addr: libc::sockaddr_in6 = zeroed();
        let mut len = size_of::<libc::sockaddr_in6>() as libc::socklen_t;
        assert_eq!(
            libc::getsockname((*s.0).handle, (&raw mut addr).cast(), &raw mut len),
            0
        );
        // sin_port and sin6_port sit at the same offset.
        u16::from_be(addr.sin6_port)
    }
}

fn v4_loopback(port: u16) -> NetAddress {
    NetAddress {
        ip: NetIp {
            ip4: u32::from_ne_bytes([127, 0, 0, 1]),
        },
        port,
        r#type: NET_ADDR_IPV4 as u8,
    }
}

fn v6_loopback(port: u16) -> NetAddress {
    let mut ip6 = [0u8; 16];
    ip6[15] = 1;
    NetAddress {
        ip: NetIp { ip6 },
        port,
        r#type: NET_ADDR_IPV6 as u8,
    }
}

fn stats(s: &Sock) -> NetSocketStats {
    let mut out = NetSocketStats::default();
    // SAFETY: a live socket.
    unsafe { socket_get_stats(s.0, &mut out) };
    out
}

/// Receives, retrying briefly: loopback delivery is immediate in practice,
/// but the tests don't rely on it.
fn receive(s: &Sock, buffer: &mut [u8]) -> (c_int, NetAddress) {
    let mut from = v4_loopback(0);
    for _ in 0..200 {
        // SAFETY: a live socket and buffer.
        let n = unsafe {
            socket_receive(
                s.0,
                &mut from,
                buffer.as_mut_ptr().cast(),
                buffer.len() as u32,
            )
        };
        if n > 0 {
            return (n, from);
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    (0, from)
}

#[test]
fn ipv4_round_trip_and_stats() {
    let _g = serial();
    let info = logs(2);
    let a = open(0, NET_ADDR_IPV4);
    let b = Sock(socket_create(0));
    assert_eq!(logs(2), info + 2);
    // SAFETY: live sockets.
    unsafe {
        assert!((*a.0).is_open && (*a.0).port == 0 && (*a.0).r#type == NET_ADDR_IPV4);
    }
    let to = v4_loopback(bound_port(&b));
    let data = *b"hello, socket";
    // SAFETY: live sockets and data.
    assert!(unsafe { socket_send(a.0, &to, data.as_ptr().cast(), data.len() as u32) });
    let mut buffer = [0u8; 64];
    let (n, from) = receive(&b, &mut buffer);
    assert_eq!(n as usize, data.len());
    assert_eq!(&buffer[..data.len()], &data);
    // SAFETY: the IPv4 member was written.
    assert_eq!(unsafe { from.ip.ip4 }.to_ne_bytes(), [127, 0, 0, 1]);
    assert_eq!((from.port, from.r#type), (bound_port(&a), 0));

    let sent = stats(&a);
    assert_eq!((sent.packets_sent, sent.bytes_sent), (1, 13));
    let got = stats(&b);
    assert_eq!((got.packets_received, got.bytes_received), (1, 13));

    // Nothing waiting: 0, and no error.
    let errors = logs(4);
    // SAFETY: as above.
    assert_eq!(
        unsafe { socket_receive(b.0, &mut v4_loopback(0), buffer.as_mut_ptr().cast(), 64) },
        0
    );
    assert_eq!(logs(4), errors);
    assert_eq!(stats(&b).receive_errors, 0);

    // A short buffer cuts the datagram.
    // SAFETY: as above.
    assert!(unsafe { socket_send(a.0, &to, data.as_ptr().cast(), data.len() as u32) });
    let mut small = [0u8; 4];
    assert_eq!(receive(&b, &mut small).0, 4);
    assert_eq!(&small, b"hell");
}

#[test]
fn ipv6_round_trip() {
    let _g = serial();
    let a = socket_create_typed(0, NET_ADDR_IPV6);
    if a.is_null() {
        eprintln!("no IPv6 here; skipped");
        return;
    }
    let a = Sock(a);
    let b = open(0, NET_ADDR_IPV6);
    let to = v6_loopback(bound_port(&b));
    // SAFETY: live sockets and data.
    if !unsafe { socket_send(a.0, &to, b"v6".as_ptr().cast(), 2) } {
        eprintln!("no IPv6 loopback here; skipped");
        return;
    }
    let mut buffer = [0u8; 8];
    let (n, from) = receive(&b, &mut buffer);
    assert_eq!(n, 2);
    assert_eq!((from.r#type, from.port), (1, bound_port(&a)));
    // SAFETY: the IPv6 member was written.
    assert_eq!(unsafe { from.ip.ip6 }[15], 1);
}

#[test]
fn refused_arguments_and_errors() {
    let _g = serial();
    let a = open(0, 7); // unknown types are IPv4
    let mut buffer = [0u8; 8];
    let to = v4_loopback(9);
    // SAFETY: null and empty arguments are refused before any use.
    unsafe {
        assert!(!socket_send(
            ptr::null_mut(),
            &to,
            buffer.as_ptr().cast(),
            1
        ));
        assert!(!socket_send(a.0, ptr::null(), buffer.as_ptr().cast(), 1));
        assert!(!socket_send(a.0, &to, ptr::null(), 1));
        assert!(!socket_send(a.0, &to, buffer.as_ptr().cast(), 0));
        assert_eq!(
            socket_receive(
                ptr::null_mut(),
                &mut v4_loopback(0),
                buffer.as_mut_ptr().cast(),
                8
            ),
            0
        );
        assert_eq!(
            socket_receive(a.0, ptr::null_mut(), buffer.as_mut_ptr().cast(), 8),
            0
        );
        assert_eq!(
            socket_receive(a.0, &mut v4_loopback(0), ptr::null_mut(), 8),
            0
        );
        assert_eq!(
            socket_receive(a.0, &mut v4_loopback(0), buffer.as_mut_ptr().cast(), 0),
            0
        );
        socket_get_stats(ptr::null(), &mut NetSocketStats::default());
        socket_get_stats(a.0, ptr::null_mut());
        socket_close(ptr::null_mut());
    }
    assert_eq!(stats(&a), NetSocketStats::default());

    // An IPv6 destination from an IPv4 socket fails in the kernel.
    let errors = logs(4);
    // SAFETY: a live socket and data.
    assert!(!unsafe { socket_send(a.0, &v6_loopback(9), buffer.as_ptr().cast(), 1) });
    assert_eq!(logs(4), errors + 1);
    assert_eq!(stats(&a).send_errors, 1);
    // SAFETY: `strerror` text.
    assert!(!unsafe { core::ffi::CStr::from_ptr(socket_get_error()) }.is_empty());
}

#[test]
fn busy_port_is_refused() {
    let _g = serial();
    let a = open(0, NET_ADDR_IPV4);
    let port = bound_port(&a);
    let errors = logs(4);
    assert!(socket_create(port).is_null());
    assert_eq!(logs(4), errors + 1);
    // The port given is kept on the socket.
    drop(a);
    let again = open(port, NET_ADDR_IPV4);
    // SAFETY: a live socket.
    assert_eq!(unsafe { (*again.0).port }, port);
    let info = logs(2);
    drop(again);
    assert_eq!(logs(2), info + 1);
}
