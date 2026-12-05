use super::*;
use crate::test_stubs::{logs, serial};
use std::ffi::CString;

/// A socket bound to 127.0.0.1 on a port the system picks, destroyed on drop.
struct Sock(*mut UdpSocket);
impl Drop for Sock {
    fn drop(&mut self) {
        // SAFETY: from `udp_socket_create`.
        unsafe { udp_socket_destroy(self.0) };
    }
}

fn bound() -> Sock {
    network_initialize();
    let s = Sock(udp_socket_create());
    assert!(!s.0.is_null());
    // SAFETY: a live socket and a C string.
    assert!(unsafe { udp_socket_bind(s.0, c"127.0.0.1:0".as_ptr(), 0) });
    s
}

fn port_of(s: &Sock) -> u16 {
    // SAFETY: plain C data and a live descriptor.
    unsafe {
        let mut addr: libc::sockaddr_in = zeroed();
        let mut len = size_of::<libc::sockaddr_in>() as libc::socklen_t;
        assert_eq!(
            libc::getsockname((*s.0).socket, (&raw mut addr).cast(), &raw mut len),
            0
        );
        u16::from_be(addr.sin_port)
    }
}

fn text(field: &[c_char]) -> String {
    // SAFETY: NUL-terminated fields.
    unsafe { CStr::from_ptr(field.as_ptr()) }
        .to_string_lossy()
        .into_owned()
}

/// Receives, retrying briefly for loopback delivery.
fn receive(s: &Sock, buffer: &mut [u8], wait_all: bool) -> Option<(u32, NetworkAddress)> {
    let mut from = zero_address();
    for _ in 0..200 {
        let mut size = buffer.len() as u32;
        // SAFETY: a live socket, buffer and address.
        let ok = unsafe {
            if wait_all {
                udp_socket_receive_from(s.0, buffer.as_mut_ptr().cast(), &mut size, &mut from)
            } else {
                udp_socket_receive(s.0, buffer.as_mut_ptr().cast(), &mut size, &mut from)
            }
        };
        if ok {
            return Some((size, from));
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    None
}

#[test]
fn network_flag_gates_creation() {
    let _g = serial();
    network_shutdown();
    let errors = logs(4);
    assert!(udp_socket_create().is_null());
    assert_eq!(logs(4), errors + 1);
    let (info, warn) = (logs(2), logs(3));
    assert!(network_initialize());
    assert!(network_initialize());
    assert!(network_is_initialized());
    assert_eq!((logs(2), logs(3)), (info + 1, warn + 1));
    network_shutdown();
    network_shutdown();
    assert!(!network_is_initialized());
    assert_eq!(logs(2), info + 2);
    network_initialize();
}

#[test]
fn addresses_parse_print_and_compare() {
    let _g = serial();
    let mut a = zero_address();
    let mut b = zero_address();
    let mut buffer = [0 as c_char; 32];
    // SAFETY: live addresses, C strings and a 32-byte buffer.
    unsafe {
        assert!(udp_address_from_string(&mut a, c"127.0.0.1:8080".as_ptr()));
        assert_eq!((text(&a.address), a.port), ("127.0.0.1".into(), 8080));
        assert_eq!(u16::from_be(a.addr.sin_port), 8080);
        assert!(udp_address_to_string(&a, buffer.as_mut_ptr(), 32));
        assert_eq!(text(&buffer), "127.0.0.1:8080");
        // Cut to the buffer, as snprintf does.
        assert!(udp_address_to_string(&a, buffer.as_mut_ptr(), 5));
        assert_eq!(text(&buffer), "127.");

        // atoi: junk after the number, and wrapping to u16.
        assert!(udp_address_from_string(
            &mut b,
            c"localhost:65537x".as_ptr()
        ));
        assert_eq!(
            (b.port, b.addr.sin_addr.s_addr),
            (1, a.addr.sin_addr.s_addr)
        );
        assert!(!udp_address_equals(&a, &b));
        udp_address_set_port(&mut b, 8080);
        assert!(udp_address_equals(&a, &b));
        assert!(!udp_address_equals(&a, ptr::null()));

        let errors = logs(4);
        assert!(!udp_address_from_string(&mut a, c"no colon".as_ptr()));
        assert_eq!(logs(4), errors + 1);
        // A host too long for C's buffer is refused.
        let long = CString::new(format!("{}:1", "1".repeat(300))).unwrap();
        assert!(!udp_address_from_string(&mut a, long.as_ptr()));
        assert!(!udp_address_from_string(
            ptr::null_mut(),
            c"1.2.3.4:5".as_ptr()
        ));
    }
}

#[test]
fn round_trip_stats_and_quirks() {
    let _g = serial();
    let a = bound();
    let b = bound();
    // SAFETY: live sockets.
    unsafe {
        assert!((*a.0).is_bound);
        // Sending before connect is refused.
        let errors = logs(4);
        assert!(!udp_socket_send(a.0, b"x".as_ptr().cast(), 1));
        assert_eq!(logs(4), errors + 1);
        let to = CString::new(format!("127.0.0.1:{}", port_of(&b))).unwrap();
        assert!(udp_socket_connect(a.0, to.as_ptr(), port_of(&b)));
        assert!((*a.0).is_connected);
        assert!(udp_socket_send(a.0, b"hello".as_ptr().cast(), 5));
    }
    let mut buffer = [0u8; 64];
    let (n, from) = receive(&b, &mut buffer, false).expect("datagram");
    assert_eq!((n, &buffer[..5]), (5, &b"hello"[..]));
    assert_eq!(
        (text(&from.address), from.port),
        ("127.0.0.1".into(), port_of(&a))
    );

    // send_to the sender's own address; receive_from gets it.
    // SAFETY: live sockets and an address.
    unsafe { assert!(udp_socket_send_to(b.0, &from, b"pong!!".as_ptr().cast(), 6)) };
    assert_eq!(receive(&a, &mut buffer, true).expect("reply").0, 6);

    let mut stats = UdpStats::default();
    // SAFETY: live sockets.
    unsafe { udp_socket_get_stats(b.0, &mut stats) };
    assert_eq!(
        (
            stats.packets_received,
            stats.bytes_received,
            stats.packets_sent
        ),
        (1, 5, 1)
    );
    assert_eq!(stats.avg_latency_ms, 5.0 / 1024.0);

    // A receive that would block is false and still counts as an error.
    // Counted relative to before: on macOS the retrying `receive` above can
    // already have hit one would-block receive.
    let errors = logs(4);
    let mut size = 64;
    let mut from = zero_address();
    // SAFETY: as above.
    unsafe {
        let recv_errors = (*b.0).recv_errors;
        assert!(!udp_socket_receive(
            b.0,
            buffer.as_mut_ptr().cast(),
            &mut size,
            &mut from
        ));
        assert_eq!((*b.0).recv_errors, recv_errors + 1);
        assert_eq!(logs(4), errors);
        udp_socket_reset_stats(b.0);
        assert_eq!((*b.0).recv_errors + (*b.0).packets_received, 0);

        // set_blocking returns fcntl's 0 as false on success.
        assert!(!udp_socket_set_blocking(a.0, true));
        assert!(!udp_socket_set_blocking(a.0, false));
        assert!(udp_socket_set_timeout(a.0, 1500));
        udp_socket_disconnect(a.0);
        assert!(!(*a.0).is_connected && (*a.0).remote_address.port == 0);
    }
}

#[test]
fn bind_errors() {
    let _g = serial();
    let a = bound();
    network_initialize();
    let b = Sock(udp_socket_create());
    let errors = logs(4);
    let taken = CString::new(format!("127.0.0.1:{}", port_of(&a))).unwrap();
    // SAFETY: live sockets and C strings.
    unsafe {
        assert!(!udp_socket_bind(b.0, taken.as_ptr(), port_of(&a)));
        assert!(!udp_socket_bind(b.0, c"nonsense".as_ptr(), 1));
        assert!(!udp_socket_connect(b.0, c"nonsense".as_ptr(), 1));
        assert!(!udp_socket_bind(ptr::null_mut(), taken.as_ptr(), 1));
    }
    // The address error, then bind's own line each time.
    assert_eq!(logs(4), errors + 5);
    // SAFETY: errno was set by the failed bind's caller chain.
    assert!(!unsafe { CStr::from_ptr(udp_socket_get_last_error()) }.is_empty());
}
