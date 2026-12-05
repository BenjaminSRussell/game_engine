//! `rpc_system.c`: a table of named handlers, fire-and-forget and reliable
//! sends (resent from `rpc_update` until acknowledged), request/response
//! calls, and dispatch of received RPC packets.
//!
//! The state is process-wide, as in C. Handlers and callbacks are C
//! function pointers that may call back into this module, so the state is
//! never borrowed across a call out: every access goes through [`state`]
//! for exactly as long as one statement needs it.
//!
//! One difference: when a `__RESPONSE__` arrives without data, C hands the
//! callback a `Packet` it never initialised. This port hands it an all-zero
//! packet.

use core::cell::UnsafeCell;
use core::ffi::{CStr, c_char, c_int, c_uint, c_void};
use core::ptr;

use crate::c::{
    clog, network_client_send, network_server_broadcast, network_server_send_to_client,
};
use crate::packet::{HEADER_SIZE, MAX_PACKET_SIZE, Packet};

const MAX_RPC_FUNCTIONS: usize = 128;
const RPC_NAME_MAX_LENGTH: usize = 64;
const MAX_PENDING_REQUESTS: usize = 64;
const MAX_RELIABLE_RPC: usize = 64;
const MAX_RETRIES: i32 = 5;
const RETRY_INTERVAL: f32 = 0.5;
/// `RPC_FLAG_RELIABLE`.
pub const RPC_FLAG_RELIABLE: u8 = 1 << 0;
/// `PACKET_TYPE_RPC`.
const PACKET_TYPE_RPC: c_int = 15;
/// `PACKET_TYPE_RPC_ACK`.
const PACKET_TYPE_RPC_ACK: c_int = 23;
/// The largest payload `rpc_process_packet` accepts.
const RPC_DATA_MAX: usize = 1024;

/// `RPCHandler`.
pub type RpcHandler =
    Option<unsafe extern "C" fn(sender_id: u32, request_id: u32, data: *mut c_void, size: u32)>;
/// `RpcCallback`.
pub type RpcCallback =
    Option<unsafe extern "C" fn(request_id: u32, response: *mut Packet, user_data: *mut c_void)>;

#[derive(Clone, Copy)]
struct RpcFunction {
    name: [u8; RPC_NAME_MAX_LENGTH],
    handler: RpcHandler,
    active: bool,
}

#[derive(Clone, Copy)]
struct PendingRequest {
    request_id: u32,
    callback: RpcCallback,
    user_data: *mut c_void,
    active: bool,
}

#[derive(Clone, Copy)]
struct PendingReliable {
    packet: Packet,
    request_id: u32,
    time_since_sent: f32,
    retries: i32,
    active: bool,
    target_client_id: u32,
}

struct State {
    functions: [RpcFunction; MAX_RPC_FUNCTIONS],
    count: u32,
    pending_requests: [PendingRequest; MAX_PENDING_REQUESTS],
    pending_reliable: [PendingReliable; MAX_RELIABLE_RPC],
    next_request_id: u32,
}

const NO_FUNCTION: RpcFunction = RpcFunction {
    name: [0; RPC_NAME_MAX_LENGTH],
    handler: None,
    active: false,
};
const NO_REQUEST: PendingRequest = PendingRequest {
    request_id: 0,
    callback: None,
    user_data: ptr::null_mut(),
    active: false,
};
const NO_RELIABLE: PendingReliable = PendingReliable {
    packet: Packet::ZERO,
    request_id: 0,
    time_since_sent: 0.0,
    retries: 0,
    active: false,
    target_client_id: 0,
};

struct Global(UnsafeCell<State>);
// SAFETY: the C API is single-threaded; callers serialise access, as they
// had to with the C statics.
unsafe impl Sync for Global {}

static STATE: Global = Global(UnsafeCell::new(State {
    functions: [NO_FUNCTION; MAX_RPC_FUNCTIONS],
    count: 0,
    pending_requests: [NO_REQUEST; MAX_PENDING_REQUESTS],
    pending_reliable: [NO_RELIABLE; MAX_RELIABLE_RPC],
    next_request_id: 1,
}));

/// The RPC state. Callers must not hold the reference across a call into C
/// (a handler, a callback, a send or the logger).
#[allow(
    clippy::mut_from_ref,
    reason = "see the doc comment; C has the same contract"
)]
fn state() -> &'static mut State {
    // SAFETY: single-threaded C contract; no reference outlives a statement
    // that calls out.
    unsafe { &mut *STATE.0.get() }
}

fn stored_name(name: &[u8; RPC_NAME_MAX_LENGTH]) -> &[u8] {
    let end = name
        .iter()
        .position(|&b| b == 0)
        .unwrap_or(RPC_NAME_MAX_LENGTH);
    &name[..end]
}

/// The next request id; 0 is skipped.
fn take_request_id() -> u32 {
    let s = state();
    let mut id = s.next_request_id;
    s.next_request_id = s.next_request_id.wrapping_add(1);
    if id == 0 {
        id = s.next_request_id;
        s.next_request_id = s.next_request_id.wrapping_add(1);
    }
    id
}

/// `write_rpc_packet`: flags, name, request id, then a u16 size and the
/// bytes, starting at byte 0 (the network layer adds the header).
unsafe fn write_rpc_packet(
    packet: &mut Packet,
    name: *const c_char,
    req_id: u32,
    data: *const c_void,
    size: u32,
    flags: u8,
) -> bool {
    if name.is_null() || size > 65535 || (size > 0 && data.is_null()) {
        return false;
    }
    *packet = Packet::ZERO;
    // SAFETY: `name` is a NUL-terminated string.
    let name = unsafe { CStr::from_ptr(name) }.to_bytes();
    if !packet.write_u8(flags) || !packet.write_string(name) || !packet.write_u32(req_id) {
        return false;
    }
    if size > 0 {
        // SAFETY: `data` holds `size` bytes.
        let bytes = unsafe { core::slice::from_raw_parts(data.cast::<u8>(), size as usize) };
        if !packet.write_bytes(bytes) {
            return false;
        }
    } else if !packet.write_u16(0) {
        return false;
    }
    packet.length = packet.write_pos;
    true
}

fn send_client(packet_type: c_int, packet: &Packet, len: u16) -> c_int {
    // SAFETY: the buffer holds `len` bytes.
    unsafe { network_client_send(packet_type, packet.buffer.as_ptr().cast(), usize::from(len)) }
}

fn send_to(client_id: u32, packet_type: c_int, packet: &Packet, len: u16) -> c_int {
    // SAFETY: the buffer holds `len` bytes.
    unsafe {
        network_server_send_to_client(
            client_id,
            packet_type,
            packet.buffer.as_ptr().cast(),
            usize::from(len),
        )
    }
}

/// The internal `__RESPONSE__` handler: runs and clears the pending call.
unsafe extern "C" fn rpc_response_handler(
    _sender_id: u32,
    request_id: u32,
    data: *mut c_void,
    size: u32,
) {
    for i in 0..MAX_PENDING_REQUESTS {
        let pending = state().pending_requests[i];
        if pending.active && pending.request_id == request_id {
            if let Some(callback) = pending.callback {
                let mut response = Packet::ZERO;
                // SAFETY: `data` holds `size` bytes when non-null.
                unsafe { rpc_params_from_data(&raw mut response, data, size) };
                // SAFETY: a C callback with the arguments it was registered for.
                unsafe { callback(request_id, &raw mut response, pending.user_data) };
            }
            state().pending_requests[i].active = false;
            return;
        }
    }
}

/// `void rpc_register(const char *name, RPCHandler handler)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rpc_register(name: *const c_char, handler: RpcHandler) {
    if name.is_null() || handler.is_none() {
        clog!(ERROR, c"RPC register: invalid parameters");
        return;
    }
    if state().count as usize >= MAX_RPC_FUNCTIONS {
        clog!(ERROR, c"RPC register: maximum RPC functions reached");
        return;
    }
    // SAFETY: `name` is a NUL-terminated string.
    let wanted = unsafe { CStr::from_ptr(name) }.to_bytes();
    let count = state().count as usize;
    for i in 0..count {
        if stored_name(&state().functions[i].name) == wanted {
            clog!(
                WARN,
                c"RPC register: function '%s' already registered, updating handler",
                name
            );
            state().functions[i].handler = handler;
            return;
        }
    }
    let s = state();
    let slot = &mut s.functions[count];
    // strncpy(name, 63) and a terminating NUL.
    slot.name = [0; RPC_NAME_MAX_LENGTH];
    let n = wanted.len().min(RPC_NAME_MAX_LENGTH - 1);
    slot.name[..n].copy_from_slice(&wanted[..n]);
    slot.handler = handler;
    slot.active = true;
    s.count += 1;
    clog!(INFO, c"RPC registered: %s", name);
}

/// `bool rpc_dispatch(const char *name, uint32_t sender_id, uint32_t request_id, void *data, uint32_t size)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rpc_dispatch(
    name: *const c_char,
    sender_id: u32,
    request_id: u32,
    data: *mut c_void,
    size: u32,
) -> bool {
    if name.is_null() {
        clog!(ERROR, c"RPC dispatch: invalid name");
        return false;
    }
    // SAFETY: `name` is a NUL-terminated string.
    let wanted = unsafe { CStr::from_ptr(name) }.to_bytes();
    let s = state();
    let handler = s.functions[..s.count as usize]
        .iter()
        .find(|f| stored_name(&f.name) == wanted && f.active)
        .and_then(|f| f.handler);
    let Some(handler) = handler else {
        clog!(ERROR, c"RPC dispatch: function '%s' not found", name);
        return false;
    };
    // SAFETY: a registered C handler, called as C calls it.
    unsafe { handler(sender_id, request_id, data, size) };
    clog!(
        DEBUG,
        c"RPC dispatched: %s from client %u (req: %u)",
        name,
        sender_id as c_uint,
        request_id as c_uint,
    );
    true
}

/// `void rpc_params_init(Packet *params)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rpc_params_init(params: *mut Packet) {
    // SAFETY: NULL or a live packet.
    if let Some(p) = unsafe { params.as_mut() } {
        *p = Packet::ZERO;
    }
}

/// `void rpc_params_from_data(Packet *params, const void *data, uint32_t size)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rpc_params_from_data(params: *mut Packet, data: *const c_void, size: u32) {
    if params.is_null() || data.is_null() {
        return;
    }
    let size = (size as usize).min(MAX_PACKET_SIZE);
    // SAFETY: live packet; `data` holds at least `size` bytes.
    unsafe {
        let p = &mut *params;
        *p = Packet::ZERO;
        ptr::copy_nonoverlapping(data.cast::<u8>(), p.buffer.as_mut_ptr(), size);
        p.length = size as u16;
        p.read_pos = 0;
        p.write_pos = size as u16;
    }
}

/// `void rpc_send(const char *name, void *data, uint32_t size)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rpc_send(name: *const c_char, data: *mut c_void, size: u32) {
    if name.is_null() {
        clog!(ERROR, c"RPC send: invalid name");
        return;
    }
    let mut packet = Packet::ZERO;
    // SAFETY: as documented on write_rpc_packet.
    if !unsafe { write_rpc_packet(&mut packet, name, 0, data, size, 0) } {
        clog!(ERROR, c"RPC send: failed to serialize packet");
        return;
    }
    if send_client(PACKET_TYPE_RPC, &packet, packet.length) != 0 {
        clog!(ERROR, c"RPC send: failed to send packet");
        return;
    }
    clog!(DEBUG, c"RPC sent: %s (%u bytes)", name, size as c_uint);
}

/// `void rpc_broadcast(const char *name, void *data, uint32_t size)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rpc_broadcast(name: *const c_char, data: *mut c_void, size: u32) {
    if name.is_null() {
        clog!(ERROR, c"RPC broadcast: invalid name");
        return;
    }
    let mut packet = Packet::ZERO;
    // SAFETY: as documented on write_rpc_packet.
    if !unsafe { write_rpc_packet(&mut packet, name, 0, data, size, 0) } {
        clog!(ERROR, c"RPC broadcast: failed to serialize packet");
        return;
    }
    // SAFETY: the buffer holds `length` bytes.
    let rc = unsafe {
        network_server_broadcast(
            PACKET_TYPE_RPC,
            packet.buffer.as_ptr().cast(),
            usize::from(packet.length),
        )
    };
    if rc != 0 {
        clog!(ERROR, c"RPC broadcast: failed to broadcast packet");
        return;
    }
    clog!(DEBUG, c"RPC broadcast: %s (%u bytes)", name, size as c_uint);
}

/// `void rpc_send_to_client(uint32_t client_id, const char *name, void *data, uint32_t size)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rpc_send_to_client(
    client_id: u32,
    name: *const c_char,
    data: *mut c_void,
    size: u32,
) {
    if name.is_null() {
        clog!(ERROR, c"RPC send_to_client: invalid name");
        return;
    }
    let mut packet = Packet::ZERO;
    // SAFETY: as documented on write_rpc_packet.
    if !unsafe { write_rpc_packet(&mut packet, name, 0, data, size, 0) } {
        clog!(ERROR, c"RPC send_to_client: failed to serialize packet");
        return;
    }
    if send_to(client_id, PACKET_TYPE_RPC, &packet, packet.length) != 0 {
        clog!(
            ERROR,
            c"RPC send_to_client: failed to send packet to client %u",
            client_id as c_uint
        );
        return;
    }
    clog!(
        DEBUG,
        c"RPC sent to client %u: %s (%u bytes)",
        client_id as c_uint,
        name,
        size as c_uint,
    );
}

/// `void rpc_process_packet(uint32_t sender_id, const void *packet_data, uint16_t packet_size)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rpc_process_packet(
    sender_id: u32,
    packet_data: *const c_void,
    packet_size: u16,
) {
    if packet_data.is_null() || usize::from(packet_size) < HEADER_SIZE {
        clog!(ERROR, c"RPC process: invalid packet data");
        return;
    }
    let mut packet = Packet::ZERO;
    // SAFETY: `packet_data` holds `packet_size` bytes.
    if !unsafe { crate::packet::packet_init_read(&raw mut packet, packet_data, packet_size) } {
        clog!(ERROR, c"RPC process: failed to read packet");
        return;
    }
    let Some(flags) = packet.read_u8() else {
        clog!(ERROR, c"RPC process: failed to read flags");
        return;
    };
    let mut rpc_name = [0u8; RPC_NAME_MAX_LENGTH];
    if !packet.read_string(&mut rpc_name) {
        clog!(ERROR, c"RPC process: failed to read RPC name");
        return;
    }
    let Some(request_id) = packet.read_u32() else {
        clog!(ERROR, c"RPC process: failed to read Request ID");
        return;
    };
    let name = stored_name(&rpc_name);

    if name == b"__ACK__" {
        if let Some(p) = state()
            .pending_reliable
            .iter_mut()
            .find(|p| p.active && p.request_id == request_id)
        {
            p.active = false;
            clog!(
                DEBUG,
                c"RPC reliable: ACK received for ID %u",
                request_id as c_uint
            );
        }
        return;
    }

    if flags & RPC_FLAG_RELIABLE != 0 {
        let mut ack = Packet::ZERO;
        // SAFETY: a literal name and no data.
        if unsafe { write_rpc_packet(&mut ack, c"__ACK__".as_ptr(), request_id, ptr::null(), 0, 0) }
        {
            if sender_id == 0 {
                send_client(PACKET_TYPE_RPC_ACK, &ack, ack.length);
            } else {
                send_to(sender_id, PACKET_TYPE_RPC_ACK, &ack, ack.length);
            }
        }
    }

    let Some(data_size) = packet.read_u16() else {
        clog!(ERROR, c"RPC process: failed to read data size");
        return;
    };
    if usize::from(data_size) > RPC_DATA_MAX {
        clog!(ERROR, c"RPC process: data too large");
        return;
    }
    let mut rpc_data = [0u8; RPC_DATA_MAX];
    if data_size > 0 {
        if u32::from(packet.read_pos) + u32::from(data_size) > u32::from(packet.length) {
            clog!(ERROR, c"RPC process: incomplete data");
            return;
        }
        let at = usize::from(packet.read_pos);
        rpc_data[..usize::from(data_size)]
            .copy_from_slice(&packet.buffer[at..at + usize::from(data_size)]);
    }
    let data = if data_size > 0 {
        rpc_data.as_mut_ptr().cast()
    } else {
        ptr::null_mut()
    };
    // SAFETY: `rpc_name` is NUL-terminated; `data` holds `data_size` bytes.
    unsafe {
        rpc_dispatch(
            rpc_name.as_ptr().cast(),
            sender_id,
            request_id,
            data,
            u32::from(data_size),
        )
    };
}

/// `void rpc_update(float delta_time)`: resends unacknowledged reliable
/// packets every `RETRY_INTERVAL` seconds, up to `MAX_RETRIES` times.
#[unsafe(no_mangle)]
pub extern "C" fn rpc_update(delta_time: f32) {
    for i in 0..MAX_RELIABLE_RPC {
        let p = &mut state().pending_reliable[i];
        if !p.active {
            continue;
        }
        p.time_since_sent += delta_time;
        if p.time_since_sent < RETRY_INTERVAL {
            continue;
        }
        p.time_since_sent = 0.0;
        p.retries += 1;
        let (request_id, target) = (p.request_id, p.target_client_id);
        if p.retries > MAX_RETRIES {
            clog!(
                WARN,
                c"RPC reliable: failed to send after retries (ID: %u)",
                request_id as c_uint
            );
            state().pending_reliable[i].active = false;
        } else {
            let packet = p.packet;
            if target == 0 {
                send_client(PACKET_TYPE_RPC, &packet, packet.length);
            } else {
                send_to(target, PACKET_TYPE_RPC, &packet, packet.length);
            }
            clog!(
                DEBUG,
                c"RPC reliable: resending ID %u",
                request_id as c_uint
            );
        }
    }
}

fn enqueue_reliable_packet(packet: &Packet, req_id: u32, target_client_id: u32) {
    if let Some(slot) = state().pending_reliable.iter_mut().find(|p| !p.active) {
        *slot = PendingReliable {
            packet: *packet,
            request_id: req_id,
            time_since_sent: 0.0,
            retries: 0,
            active: true,
            target_client_id,
        };
    } else {
        clog!(ERROR, c"RPC reliable: max pending reached");
    }
}

/// `void rpc_send_reliable(const char *name, void *data, uint32_t size)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rpc_send_reliable(name: *const c_char, data: *mut c_void, size: u32) {
    let req_id = take_request_id();
    let mut packet = Packet::ZERO;
    // SAFETY: as documented on write_rpc_packet.
    if !unsafe { write_rpc_packet(&mut packet, name, req_id, data, size, RPC_FLAG_RELIABLE) } {
        clog!(ERROR, c"RPC reliable: failed to serialize packet");
        return;
    }
    enqueue_reliable_packet(&packet, req_id, 0);
    if send_client(PACKET_TYPE_RPC, &packet, packet.length) != 0 {
        clog!(ERROR, c"RPC reliable: failed to send packet");
    }
}

/// `void rpc_broadcast_reliable(const char *name, void *data, uint32_t size)`:
/// not reliable yet; warns and broadcasts.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rpc_broadcast_reliable(name: *const c_char, data: *mut c_void, size: u32) {
    clog!(
        WARN,
        c"RPC reliable broadcast not fully implemented (unreliable fallback)"
    );
    // SAFETY: forwarded unchanged.
    unsafe { rpc_broadcast(name, data, size) };
}

/// `void rpc_send_to_client_reliable(uint32_t client_id, const char *name, void *data, uint32_t size)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rpc_send_to_client_reliable(
    client_id: u32,
    name: *const c_char,
    data: *mut c_void,
    size: u32,
) {
    let req_id = take_request_id();
    let mut packet = Packet::ZERO;
    // SAFETY: as documented on write_rpc_packet.
    if !unsafe { write_rpc_packet(&mut packet, name, req_id, data, size, RPC_FLAG_RELIABLE) } {
        clog!(ERROR, c"RPC reliable: failed to serialize packet");
        return;
    }
    enqueue_reliable_packet(&packet, req_id, client_id);
    if send_to(client_id, PACKET_TYPE_RPC, &packet, packet.length) != 0 {
        clog!(
            ERROR,
            c"RPC reliable: failed to send packet to client %u",
            client_id as c_uint
        );
    }
}

/// `uint32_t rpc_call(const char *name, Packet *params, RpcCallback callback, void *user_data)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rpc_call(
    name: *const c_char,
    params: *mut Packet,
    callback: RpcCallback,
    user_data: *mut c_void,
) -> u32 {
    let req_id = take_request_id();
    if callback.is_some() {
        let Some(slot) = state().pending_requests.iter_mut().find(|p| !p.active) else {
            clog!(ERROR, c"RPC call: max pending requests reached");
            return 0;
        };
        *slot = PendingRequest {
            request_id: req_id,
            callback,
            user_data,
            active: true,
        };
    }
    // C uses the params buffer as the payload, with write_pos as its size.
    // SAFETY: NULL or a live packet.
    let (data, size) = match unsafe { params.as_ref() } {
        Some(p) => (p.buffer.as_ptr().cast::<c_void>(), u32::from(p.write_pos)),
        None => (ptr::null(), 0),
    };
    let mut packet = Packet::ZERO;
    // SAFETY: as documented on write_rpc_packet.
    if !unsafe { write_rpc_packet(&mut packet, name, req_id, data, size, RPC_FLAG_RELIABLE) } {
        clog!(ERROR, c"RPC call: failed to serialize packet");
        if callback.is_some() {
            if let Some(p) = state()
                .pending_requests
                .iter_mut()
                .find(|p| p.active && p.request_id == req_id)
            {
                p.active = false;
            }
        }
        return 0;
    }
    enqueue_reliable_packet(&packet, req_id, 0);
    if send_client(PACKET_TYPE_RPC, &packet, packet.length) != 0 {
        clog!(ERROR, c"RPC call: failed to send packet");
    }
    req_id
}

/// `void rpc_reply(uint32_t target_id, uint32_t request_id, Packet *results)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rpc_reply(target_id: u32, request_id: u32, results: *mut Packet) {
    // SAFETY: NULL or a live packet.
    let (data, size) = match unsafe { results.as_ref() } {
        Some(p) => (p.buffer.as_ptr().cast::<c_void>(), u32::from(p.write_pos)),
        None => (ptr::null(), 0),
    };
    let mut packet = Packet::ZERO;
    // SAFETY: as documented on write_rpc_packet.
    if !unsafe {
        write_rpc_packet(
            &mut packet,
            c"__RESPONSE__".as_ptr(),
            request_id,
            data,
            size,
            0,
        )
    } {
        clog!(ERROR, c"RPC reply: failed to serialize packet");
        return;
    }
    if target_id == 0 {
        send_client(PACKET_TYPE_RPC, &packet, packet.length);
    } else {
        send_to(target_id, PACKET_TYPE_RPC, &packet, packet.length);
    }
}

fn clear_state() {
    let s = state();
    s.functions = [NO_FUNCTION; MAX_RPC_FUNCTIONS];
    s.count = 0;
    s.pending_requests = [NO_REQUEST; MAX_PENDING_REQUESTS];
    s.pending_reliable = [NO_RELIABLE; MAX_RELIABLE_RPC];
}

/// `void rpc_init(void)`: clears the tables (not the request id counter)
/// and registers the internal `__RESPONSE__` handler.
#[unsafe(no_mangle)]
pub extern "C" fn rpc_init() {
    clear_state();
    // SAFETY: a literal name and a handler with the C signature.
    unsafe { rpc_register(c"__RESPONSE__".as_ptr(), Some(rpc_response_handler)) };
    clog!(INFO, c"RPC system initialized");
}

/// `void rpc_shutdown(void)`.
#[unsafe(no_mangle)]
pub extern "C" fn rpc_shutdown() {
    clear_state();
    clog!(INFO, c"RPC system shutdown");
}

#[cfg(test)]
mod tests;
