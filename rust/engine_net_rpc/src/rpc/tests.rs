//! Port of `tests/rpc_system_test.c` and the RPC part of
//! `tests/network_mvp_test.c`, against the stubs in `crate::test_stubs`.

use super::*;
use crate::test_stubs::{net, serial};
use std::sync::Mutex;

#[derive(Default)]
struct Dispatch {
    calls: u32,
    sender_id: u32,
    request_id: u32,
    size: u32,
    data: usize,
    copy: Vec<u8>,
}

static DISPATCH: Mutex<Dispatch> = Mutex::new(Dispatch {
    calls: 0,
    sender_id: 0,
    request_id: 0,
    size: 0,
    data: 0,
    copy: Vec::new(),
});
static OTHER_CALLS: Mutex<u32> = Mutex::new(0);

fn dispatch() -> std::sync::MutexGuard<'static, Dispatch> {
    DISPATCH
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

unsafe extern "C" fn record_handler(sender_id: u32, request_id: u32, data: *mut c_void, size: u32) {
    let mut d = dispatch();
    d.calls += 1;
    d.sender_id = sender_id;
    d.request_id = request_id;
    d.size = size;
    d.data = data as usize;
    d.copy = if data.is_null() {
        Vec::new()
    } else {
        // SAFETY: the dispatcher passes `size` bytes.
        unsafe { core::slice::from_raw_parts(data.cast::<u8>(), size as usize) }.to_vec()
    };
}

unsafe extern "C" fn other_handler(_: u32, _: u32, _: *mut c_void, _: u32) {
    *OTHER_CALLS.lock().unwrap() += 1;
}

fn reset_state() {
    rpc_shutdown();
    rpc_init();
    *dispatch() = Dispatch::default();
    *OTHER_CALLS.lock().unwrap() = 0;
    net().sends.clear();
}

fn register(name: &CStr, handler: RpcHandler) {
    // SAFETY: a NUL-terminated name.
    unsafe { rpc_register(name.as_ptr(), handler) };
}

fn dispatch_name(name: &CStr, sender: u32, req: u32, data: &mut [u8]) -> bool {
    let ptr = if data.is_empty() {
        ptr::null_mut()
    } else {
        data.as_mut_ptr().cast()
    };
    // SAFETY: a NUL-terminated name and a buffer of the stated size.
    unsafe { rpc_dispatch(name.as_ptr(), sender, req, ptr, data.len() as u32) }
}

/// flags, name, request id, a u16 claimed size, then `payload`.
fn build_body(name: &[u8], request_id: u32, claimed: u16, payload: &[u8]) -> Vec<u8> {
    let mut p = Packet::ZERO;
    assert!(
        p.write_u8(0) && p.write_string(name) && p.write_u32(request_id) && p.write_u16(claimed)
    );
    let at = usize::from(p.write_pos);
    p.buffer[at..at + payload.len()].copy_from_slice(payload);
    p.buffer[..at + payload.len()].to_vec()
}

/// Prepends a zeroed 16-byte header, as the network layer does.
fn deliver(sender: u32, body: &[u8]) {
    let mut wire = vec![0u8; HEADER_SIZE];
    wire[4] = PACKET_TYPE_RPC as u8;
    wire.extend_from_slice(body);
    // SAFETY: a buffer of the stated size.
    unsafe { rpc_process_packet(sender, wire.as_ptr().cast(), wire.len() as u16) };
}

fn last_send() -> Vec<u8> {
    net().sends.last().map(|s| s.2.clone()).unwrap_or_default()
}

#[test]
fn register_and_dispatch_passes_arguments() {
    let _g = serial();
    reset_state();
    register(c"ping", Some(record_handler));
    let mut payload = [1u8, 2, 3];
    let at = payload.as_ptr() as usize;
    assert!(dispatch_name(c"ping", 7, 42, &mut payload));
    let d = dispatch();
    assert_eq!((d.calls, d.sender_id, d.request_id, d.size), (1, 7, 42, 3));
    assert_eq!(d.data, at, "local dispatch passes the caller's buffer");
    assert_eq!(d.copy, payload);
}

#[test]
fn unknown_null_and_invalid_registrations() {
    let _g = serial();
    reset_state();
    register(c"ping", Some(record_handler));
    assert!(!dispatch_name(c"pong", 0, 0, &mut []));
    assert!(!dispatch_name(c"", 0, 0, &mut []));
    // SAFETY: NULL is handled.
    assert!(!unsafe { rpc_dispatch(ptr::null(), 0, 0, ptr::null_mut(), 0) });

    let errors = net().error_logs;
    // SAFETY: NULL is handled.
    unsafe { rpc_register(ptr::null(), Some(record_handler)) };
    register(c"no_handler", None);
    assert_eq!(net().error_logs, errors + 2);
    assert!(!dispatch_name(c"no_handler", 0, 0, &mut []));
    assert_eq!(dispatch().calls, 0);
}

#[test]
fn reregistration_replaces_handler_and_names_are_limited() {
    let _g = serial();
    reset_state();
    register(c"ping", Some(record_handler));
    register(c"ping", Some(other_handler));
    assert!(dispatch_name(c"ping", 1, 2, &mut []));
    assert_eq!(dispatch().calls, 0);
    assert_eq!(*OTHER_CALLS.lock().unwrap(), 1);

    let name = std::ffi::CString::new(vec![b'n'; 63]).unwrap();
    register(&name, Some(record_handler));
    assert!(dispatch_name(&name, 0, 0, &mut []));
    let long = std::ffi::CString::new(vec![b'n'; 64]).unwrap();
    assert!(
        !dispatch_name(&long, 0, 0, &mut []),
        "only 63 bytes are stored"
    );
}

#[test]
fn registration_capacity_and_shutdown() {
    let _g = serial();
    reset_state();
    register(c"ping", Some(record_handler));
    register(c"ping", Some(record_handler));
    let mut accepted = 0;
    for i in 0..MAX_RPC_FUNCTIONS {
        let name = std::ffi::CString::new(format!("fn_{i:03}")).unwrap();
        register(&name, Some(record_handler));
        if !dispatch_name(&name, 0, 0, &mut []) {
            break;
        }
        accepted += 1;
    }
    assert_eq!(accepted, MAX_RPC_FUNCTIONS - 2);
    assert!(dispatch_name(c"ping", 0, 0, &mut []));

    rpc_shutdown();
    assert!(!dispatch_name(c"ping", 0, 0, &mut []));
    rpc_init();
    assert!(!dispatch_name(c"ping", 0, 0, &mut []));
}

#[test]
fn wire_round_trip_and_empty_payload() {
    let _g = serial();
    reset_state();
    register(c"ping", Some(record_handler));
    let mut payload = [9u8, 8, 7, 6];
    // SAFETY: a NUL-terminated name and a 4-byte buffer.
    unsafe { rpc_send(c"ping".as_ptr(), payload.as_mut_ptr().cast(), 4) };
    assert_eq!(net().sends.len(), 1);
    deliver(5, &last_send());
    {
        let d = dispatch();
        assert_eq!((d.calls, d.sender_id, d.request_id, d.size), (1, 5, 0, 4));
        assert_eq!(d.copy, payload);
    }
    // SAFETY: no payload.
    unsafe { rpc_send(c"ping".as_ptr(), ptr::null_mut(), 0) };
    deliver(3, &last_send());
    let d = dispatch();
    assert_eq!((d.calls, d.data, d.size), (2, 0, 0));
}

#[test]
fn malformed_packets_are_dropped() {
    let _g = serial();
    reset_state();
    register(c"ping", Some(record_handler));
    let payload = [0xABu8; 1025];
    let wire = [0u8; HEADER_SIZE];
    // SAFETY: buffers of the stated sizes, or NULL.
    unsafe {
        rpc_process_packet(0, wire.as_ptr().cast(), (HEADER_SIZE - 1) as u16);
        rpc_process_packet(0, ptr::null(), 0);
    }
    deliver(0, &build_body(b"ping", 0, 10, &payload[..2]));
    deliver(0, &build_body(b"ping", 0, 1025, &payload[..1025]));
    deliver(0, &build_body(b"nope", 0, 2, &payload[..2]));
    assert_eq!(dispatch().calls, 0);
    deliver(4, &build_body(b"ping", 9, 1024, &payload[..1024]));
    let d = dispatch();
    assert_eq!(
        (d.calls, d.sender_id, d.request_id, d.size),
        (1, 4, 9, 1024)
    );
    assert_eq!(d.copy, &payload[..1024]);
}

struct CallContext {
    calls: u32,
    request_id: u32,
    value: u32,
}

unsafe extern "C" fn on_response(request_id: u32, response: *mut Packet, user_data: *mut c_void) {
    // SAFETY: the context and packet the test passed.
    unsafe {
        let ctx = &mut *user_data.cast::<CallContext>();
        ctx.calls += 1;
        ctx.request_id = request_id;
        if let Some(v) = (*response).read_u32() {
            ctx.value = v;
        }
    }
}

#[test]
fn response_callback_dispatch() {
    let _g = serial();
    reset_state();
    let mut ctx = CallContext {
        calls: 0,
        request_id: 0,
        value: 0,
    };
    let mut params = Packet::ZERO;
    // SAFETY: valid packet and context.
    let request_id = unsafe {
        rpc_params_init(&raw mut params);
        rpc_call(
            c"remote_add".as_ptr(),
            &raw mut params,
            Some(on_response),
            (&raw mut ctx).cast(),
        )
    };
    assert_ne!(request_id, 0);
    let mut results = Packet::ZERO;
    assert!(results.write_u32(1234));
    let body = build_body(
        b"__RESPONSE__",
        request_id,
        results.write_pos,
        &results.buffer[..usize::from(results.write_pos)],
    );
    deliver(0, &body);
    assert_eq!(
        (ctx.calls, ctx.request_id, ctx.value),
        (1, request_id, 1234)
    );
    deliver(0, &body);
    assert_eq!(ctx.calls, 1, "the pending request is consumed");
}

fn read_be_u32(b: &[u8]) -> u32 {
    u32::from_be_bytes(b[..4].try_into().unwrap())
}

#[test]
fn reliable_send_resends_until_acked() {
    let _g = serial();
    reset_state();
    // SAFETY: a NUL-terminated name and a 3-byte payload.
    unsafe { rpc_send_reliable(c"hello".as_ptr(), b"xyz".as_ptr().cast_mut().cast(), 3) };
    let first = net().sends.last().cloned().unwrap();
    assert_eq!(first.1, PACKET_TYPE_RPC);
    let body = first.2;
    assert_eq!((body[0], body[1]), (RPC_FLAG_RELIABLE, 5));
    assert_eq!(&body[2..7], b"hello");
    let request_id = read_be_u32(&body[7..]);
    assert_ne!(request_id, 0);

    rpc_update(0.6);
    assert_eq!(net().sends.len(), 2, "resent after the retry interval");
    let ack = build_body(b"__ACK__", request_id, 0, &[]);
    deliver(0, &ack);
    rpc_update(0.6);
    assert_eq!(net().sends.len(), 2, "acknowledged, so not resent");

    // Without an ack it gives up after MAX_RETRIES resends.
    reset_state();
    // SAFETY: as above.
    unsafe { rpc_send_reliable(c"hello".as_ptr(), b"xyz".as_ptr().cast_mut().cast(), 3) };
    for _ in 0..10 {
        rpc_update(0.5);
    }
    assert_eq!(net().sends.len(), 1 + MAX_RETRIES as usize);
}

#[test]
fn reliable_receipt_sends_an_ack() {
    let _g = serial();
    reset_state();
    register(c"ping", Some(record_handler));
    let mut body = build_body(b"ping", 77, 0, &[]);
    body[0] = RPC_FLAG_RELIABLE;
    deliver(3, &body);
    let sends = net().sends.clone();
    assert_eq!(sends.len(), 1);
    assert_eq!((sends[0].0, sends[0].1), (3, PACKET_TYPE_RPC_ACK));
    assert_eq!(&sends[0].2[2..9], b"__ACK__");
    assert_eq!(read_be_u32(&sends[0].2[9..]), 77);
    assert_eq!(dispatch().calls, 1);
}
