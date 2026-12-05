//! Port of `tests/tcp_socket_test.c`.

use super::*;
use crate::test_stubs::{error_logs, serial};

fn text(buf: &[c_char]) -> String {
    // SAFETY: a NUL-terminated buffer.
    unsafe { CStr::from_ptr(buf.as_ptr()) }
        .to_string_lossy()
        .into_owned()
}

fn parse(s: &CStr) -> Option<TcpAddress> {
    let mut a = zero_address();
    // SAFETY: a live address and a C string.
    unsafe { tcp_address_from_string(&raw mut a, s.as_ptr()) }.then_some(a)
}

fn bound_port(s: *mut TcpSocket) -> u16 {
    // SAFETY: a live socket.
    local_name(unsafe { (*s).socket })
        .expect("getsockname")
        .port
}

fn last_error_text() -> String {
    // SAFETY: a static C string.
    unsafe { CStr::from_ptr(tcp_socket_get_last_error()) }
        .to_string_lossy()
        .into_owned()
}

#[test]
fn address_helpers() {
    let _g = serial();
    let mut a = zero_address();
    // SAFETY: NULL is handled.
    unsafe {
        assert!(!tcp_address_from_string(
            ptr::null_mut(),
            c"127.0.0.1:80".as_ptr()
        ));
        assert!(!tcp_address_from_string(&raw mut a, ptr::null()));
    }
    assert!(parse(c"127.0.0.1").is_none(), "missing port");
    let mut long = vec![b'a'; 256];
    long.extend_from_slice(b":1");
    let long = std::ffi::CString::new(long).unwrap();
    assert!(parse(&long).is_none(), "host too long");

    let a = parse(c"127.0.0.1:8080").unwrap();
    assert_eq!(a.port, 8080);
    assert_eq!(text(&a.address), "127.0.0.1");
    assert_eq!(u16::from_be(a.addr.sin_port), 8080);
    assert_eq!(a.addr.sin_addr.s_addr, 0x7f00_0001u32.to_be());

    let mut buf = [0 as c_char; 64];
    // SAFETY: live buffers of the stated sizes, or NULL.
    unsafe {
        assert!(tcp_address_to_string(&raw const a, buf.as_mut_ptr(), 64));
        assert_eq!(text(&buf), "127.0.0.1:8080");
        assert!(!tcp_address_to_string(ptr::null(), buf.as_mut_ptr(), 64));
        assert!(!tcp_address_to_string(&raw const a, ptr::null_mut(), 8));
        assert!(!tcp_address_to_string(&raw const a, buf.as_mut_ptr(), 0));
        // snprintf truncation.
        assert!(tcp_address_to_string(&raw const a, buf.as_mut_ptr(), 6));
    }
    assert_eq!(text(&buf), "127.0");

    let mut other = parse(c"127.0.0.1:8080").unwrap();
    // SAFETY: live addresses, or NULL.
    unsafe {
        assert!(tcp_address_equals(&raw const a, &raw const other));
        tcp_address_set_port(&raw mut other, 9);
        assert_eq!((other.port, u16::from_be(other.addr.sin_port)), (9, 9));
        assert!(!tcp_address_equals(&raw const a, &raw const other));
        assert!(!tcp_address_equals(ptr::null(), &raw const other));
        assert!(!tcp_address_equals(&raw const a, ptr::null()));
        tcp_address_set_port(ptr::null_mut(), 1);
    }

    let a = parse(c"localhost:80").unwrap();
    assert_eq!((a.port, text(&a.address).as_str()), (80, "localhost"));
    assert_ne!(a.addr.sin_addr.s_addr, 0);
    // atoi: blanks, signs and trailing junk; the int is cut to 16 bits.
    assert_eq!(parse(c"1.2.3.4: 42x").unwrap().port, 42);
    assert_eq!(parse(c"1.2.3.4:-1").unwrap().port, 65535);
    assert_eq!(parse(c"1.2.3.4:70000").unwrap().port, 70000u32 as u16);
    assert_eq!(parse(c"1.2.3.4:").unwrap().port, 0);
}

#[test]
fn null_guards() {
    let _g = serial();
    let mut stats = TcpStats::default();
    let mut buf = [0u8; 8];
    // SAFETY: NULL is handled everywhere.
    unsafe {
        tcp_socket_destroy(ptr::null_mut());
        tcp_socket_disconnect(ptr::null_mut());
        tcp_socket_get_stats(ptr::null(), &raw mut stats);
        tcp_socket_reset_stats(ptr::null_mut());
        assert!(!tcp_socket_bind(
            ptr::null_mut(),
            c"127.0.0.1:0".as_ptr(),
            0
        ));
        assert!(!tcp_socket_listen(ptr::null_mut(), 1));
        assert!(tcp_socket_accept(ptr::null_mut()).is_null());
        assert!(!tcp_socket_connect(
            ptr::null_mut(),
            c"127.0.0.1:1".as_ptr(),
            1
        ));
        assert!(!tcp_socket_set_blocking(ptr::null_mut(), true));
        assert!(!tcp_socket_set_timeout(ptr::null_mut(), 10));
        assert_eq!(
            tcp_socket_send(ptr::null_mut(), b"x".as_ptr().cast(), 1),
            -1
        );
        assert_eq!(
            tcp_socket_receive(ptr::null_mut(), buf.as_mut_ptr().cast(), 8),
            -1
        );
    }
}

#[test]
fn loopback_roundtrip() {
    let _g = serial();
    let msg = b"ping-tcp";
    let mut received = [0u8; 32];
    // SAFETY: sockets from create/accept, live buffers.
    unsafe {
        let server = tcp_socket_create();
        assert!(!server.is_null());
        assert!(tcp_socket_set_timeout(server, 2000));
        assert!(!tcp_socket_listen(server, 1), "listen before bind");
        assert!(tcp_socket_bind(server, c"127.0.0.1:9".as_ptr(), 0));
        let port = bound_port(server);
        assert!(port != 0 && port != 9, "ephemeral port override");
        assert!(tcp_socket_listen(server, 0));
        assert!((*server).is_listening);

        let client = tcp_socket_create();
        assert!(!client.is_null());
        assert!(tcp_socket_set_timeout(client, 2000));
        assert!(!tcp_socket_connect(client, ptr::null(), port));
        assert!(!tcp_socket_connect(client, c"127.0.0.1".as_ptr(), port));
        // The port in the string is ignored; the argument is used.
        assert!(tcp_socket_connect(client, c"127.0.0.1:1".as_ptr(), port));
        assert!((*client).is_connected && (*client).is_bound);

        let accepted = tcp_socket_accept(server);
        assert!(!accepted.is_null());
        assert!((*accepted).is_connected);
        assert_eq!((*server).connections_accepted, 1);
        assert_eq!(
            (*accepted).remote_address.port,
            (*client).local_address.port
        );
        assert!(tcp_socket_set_timeout(accepted, 2000));

        assert_eq!(tcp_socket_send(client, ptr::null(), 4), -1);
        assert_eq!(tcp_socket_send(client, msg.as_ptr().cast(), 0), -1);
        assert_eq!(tcp_socket_receive(accepted, ptr::null_mut(), 4), -1);
        assert_eq!(
            tcp_socket_receive(accepted, received.as_mut_ptr().cast(), 0),
            -1
        );

        let sent = tcp_socket_send(client, msg.as_ptr().cast(), msg.len() as u32);
        assert_eq!(sent, msg.len() as c_int);
        let got = tcp_socket_receive(accepted, received.as_mut_ptr().cast(), 31);
        assert_eq!(got, sent);
        assert_eq!(&received[..msg.len()], msg);

        let mut stats = TcpStats::default();
        tcp_socket_get_stats(client, &raw mut stats);
        assert_eq!((stats.bytes_sent, stats.send_errors), (sent as u32, 0));
        tcp_socket_get_stats(accepted, &raw mut stats);
        assert_eq!(stats.bytes_received, got as u32);
        tcp_socket_get_stats(server, &raw mut stats);
        assert_eq!(stats.connections_accepted, 1);

        tcp_socket_reset_stats(client);
        tcp_socket_reset_stats(server);
        assert_eq!((*client).stats(), TcpStats::default());
        assert_eq!((*server).stats(), TcpStats::default());
        assert!((*client).is_connected, "reset keeps the connection");

        tcp_socket_disconnect(client);
        assert!(!(*client).is_connected);
        assert_eq!((*client).socket, INVALID_SOCKET);
        assert_eq!((*client).connections_closed, 1);
        assert_eq!(
            tcp_socket_receive(accepted, received.as_mut_ptr().cast(), 32),
            0
        );
        assert!(!(*accepted).is_connected, "saw the peer close");
        let errors = error_logs();
        assert_eq!(
            tcp_socket_send(client, msg.as_ptr().cast(), msg.len() as u32),
            -1
        );
        assert_eq!(error_logs(), errors + 1);
        assert_eq!((*client).send_errors, 1);

        tcp_socket_destroy(accepted);
        tcp_socket_destroy(client);
        tcp_socket_destroy(server);
    }
}

#[test]
fn bind_conflict_and_nonblocking() {
    let _g = serial();
    // SAFETY: sockets from create.
    unsafe {
        let first = tcp_socket_create();
        let second = tcp_socket_create();
        assert!(!first.is_null() && !second.is_null());
        assert!(tcp_socket_bind(first, c"127.0.0.1:0".as_ptr(), 0));
        let port = bound_port(first);
        let spec = std::ffi::CString::new(format!("127.0.0.1:{port}")).unwrap();
        assert!(!tcp_socket_bind(second, spec.as_ptr(), port), "in use");
        assert_eq!((*second).send_errors, 1, "bind errors count as send errors");
        assert!(!(*second).is_bound);

        assert!(tcp_socket_listen(first, 1));
        assert!(tcp_socket_set_blocking(first, false));
        assert!(tcp_socket_accept(first).is_null());
        assert!(tcp_socket_would_block());
        assert_eq!(last_error_text(), "Would block");
        assert_eq!((*first).recv_errors, 0, "would-block is not an error");
        assert!(tcp_socket_set_blocking(first, true));

        // An empty or NULL bind address falls back to "0.0.0.0", which has no
        // port separator, so it fails as in C.
        let errors = error_logs();
        assert!(!tcp_socket_bind(second, ptr::null(), 0));
        assert!(!tcp_socket_bind(second, c"".as_ptr(), 0));
        assert_eq!(error_logs(), errors + 2);

        tcp_socket_destroy(first);
        tcp_socket_destroy(second);
    }
}

#[test]
fn connection_refused() {
    let _g = serial();
    // SAFETY: a socket from create.
    unsafe {
        let s = tcp_socket_create();
        assert!(!s.is_null());
        assert!(tcp_socket_set_timeout(s, 1000));
        assert!(!tcp_socket_connect(s, c"127.0.0.1:1".as_ptr(), 1));
        assert_eq!(last_error_text(), "Connection refused");
        assert!(!tcp_socket_would_block());
        assert!(!(*s).is_connected);
        tcp_socket_destroy(s);
    }
}

#[test]
fn reference_count_tracks_sockets() {
    let _g = serial();
    let before = REFCOUNT.load(Ordering::Relaxed);
    let a = tcp_socket_create();
    let b = tcp_socket_create();
    assert_eq!(REFCOUNT.load(Ordering::Relaxed), before + 2);
    assert!(INITIALIZED.load(Ordering::Relaxed));
    // SAFETY: sockets from create.
    unsafe {
        tcp_socket_destroy(a);
        tcp_socket_destroy(b);
    }
    assert_eq!(REFCOUNT.load(Ordering::Relaxed), before);
    if before == 0 {
        assert!(!INITIALIZED.load(Ordering::Relaxed));
    }
}
