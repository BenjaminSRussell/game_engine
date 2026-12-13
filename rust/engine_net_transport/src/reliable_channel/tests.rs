//! Port of `tests/reliable_channel_test.c`. The clock, the UDP send and the
//! logger are stubbed here, as in the C test; the stubs are process-wide,
//! so the tests run one at a time.

use super::*;
use std::sync::{Mutex, MutexGuard, PoisonError};

struct Net {
    now_ms: u64,
    send_calls: u32,
    allow_send: bool,
    sent: Vec<(Vec<u8>, u16)>,
}

static NET: Mutex<Net> = Mutex::new(Net {
    now_ms: 1000,
    send_calls: 0,
    allow_send: true,
    sent: Vec::new(),
});
static SERIAL: Mutex<()> = Mutex::new(());

fn net() -> MutexGuard<'static, Net> {
    NET.lock().unwrap_or_else(PoisonError::into_inner)
}

fn reset_net() -> MutexGuard<'static, ()> {
    let guard = SERIAL.lock().unwrap_or_else(PoisonError::into_inner);
    let mut n = net();
    n.now_ms = 1000;
    n.send_calls = 0;
    n.allow_send = true;
    n.sent.clear();
    guard
}

#[unsafe(no_mangle)]
extern "C" fn get_current_time_ms() -> u64 {
    net().now_ms
}

#[unsafe(no_mangle)]
unsafe extern "C" fn udp_socket_send_to(
    _socket: *mut UDPSocket,
    address: *const NetworkAddress,
    data: *const c_void,
    size: u32,
) -> bool {
    let mut n = net();
    n.send_calls += 1;
    if !n.allow_send {
        return false;
    }
    // SAFETY: the channel passes its address and a buffer of `size` bytes.
    let (bytes, port) = unsafe {
        (
            core::slice::from_raw_parts(data.cast::<u8>(), size as usize).to_vec(),
            (*address).port,
        )
    };
    n.sent.push((bytes, port));
    true
}

/// Reads only the fixed arguments, so declaring it without the variadic
/// tail is fine.
#[unsafe(no_mangle)]
extern "C" fn unified_logger_log(
    _level: i32,
    _category: i32,
    _file: *const c_char,
    _line: i32,
    _function: *const c_char,
    _format: *const c_char,
) {
}

const MODE_UNRELIABLE: i32 = 0;
const MODE_RELIABLE: i32 = 1;
const MODE_ORDERED: i32 = 2;
const MODE_SEQUENCED: i32 = 3;

/// A zeroed C `UDPSocket` stand-in; only its address is used.
fn socket() -> Box<[u64; 600]> {
    Box::new([0; 600])
}

fn sock_ptr(s: &mut [u64; 600]) -> *mut UDPSocket {
    s.as_mut_ptr().cast()
}

unsafe fn make_channel(s: *mut UDPSocket, port: u16, mode: i32) -> *mut ReliableChannel {
    let mut addr = NetworkAddress {
        address: [0; 64],
        port,
        addr: [0; 4],
    };
    for (d, &b) in addr.address.iter_mut().zip(b"127.0.0.1") {
        *d = b as c_char;
    }
    // SAFETY: valid socket and address.
    unsafe { reliable_channel_create(mode, s, &raw const addr) }
}

fn word(b: &[u8], i: usize) -> u32 {
    u32::from_ne_bytes(b[i..i + 4].try_into().unwrap())
}

unsafe fn send(c: *mut ReliableChannel, data: &[u8]) -> bool {
    // SAFETY: `data` holds data.len() bytes.
    unsafe { reliable_channel_send(c, data.as_ptr().cast(), data.len() as u32) }
}

unsafe fn receive(c: *mut ReliableChannel, cap: u32) -> (bool, u32, Vec<u8>) {
    let mut out = vec![0u8; 16];
    let mut n = cap;
    // SAFETY: `out` holds 16 >= cap bytes.
    let ok = unsafe { reliable_channel_receive(c, out.as_mut_ptr().cast(), &raw mut n) };
    out.truncate(n.min(16) as usize);
    (ok, n, out)
}

unsafe fn process(c: *mut ReliableChannel, d: &[u8]) {
    // SAFETY: `d` holds d.len() bytes.
    unsafe { reliable_channel_process_packet(c, d.as_ptr(), d.len() as u32) }
}

#[test]
fn create_rejects_missing_endpoint() {
    let _g = reset_net();
    let mut s = socket();
    let addr = NetworkAddress {
        address: [0; 64],
        port: 9,
        addr: [0; 4],
    };
    // SAFETY: every call tolerates NULL.
    unsafe {
        assert!(reliable_channel_create(MODE_RELIABLE, ptr::null_mut(), &raw const addr).is_null());
        assert!(reliable_channel_create(MODE_RELIABLE, sock_ptr(&mut s), ptr::null()).is_null());
        reliable_channel_destroy(ptr::null_mut());
        reliable_channel_update(ptr::null_mut(), 0.016);
        reliable_channel_send_ack(ptr::null_mut());
        reliable_channel_process_ack(ptr::null_mut(), 0, 0);
        reliable_channel_process_packet(ptr::null_mut(), b"xxxx".as_ptr(), 4);
        reliable_channel_get_statistics(
            ptr::null(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
        );
        reliable_channel_reset_statistics(ptr::null_mut());
        assert!(!reliable_channel_is_connected(ptr::null()));
        assert!(!reliable_channel_send(
            ptr::null_mut(),
            b"a".as_ptr().cast(),
            1
        ));
        let mut n = 0u32;
        assert!(!reliable_channel_receive(
            ptr::null_mut(),
            (&raw mut n).cast(),
            ptr::null_mut()
        ));
    }
}

#[test]
fn send_rejects_bad_payload() {
    let _g = reset_net();
    let mut s = socket();
    // SAFETY: channel created and destroyed here.
    unsafe {
        let c = make_channel(sock_ptr(&mut s), 27015, MODE_RELIABLE);
        assert!(!c.is_null());
        assert_eq!((*c).mode, MODE_RELIABLE);
        assert_eq!((*c).socket, sock_ptr(&mut s));
        assert_eq!((*c).remote_address.port, 27015);
        assert_eq!(((*c).send_sequence, (*c).send_count), (0, 0));
        assert!(!reliable_channel_is_connected(c));

        assert!(!reliable_channel_send(c, ptr::null(), 4));
        assert!(!send(c, &[]));
        assert!(!send(c, &[0xAB; 1201]));
        assert_eq!((*c).send_count, 0);
        assert_eq!(net().send_calls, 0);

        let exact = [0xCDu8; 1200];
        assert!(send(c, &exact));
        {
            let n = net();
            assert_eq!(n.sent.len(), 1);
            assert_eq!(n.sent[0].0.len(), 12 + 1200);
            assert_eq!(word(&n.sent[0].0, 0), 0);
            assert_eq!(&n.sent[0].0[12..], exact.as_slice());
        }
        let mut out = [0u8; 8];
        let mut n = 8u32;
        assert!(!reliable_channel_receive(c, ptr::null_mut(), &raw mut n));
        assert!(!reliable_channel_receive(
            c,
            out.as_mut_ptr().cast(),
            ptr::null_mut()
        ));
        reliable_channel_destroy(c);
    }
}

#[test]
fn in_order_delivery_and_ack() {
    let _g = reset_net();
    let (mut sa, mut sb) = (socket(), socket());
    // SAFETY: channels created and destroyed here.
    unsafe {
        let a = make_channel(sock_ptr(&mut sa), 27015, MODE_ORDERED);
        let b = make_channel(sock_ptr(&mut sb), 27016, MODE_SEQUENCED);
        assert_eq!((*b).mode, MODE_SEQUENCED);

        assert!(send(a, b"one"));
        let first = net().sent[0].clone();
        assert_eq!(first.0.len(), 15);
        assert_eq!(first.1, 27015);
        assert_eq!(
            (word(&first.0, 0), word(&first.0, 4), word(&first.0, 8)),
            (0, 0, 0)
        );
        assert_eq!(&first.0[12..], b"one");
        assert_eq!(((*a).send_count, (*a).send_sequence), (1, 1));
        assert!((*a).send_buffer[0].in_flight && !(*a).send_buffer[0].acked);

        process(b, &first.0);
        process(b, &first.0);
        assert!(!receive(b, 1).0, "buffer too small");
        assert!((*b).recv_buffer[0].received);
        assert_eq!(receive(b, 16), (true, 3, b"one".to_vec()));
        assert_eq!((*b).recv_sequence, 1);
        assert!(reliable_channel_is_connected(b));
        let (ok, n, _) = receive(b, 16);
        assert!(!ok);
        assert_eq!(n, 0);

        assert!(send(a, b"two"));
        let second = net().sent[1].clone();
        assert_eq!(word(&second.0, 0), 1);
        process(b, &second.0);
        assert_eq!(receive(b, 16), (true, 3, b"two".to_vec()));
        assert_eq!((*b).recv_sequence, 2);

        let (mut sent, mut recv, mut lost, mut rtt) = (9u32, 9u32, 9u32, 9.0f32);
        reliable_channel_get_statistics(
            a,
            &raw mut sent,
            &raw mut recv,
            &raw mut lost,
            &raw mut rtt,
        );
        assert_eq!((sent, recv, lost, rtt), (2, 0, 0, 0.0));

        reliable_channel_process_ack(a, 0, 0);
        assert_eq!((*a).last_ack, 0);
        assert!((*a).send_buffer[0].data.is_null());
        assert_eq!((*a).send_count, 1);
        reliable_channel_process_ack(a, 1, 0);
        assert!((*a).send_buffer[1].data.is_null());
        assert_eq!((*a).send_count, 0);

        assert!(send(a, b"z"));
        assert_eq!((*a).send_buffer[2].sequence, 2);
        let mut ack_only = [0u8; 12];
        ack_only[4..8].copy_from_slice(&2u32.to_ne_bytes());
        process(a, &ack_only);
        assert_eq!((*a).send_count, 0);
        assert!(!receive(a, 16).0);

        net().sent.clear();
        reliable_channel_send_ack(b);
        {
            let n = net();
            assert_eq!(n.sent.len(), 1);
            assert_eq!(n.sent[0].0.len(), 12);
            assert_eq!(n.sent[0].1, 27016);
            assert_eq!(word(&n.sent[0].0, 4), (*b).recv_sequence);
        }

        (*a).last_ack = 7;
        (*a).last_ack_bits = 3;
        reliable_channel_reset_statistics(a);
        assert_eq!(((*a).last_ack, (*a).last_ack_bits), (0, 0));
        reliable_channel_destroy(a);
        reliable_channel_destroy(b);
    }
}

#[test]
fn retransmit_then_drop() {
    let _g = reset_net();
    let mut s = socket();
    // SAFETY: channel created and destroyed here.
    unsafe {
        let c = make_channel(sock_ptr(&mut s), 4000, MODE_UNRELIABLE);
        assert_eq!((*c).mode, MODE_UNRELIABLE);
        assert!(send(c, b"abc"));
        assert_eq!(net().send_calls, 1);
        assert_eq!(
            (
                (*c).send_buffer[0].retry_count,
                (*c).send_buffer[0].timestamp
            ),
            (0, 1000)
        );

        reliable_channel_update(c, 0.016);
        assert_eq!(net().send_calls, 1);
        net().now_ms = 1100;
        reliable_channel_update(c, 0.1);
        assert_eq!(net().send_calls, 1, "exactly the interval is not overdue");
        net().now_ms = 1101;
        reliable_channel_update(c, 0.101);
        assert_eq!(net().send_calls, 2);
        assert_eq!((*c).send_buffer[0].retry_count, 1);
        assert!((*c).send_buffer[0].in_flight);
        assert_eq!((*c).send_buffer[0].timestamp, 1101);

        for _ in 0..31 {
            net().now_ms += 101;
            reliable_channel_update(c, 0.101);
        }
        assert_eq!((*c).send_buffer[0].retry_count, 32);
        assert!((*c).send_buffer[0].in_flight);

        let calls = net().send_calls;
        net().now_ms += 101;
        reliable_channel_update(c, 0.101);
        assert_eq!(net().send_calls, calls);
        assert!(!(*c).send_buffer[0].in_flight);
        assert!(!(*c).send_buffer[0].data.is_null());

        let (mut sent, mut recv, mut lost, mut rtt) = (0u32, 0u32, 0u32, 1.0f32);
        reliable_channel_get_statistics(
            c,
            &raw mut sent,
            &raw mut recv,
            &raw mut lost,
            &raw mut rtt,
        );
        assert_eq!((sent, recv, lost, rtt), (1, 0, 1, 0.0));
        reliable_channel_destroy(c);
    }
}

#[test]
fn send_failure_still_queues() {
    let _g = reset_net();
    let mut s = socket();
    // SAFETY: channel created and destroyed here.
    unsafe {
        let c = make_channel(sock_ptr(&mut s), 7, MODE_RELIABLE);
        net().allow_send = false;
        assert!(send(c, b"x"));
        assert_eq!(net().send_calls, 1);
        assert!(net().sent.is_empty());
        assert_eq!((*c).send_count, 1);
        assert!((*c).send_buffer[0].in_flight);
        assert!(!(*c).send_buffer[0].data.is_null());
        reliable_channel_destroy(c);
    }
}

#[test]
fn send_buffer_full() {
    let _g = reset_net();
    let mut s = socket();
    // SAFETY: channel created and destroyed here.
    unsafe {
        let c = make_channel(sock_ptr(&mut s), 8, MODE_RELIABLE);
        let accepted = (0..BUFFER_SIZE)
            .take_while(|&i| send(c, &[i as u8]))
            .count();
        assert_eq!(accepted, BUFFER_SIZE);
        assert_eq!((*c).send_count as usize, BUFFER_SIZE);
        assert!(!send(c, &[1]));
        reliable_channel_destroy(c);
    }
}
