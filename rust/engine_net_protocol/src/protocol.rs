//! Port of `src/engine/network/protocol/network_protocol.c`.
//!
//! The structs keep the C layout (`network/protocol/network_protocol.h`):
//! C code reads `NetworkProtocol` fields and its connection array directly,
//! so both are allocated with the C allocator.
//!
//! Behaviour kept from the C code:
//! - `protocol_send_packet` builds a packet it never sends (the socket layer
//!   is a TODO in C), so only its observable effects are ported: the checks,
//!   the sequence number, and the per-connection and global counters.
//! - The fragment-reassembly table in C is never filled (nothing activates a
//!   context, and `protocol_send_fragmented` / `protocol_reassemble_fragments`
//!   are declared but not defined), so its cleanup loops do nothing and are
//!   not ported.
//! - `protocol_receive_packet` always returns false.
//! - The header checksum covers the raw bytes of `PacketHeader` before the
//!   `checksum` field, padding included, as in C.

use crate::c::{self, clog};
use core::ffi::{c_char, c_int, c_uint, c_void};
use core::mem::{offset_of, size_of};
use core::ptr;

/// `NETWORK_PROTOCOL_VERSION`.
pub const NETWORK_PROTOCOL_VERSION: u8 = 1;
/// `MAX_PACKET_SIZE`.
pub const MAX_PACKET_SIZE: usize = 1400;
/// `MAX_MESSAGE_TYPES`.
pub const MAX_MESSAGE_TYPES: usize = 64;
/// `PACKET_HEADER_WIRE_SIZE`.
pub const PACKET_HEADER_WIRE_SIZE: usize = 15;
/// Payload room in a `NetworkPacket`.
pub const MAX_PAYLOAD: usize = MAX_PACKET_SIZE - size_of::<PacketHeader>();
/// `PACKET_FLAG_RELIABLE` (`core/math/types.h`).
pub const PACKET_FLAG_RELIABLE: u8 = 1 << 2;
/// `PACKET_FLAG_FRAGMENTED` (`core/math/types.h`).
pub const PACKET_FLAG_FRAGMENTED: u8 = 1 << 4;
/// `MSG_CONNECT`.
pub const MSG_CONNECT: c_uint = 1;
/// `MSG_HEARTBEAT`.
pub const MSG_HEARTBEAT: c_uint = 3;
/// `CONN_DISCONNECTED`.
pub const CONN_DISCONNECTED: c_uint = 0;
/// `CONN_CONNECTED`.
pub const CONN_CONNECTED: c_uint = 2;

/// `NetworkAddress`.
#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct NetworkAddress {
    /// IPv4 address, host byte order.
    pub address: u32,
    /// Port.
    pub port: u16,
}

/// `PacketHeader` (in memory; the wire form is 15 bytes).
#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct PacketHeader {
    /// `protocol_version`.
    pub protocol_version: u8,
    /// `message_type`.
    pub message_type: u8,
    /// `sequence_number`.
    pub sequence_number: u16,
    /// `ack_number`.
    pub ack_number: u16,
    /// `timestamp`.
    pub timestamp: u32,
    /// `flags`.
    pub flags: u8,
    /// `data_size`.
    pub data_size: u16,
    /// `checksum`.
    pub checksum: u16,
}

/// `NetworkPacket`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct NetworkPacket {
    /// `header`.
    pub header: PacketHeader,
    /// `data`.
    pub data: [u8; MAX_PACKET_SIZE - 20],
    /// `from_address`.
    pub from_address: NetworkAddress,
    /// `to_address`.
    pub to_address: NetworkAddress,
    /// `receive_time`.
    pub receive_time: f32,
}

/// `NetworkConnection`.
#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct NetworkConnection {
    /// `address`.
    pub address: NetworkAddress,
    /// `state` (`ConnectionState`).
    pub state: c_uint,
    /// `client_id`.
    pub client_id: u32,
    /// `last_sequence`.
    pub last_sequence: u16,
    /// `remote_sequence`.
    pub remote_sequence: u16,
    /// `last_acked_sequence`.
    pub last_acked_sequence: u32,
    /// `last_heartbeat_time`.
    pub last_heartbeat_time: f32,
    /// `rtt`.
    pub rtt: f32,
    /// `packet_loss`.
    pub packet_loss: f32,
    /// `packets_sent`.
    pub packets_sent: u32,
    /// `packets_received`.
    pub packets_received: u32,
    /// `packets_lost`.
    pub packets_lost: u32,
}

/// `ProtocolStats`.
#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct ProtocolStats {
    /// `packets_sent`.
    pub packets_sent: u32,
    /// `packets_received`.
    pub packets_received: u32,
    /// `packets_lost`.
    pub packets_lost: u32,
    /// `bytes_sent`.
    pub bytes_sent: u32,
    /// `bytes_received`.
    pub bytes_received: u32,
    /// `average_rtt`.
    pub average_rtt: f32,
    /// `packet_loss_rate`.
    pub packet_loss_rate: f32,
    /// `connections_active`.
    pub connections_active: u32,
}

/// `MessageHandler`.
pub type MessageHandler =
    Option<unsafe extern "C" fn(packet: *const NetworkPacket, user_data: *mut c_void) -> bool>;

/// `ProtocolConfig`.
#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct ProtocolConfig {
    /// `port`.
    pub port: u16,
    /// `max_connections`.
    pub max_connections: u32,
    /// `heartbeat_interval`.
    pub heartbeat_interval: f32,
    /// `connection_timeout`.
    pub connection_timeout: f32,
    /// `rtt_smoothing_factor`.
    pub rtt_smoothing_factor: f32,
    /// `enable_compression`.
    pub enable_compression: bool,
    /// `enable_encryption`.
    pub enable_encryption: bool,
    /// `encryption_key`.
    pub encryption_key: [u8; 32],
}

/// `NetworkProtocol`.
#[repr(C)]
pub struct NetworkProtocol {
    /// `config`.
    pub config: ProtocolConfig,
    /// `connections`: `max_connections` slots from `malloc`.
    pub connections: *mut NetworkConnection,
    /// `connection_count`.
    pub connection_count: u32,
    /// `max_connections`.
    pub max_connections: u32,
    /// `message_handlers`.
    pub message_handlers: [MessageHandler; MAX_MESSAGE_TYPES],
    /// `handler_user_data`.
    pub handler_user_data: [*mut c_void; MAX_MESSAGE_TYPES],
    /// `stats`.
    pub stats: ProtocolStats,
    /// `next_sequence`.
    pub next_sequence: u16,
    /// `is_server`.
    pub is_server: bool,
    /// `is_initialized`.
    pub is_initialized: bool,
}

const _: () = {
    assert!(size_of::<NetworkAddress>() == 8);
    assert!(size_of::<PacketHeader>() == 20);
    assert!(offset_of!(PacketHeader, checksum) == 16);
    assert!(size_of::<NetworkPacket>() == 1420);
    assert!(offset_of!(NetworkPacket, from_address) == 1400);
    assert!(size_of::<NetworkConnection>() == 48);
    assert!(size_of::<ProtocolStats>() == 32);
    assert!(size_of::<ProtocolConfig>() == 56);
};
#[cfg(target_pointer_width = "64")]
const _: () = {
    assert!(offset_of!(NetworkProtocol, connections) == 56);
    assert!(offset_of!(NetworkProtocol, stats) == 1096);
    assert!(offset_of!(NetworkProtocol, next_sequence) == 1128);
    assert!(size_of::<NetworkProtocol>() == 1136);
};

impl NetworkProtocol {
    /// The connection slots.
    pub fn connections(&self) -> &[NetworkConnection] {
        if self.connections.is_null() {
            return &[];
        }
        // SAFETY: `max_connections` slots, allocated by protocol_create.
        unsafe { core::slice::from_raw_parts(self.connections, self.max_connections as usize) }
    }

    fn connections_mut(&mut self) -> &mut [NetworkConnection] {
        if self.connections.is_null() {
            return &mut [];
        }
        // SAFETY: as above.
        unsafe { core::slice::from_raw_parts_mut(self.connections, self.max_connections as usize) }
    }
}

/// `NetworkProtocol *protocol_create(const ProtocolConfig *, bool is_server)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn protocol_create(
    config: *const ProtocolConfig,
    is_server: bool,
) -> *mut NetworkProtocol {
    // SAFETY: the C allocator.
    let p = unsafe { c::malloc(size_of::<NetworkProtocol>()) }.cast::<NetworkProtocol>();
    if p.is_null() {
        clog!(ERROR, c"Failed to allocate network protocol");
        return ptr::null_mut();
    }
    // SAFETY: a fresh allocation of the right size; all zeros is valid.
    unsafe { ptr::write_bytes(p, 0, 1) };
    // SAFETY: zeroed above.
    let protocol = unsafe { &mut *p };
    // SAFETY: NULL or a live config.
    protocol.config = match unsafe { config.as_ref() } {
        Some(c) => *c,
        None => ProtocolConfig {
            port: if is_server { 7777 } else { 0 },
            max_connections: if is_server { 64 } else { 1 },
            heartbeat_interval: 1.0,
            connection_timeout: 10.0,
            rtt_smoothing_factor: 0.1,
            ..ProtocolConfig::default()
        },
    };
    protocol.max_connections = protocol.config.max_connections;
    let bytes = size_of::<NetworkConnection>() * protocol.max_connections as usize;
    // SAFETY: the C allocator.
    let conns = unsafe { c::malloc(bytes) }.cast::<NetworkConnection>();
    if conns.is_null() {
        clog!(ERROR, c"Failed to allocate connection array");
        // SAFETY: allocated above.
        unsafe { c::free(p.cast()) };
        return ptr::null_mut();
    }
    // SAFETY: `bytes` bytes just allocated.
    unsafe { ptr::write_bytes(conns.cast::<u8>(), 0, bytes) };
    protocol.connections = conns;
    protocol.is_server = is_server;
    protocol.next_sequence = 1;
    clog!(
        INFO,
        c"Network protocol created (server: %s, max_connections: %u)",
        if is_server { c"true" } else { c"false" }.as_ptr(),
        protocol.max_connections as c_uint
    );
    p
}

/// `void protocol_destroy(NetworkProtocol *)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn protocol_destroy(protocol: *mut NetworkProtocol) {
    if protocol.is_null() {
        return;
    }
    // SAFETY: a protocol from protocol_create.
    unsafe {
        c::free((*protocol).connections.cast());
        c::free(protocol.cast());
    }
    clog!(INFO, c"Network protocol destroyed");
}

/// `bool protocol_initialize(NetworkProtocol *)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn protocol_initialize(protocol: *mut NetworkProtocol) -> bool {
    // SAFETY: NULL or a live protocol.
    let Some(p) = (unsafe { protocol.as_mut() }) else {
        return false;
    };
    p.is_initialized = true;
    clog!(
        INFO,
        c"Network protocol initialized on port %u",
        c_uint::from(p.config.port)
    );
    true
}

/// `void protocol_shutdown(NetworkProtocol *)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn protocol_shutdown(protocol: *mut NetworkProtocol) {
    // SAFETY: NULL or a live protocol.
    let Some(p) = (unsafe { protocol.as_mut() }) else {
        return;
    };
    for i in 0..p.max_connections {
        if p.connections()[i as usize].state != CONN_DISCONNECTED {
            remove_connection(p, i);
        }
    }
    p.is_initialized = false;
    clog!(INFO, c"Network protocol shutdown");
}

/// `void protocol_update(NetworkProtocol *, float current_time)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn protocol_update(protocol: *mut NetworkProtocol, current_time: f32) {
    // SAFETY: NULL or a live protocol.
    let Some(p) = (unsafe { protocol.as_mut() }) else {
        return;
    };
    if !p.is_initialized {
        return;
    }
    for i in 0..p.max_connections {
        let conn = p.connections()[i as usize];
        if conn.state != CONN_CONNECTED {
            continue;
        }
        if current_time - conn.last_heartbeat_time > p.config.connection_timeout {
            clog!(WARN, c"Connection %u timed out", i as c_uint);
            remove_connection(p, i);
        } else if current_time - conn.last_heartbeat_time > p.config.heartbeat_interval {
            send_packet(p, i, MSG_HEARTBEAT, ptr::null(), 0, PACKET_FLAG_RELIABLE);
            p.connections_mut()[i as usize].last_heartbeat_time = current_time;
        }
    }
}

fn add_connection(p: &mut NetworkProtocol, address: &NetworkAddress) -> u32 {
    let Some(i) = p
        .connections()
        .iter()
        .position(|c| c.state == CONN_DISCONNECTED)
    else {
        clog!(WARN, c"Failed to add connection - server full");
        return u32::MAX;
    };
    let conn = &mut p.connections_mut()[i];
    conn.address = *address;
    conn.state = CONN_CONNECTED;
    conn.client_id = i as u32;
    conn.last_heartbeat_time = 0.0;
    conn.rtt = 0.0;
    conn.packet_loss = 0.0;
    conn.packets_sent = 0;
    conn.packets_received = 0;
    conn.packets_lost = 0;
    p.connection_count = p.connection_count.wrapping_add(1);
    p.stats.connections_active = p.stats.connections_active.wrapping_add(1);
    let a = address.address;
    clog!(
        INFO,
        c"Connection %u added from %u.%u.%u.%u:%u",
        i as c_uint,
        (a >> 24) & 0xFF,
        (a >> 16) & 0xFF,
        (a >> 8) & 0xFF,
        a & 0xFF,
        c_uint::from(address.port)
    );
    i as u32
}

/// `uint32_t protocol_add_connection(NetworkProtocol *, const NetworkAddress *)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn protocol_add_connection(
    protocol: *mut NetworkProtocol,
    address: *const NetworkAddress,
) -> u32 {
    // SAFETY: NULL or live pointers.
    match unsafe { (protocol.as_mut(), address.as_ref()) } {
        (Some(p), Some(a)) => add_connection(p, a),
        _ => u32::MAX,
    }
}

fn remove_connection(p: &mut NetworkProtocol, id: u32) -> bool {
    if id >= p.max_connections {
        return false;
    }
    if p.connections()[id as usize].state == CONN_DISCONNECTED {
        return false;
    }
    clog!(INFO, c"Connection %u removed", id as c_uint);
    p.connections_mut()[id as usize].state = CONN_DISCONNECTED;
    p.connection_count = p.connection_count.wrapping_sub(1);
    p.stats.connections_active = p.stats.connections_active.wrapping_sub(1);
    true
}

/// `bool protocol_remove_connection(NetworkProtocol *, uint32_t)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn protocol_remove_connection(
    protocol: *mut NetworkProtocol,
    connection_id: u32,
) -> bool {
    // SAFETY: NULL or a live protocol.
    unsafe { protocol.as_mut() }.is_some_and(|p| remove_connection(p, connection_id))
}

/// `NetworkConnection *protocol_get_connection(NetworkProtocol *, uint32_t)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn protocol_get_connection(
    protocol: *mut NetworkProtocol,
    connection_id: u32,
) -> *mut NetworkConnection {
    // SAFETY: NULL or a live protocol.
    let Some(p) = (unsafe { protocol.as_mut() }) else {
        return ptr::null_mut();
    };
    if connection_id >= p.max_connections {
        return ptr::null_mut();
    }
    let conn = &mut p.connections_mut()[connection_id as usize];
    if conn.state == CONN_DISCONNECTED {
        ptr::null_mut()
    } else {
        conn
    }
}

fn find_by_address(p: &NetworkProtocol, address: &NetworkAddress) -> Option<usize> {
    p.connections()
        .iter()
        .position(|c| c.state != CONN_DISCONNECTED && c.address == *address)
}

/// `NetworkConnection *protocol_find_connection_by_address(...)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn protocol_find_connection_by_address(
    protocol: *mut NetworkProtocol,
    address: *const NetworkAddress,
) -> *mut NetworkConnection {
    // SAFETY: NULL or live pointers.
    match unsafe { (protocol.as_mut(), address.as_ref()) } {
        (Some(p), Some(a)) => match find_by_address(p, a) {
            Some(i) => &raw mut p.connections_mut()[i],
            None => ptr::null_mut(),
        },
        _ => ptr::null_mut(),
    }
}

/// The observable part of `protocol_send_packet` (see the module docs).
fn send_packet(
    p: &mut NetworkProtocol,
    id: u32,
    _message_type: c_uint,
    _data: *const c_void,
    data_size: u16,
    _flags: u8,
) -> bool {
    if id >= p.max_connections || usize::from(data_size) > MAX_PAYLOAD {
        return false;
    }
    if p.connections()[id as usize].state != CONN_CONNECTED {
        return false;
    }
    p.next_sequence = p.next_sequence.wrapping_add(1);
    let conn = &mut p.connections_mut()[id as usize];
    conn.packets_sent = conn.packets_sent.wrapping_add(1);
    p.stats.packets_sent = p.stats.packets_sent.wrapping_add(1);
    p.stats.bytes_sent = p
        .stats
        .bytes_sent
        .wrapping_add(size_of::<PacketHeader>() as u32 + u32::from(data_size));
    true
}

/// `bool protocol_send_packet(NetworkProtocol *, uint32_t, MessageType,
/// const void *, uint16_t, uint8_t)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn protocol_send_packet(
    protocol: *mut NetworkProtocol,
    connection_id: u32,
    message_type: c_uint,
    data: *const c_void,
    data_size: u16,
    flags: u8,
) -> bool {
    // SAFETY: NULL or a live protocol.
    unsafe { protocol.as_mut() }
        .is_some_and(|p| send_packet(p, connection_id, message_type, data, data_size, flags))
}

/// `bool protocol_broadcast_packet(NetworkProtocol *, MessageType,
/// const void *, uint16_t, uint8_t)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn protocol_broadcast_packet(
    protocol: *mut NetworkProtocol,
    message_type: c_uint,
    data: *const c_void,
    data_size: u16,
    flags: u8,
) -> bool {
    // SAFETY: NULL or a live protocol.
    let Some(p) = (unsafe { protocol.as_mut() }) else {
        return false;
    };
    let mut success = true;
    for i in 0..p.max_connections {
        if p.connections()[i as usize].state == CONN_CONNECTED
            && !send_packet(p, i, message_type, data, data_size, flags)
        {
            success = false;
        }
    }
    success
}

/// `bool protocol_receive_packet(NetworkProtocol *, NetworkPacket *)`: no
/// socket layer yet, so never a packet.
#[unsafe(no_mangle)]
pub extern "C" fn protocol_receive_packet(
    _protocol: *mut NetworkProtocol,
    _out_packet: *mut NetworkPacket,
) -> bool {
    false
}

/// `void protocol_process_packet(NetworkProtocol *, const NetworkPacket *)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn protocol_process_packet(
    protocol: *mut NetworkProtocol,
    packet: *const NetworkPacket,
) {
    if protocol.is_null() || packet.is_null() {
        return;
    }
    // SAFETY: a live packet.
    if !unsafe { validate_packet(packet) } {
        clog!(WARN, c"Invalid packet received");
        return;
    }
    // SAFETY: a live packet; the handler below may read it again, so only
    // copies are taken here.
    let (header, from, receive_time) = unsafe {
        (
            (*packet).header,
            (*packet).from_address,
            (*packet).receive_time,
        )
    };
    let handler;
    let user_data;
    {
        // SAFETY: a live protocol; this borrow ends before the handler runs.
        let p = unsafe { &mut *protocol };
        let Some(i) = find_by_address(p, &from) else {
            if c_uint::from(header.message_type) == MSG_CONNECT && p.is_server {
                let id = add_connection(p, &from);
                if id != u32::MAX {
                    send_packet(p, id, MSG_CONNECT, ptr::null(), 0, PACKET_FLAG_RELIABLE);
                }
            }
            return;
        };
        let smoothing = p.config.rtt_smoothing_factor;
        let conn = &mut p.connections_mut()[i];
        conn.packets_received = conn.packets_received.wrapping_add(1);
        conn.remote_sequence = header.sequence_number;
        conn.last_heartbeat_time = receive_time;
        if header.ack_number > 0 {
            conn.rtt = conn.rtt * (1.0 - smoothing) + 0.1 * smoothing;
        }
        p.stats.packets_received = p.stats.packets_received.wrapping_add(1);
        p.stats.bytes_received = p
            .stats
            .bytes_received
            .wrapping_add(size_of::<PacketHeader>() as u32 + u32::from(header.data_size));
        if header.flags & PACKET_FLAG_FRAGMENTED != 0 {
            return;
        }
        let t = usize::from(header.message_type);
        if t >= MAX_MESSAGE_TYPES {
            return;
        }
        handler = p.message_handlers[t];
        user_data = p.handler_user_data[t];
    }
    if let Some(h) = handler {
        // SAFETY: a C handler with the arguments it was registered for.
        unsafe { h(packet, user_data) };
    }
}

/// `void protocol_register_handler(NetworkProtocol *, MessageType,
/// MessageHandler, void *)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn protocol_register_handler(
    protocol: *mut NetworkProtocol,
    message_type: c_uint,
    handler: MessageHandler,
    user_data: *mut c_void,
) {
    // SAFETY: NULL or a live protocol.
    let Some(p) = (unsafe { protocol.as_mut() }) else {
        return;
    };
    if message_type as usize >= MAX_MESSAGE_TYPES {
        return;
    }
    p.message_handlers[message_type as usize] = handler;
    p.handler_user_data[message_type as usize] = user_data;
    clog!(
        INFO,
        c"Registered handler for message type %u",
        message_type
    );
}

/// `void protocol_unregister_handler(NetworkProtocol *, MessageType)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn protocol_unregister_handler(
    protocol: *mut NetworkProtocol,
    message_type: c_uint,
) {
    // SAFETY: NULL or a live protocol.
    let Some(p) = (unsafe { protocol.as_mut() }) else {
        return;
    };
    if message_type as usize >= MAX_MESSAGE_TYPES {
        return;
    }
    p.message_handlers[message_type as usize] = None;
    p.handler_user_data[message_type as usize] = ptr::null_mut();
    clog!(
        INFO,
        c"Unregistered handler for message type %u",
        message_type
    );
}

/// One's-complement sum of native-endian 16-bit words (plus a trailing odd
/// byte), as `calculate_checksum` computes it.
pub fn checksum(bytes: &[u8]) -> u16 {
    if bytes.is_empty() {
        return 0;
    }
    let mut sum: u32 = 0;
    for w in bytes.chunks_exact(2) {
        sum = sum.wrapping_add(u32::from(u16::from_ne_bytes([w[0], w[1]])));
    }
    if bytes.len() % 2 == 1 {
        sum = sum.wrapping_add(u32::from(bytes[bytes.len() - 1]));
    }
    while sum >> 16 != 0 {
        sum = (sum & 0xFFFF) + (sum >> 16);
    }
    !(sum as u16)
}

/// `uint16_t calculate_checksum(const void *, size_t)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn calculate_checksum(data: *const c_void, size: usize) -> u16 {
    if data.is_null() || size == 0 {
        return 0;
    }
    // SAFETY: `size` readable bytes.
    checksum(unsafe { core::slice::from_raw_parts(data.cast::<u8>(), size) })
}

/// `packet_wire_checksum`: the header bytes before `checksum` (padding
/// included), XOR the payload's checksum.
///
/// # Safety
/// `header` must point to a readable `PacketHeader`.
unsafe fn wire_checksum(header: *const PacketHeader, data: &[u8]) -> u16 {
    // SAFETY: the header's bytes up to the checksum field.
    let head = unsafe {
        core::slice::from_raw_parts(header.cast::<u8>(), offset_of!(PacketHeader, checksum))
    };
    checksum(data) ^ checksum(head)
}

/// `bool validate_packet(const NetworkPacket *)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn validate_packet(packet: *const NetworkPacket) -> bool {
    if packet.is_null() {
        return false;
    }
    // SAFETY: a live packet.
    let header = unsafe { (*packet).header };
    if header.protocol_version != NETWORK_PROTOCOL_VERSION {
        return false;
    }
    let size = usize::from(header.data_size);
    if size > MAX_PAYLOAD {
        return false;
    }
    // SAFETY: a live packet; `size` fits in `data`.
    let calculated = unsafe {
        let data = core::slice::from_raw_parts((&raw const (*packet).data).cast::<u8>(), size);
        wire_checksum(&raw const (*packet).header, data)
    };
    header.checksum == calculated
}

/// The 15-byte little-endian wire form of a header.
pub fn header_to_wire(h: &PacketHeader) -> [u8; PACKET_HEADER_WIRE_SIZE] {
    let mut b = [0u8; PACKET_HEADER_WIRE_SIZE];
    b[0] = h.protocol_version;
    b[1] = h.message_type;
    b[2..4].copy_from_slice(&h.sequence_number.to_le_bytes());
    b[4..6].copy_from_slice(&h.ack_number.to_le_bytes());
    b[6..10].copy_from_slice(&h.timestamp.to_le_bytes());
    b[10] = h.flags;
    b[11..13].copy_from_slice(&h.data_size.to_le_bytes());
    b[13..15].copy_from_slice(&h.checksum.to_le_bytes());
    b
}

/// Reads the 15-byte wire form.
pub fn header_from_wire(b: &[u8; PACKET_HEADER_WIRE_SIZE]) -> PacketHeader {
    PacketHeader {
        protocol_version: b[0],
        message_type: b[1],
        sequence_number: u16::from_le_bytes([b[2], b[3]]),
        ack_number: u16::from_le_bytes([b[4], b[5]]),
        timestamp: u32::from_le_bytes([b[6], b[7], b[8], b[9]]),
        flags: b[10],
        data_size: u16::from_le_bytes([b[11], b[12]]),
        checksum: u16::from_le_bytes([b[13], b[14]]),
    }
}

/// `void serialize_packet_header(const PacketHeader *, uint8_t *buffer)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn serialize_packet_header(header: *const PacketHeader, buffer: *mut u8) {
    if header.is_null() || buffer.is_null() {
        return;
    }
    // SAFETY: a live header and 15 writable bytes.
    unsafe {
        let wire = header_to_wire(&*header);
        ptr::copy_nonoverlapping(wire.as_ptr(), buffer, PACKET_HEADER_WIRE_SIZE);
    }
}

/// `bool deserialize_packet_header(const uint8_t *buffer, PacketHeader *)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn deserialize_packet_header(
    buffer: *const u8,
    header: *mut PacketHeader,
) -> bool {
    if buffer.is_null() || header.is_null() {
        return false;
    }
    // SAFETY: 15 readable bytes and a live header. The header is zeroed
    // first, padding included, as the C memset does; the fields are then
    // stored one by one so the padding stays zero.
    unsafe {
        let h = header_from_wire(&*buffer.cast::<[u8; PACKET_HEADER_WIRE_SIZE]>());
        ptr::write_bytes(header, 0, 1);
        (*header).protocol_version = h.protocol_version;
        (*header).message_type = h.message_type;
        (*header).sequence_number = h.sequence_number;
        (*header).ack_number = h.ack_number;
        (*header).timestamp = h.timestamp;
        (*header).flags = h.flags;
        (*header).data_size = h.data_size;
        (*header).checksum = h.checksum;
    }
    true
}

unsafe extern "C" {
    /// `<stdlib.h>`; the C code's port parser.
    fn atoi(s: *const c_char) -> c_int;
}

#[cfg(unix)]
unsafe extern "C" {
    /// `<stdio.h>`; the C code's IPv4 parser.
    fn sscanf(s: *const c_char, format: *const c_char, ...) -> c_int;
}

/// `sscanf(s, "%u.%u.%u.%u", ...) == 4` through the C library, so every
/// edge case (blanks, signs, overflow) matches the C code.
#[cfg(unix)]
fn scan_ipv4(s: &[c_char; 64]) -> Option<[c_uint; 4]> {
    let mut v: [c_uint; 4] = [0; 4];
    let [a, b, c, d] = &mut v;
    // SAFETY: a NUL-terminated string and four unsigned outputs.
    let n = unsafe {
        sscanf(
            s.as_ptr(),
            c"%u.%u.%u.%u".as_ptr(),
            a as *mut c_uint,
            b as *mut c_uint,
            c as *mut c_uint,
            d as *mut c_uint,
        )
    };
    (n == 4).then_some(v)
}

/// Windows has no linkable `sscanf` (the UCRT inlines it), and no C code
/// is built there; this follows the C standard's `%u`: optional blanks and
/// sign, then decimal digits, saturating, reduced to `unsigned int`.
#[cfg(not(unix))]
fn scan_ipv4(s: &[c_char; 64]) -> Option<[c_uint; 4]> {
    let bytes: Vec<u8> = s
        .iter()
        .take_while(|&&c| c != 0)
        .map(|&c| c as u8)
        .collect();
    let mut at = 0;
    let mut v: [c_uint; 4] = [0; 4];
    for (k, out) in v.iter_mut().enumerate() {
        if k > 0 {
            if bytes.get(at) != Some(&b'.') {
                return None;
            }
            at += 1;
        }
        while bytes
            .get(at)
            .is_some_and(|b| b" \t\n\x0b\x0c\r".contains(b))
        {
            at += 1;
        }
        let negative = match bytes.get(at) {
            Some(b'-') => {
                at += 1;
                true
            }
            Some(b'+') => {
                at += 1;
                false
            }
            _ => false,
        };
        let start = at;
        let mut n: u64 = 0;
        let mut overflow = false;
        while let Some(&b) = bytes.get(at).filter(|b| b.is_ascii_digit()) {
            match n
                .checked_mul(10)
                .and_then(|n| n.checked_add(u64::from(b - b'0')))
            {
                Some(x) => n = x,
                None => overflow = true,
            }
            at += 1;
        }
        if at == start {
            return None;
        }
        let n = if overflow {
            u64::MAX
        } else if negative {
            n.wrapping_neg()
        } else {
            n
        };
        *out = n as c_uint;
    }
    Some(v)
}

/// `NetworkAddress parse_address(const char *)`: "a.b.c.d:port". Only the
/// first 63 characters are looked at.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn parse_address(address_string: *const c_char) -> NetworkAddress {
    let mut addr = NetworkAddress::default();
    if address_string.is_null() {
        return addr;
    }
    // strncpy(copy, s, 63) then copy[63] = 0.
    let mut copy = [0 as c_char; 64];
    for (i, c) in copy[..63].iter_mut().enumerate() {
        // SAFETY: stops at the NUL.
        let ch = unsafe { *address_string.add(i) };
        if ch == 0 {
            break;
        }
        *c = ch;
    }
    if let Some(colon) = copy
        .iter()
        .take_while(|&&c| c != 0)
        .position(|&c| c == b':' as c_char)
    {
        copy[colon] = 0;
        // SAFETY: the NUL-terminated rest of the copy.
        addr.port = unsafe { atoi(copy.as_ptr().add(colon + 1)) } as u16;
    }
    if let Some([a, b, c, d]) = scan_ipv4(&copy) {
        addr.address = (a << 24) | (b << 16) | (c << 8) | d;
    }
    addr
}

/// `bool address_equals(const NetworkAddress *, const NetworkAddress *)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn address_equals(
    a: *const NetworkAddress,
    b: *const NetworkAddress,
) -> bool {
    // SAFETY: NULL or live addresses.
    match unsafe { (a.as_ref(), b.as_ref()) } {
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}

/// `uint32_t address_hash(const NetworkAddress *)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn address_hash(address: *const NetworkAddress) -> u32 {
    // SAFETY: NULL or a live address.
    unsafe { address.as_ref() }.map_or(0, |a| a.address ^ (u32::from(a.port) << 16))
}

/// `void protocol_get_stats(const NetworkProtocol *, ProtocolStats *)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn protocol_get_stats(
    protocol: *const NetworkProtocol,
    out_stats: *mut ProtocolStats,
) {
    // SAFETY: NULL or live pointers.
    let (Some(p), Some(out)) = (unsafe { (protocol.as_ref(), out_stats.as_mut()) }) else {
        return;
    };
    *out = p.stats;
    if p.stats.packets_sent > 0 {
        out.packet_loss_rate = p.stats.packets_lost as f32 / p.stats.packets_sent as f32;
    }
    let mut active = 0u32;
    let mut total_rtt = 0.0f32;
    for conn in p.connections() {
        if conn.state == CONN_CONNECTED {
            total_rtt += conn.rtt;
            active += 1;
        }
    }
    if active > 0 {
        out.average_rtt = total_rtt / active as f32;
    }
}

/// `void protocol_reset_stats(NetworkProtocol *)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn protocol_reset_stats(protocol: *mut NetworkProtocol) {
    // SAFETY: NULL or a live protocol.
    let Some(p) = (unsafe { protocol.as_mut() }) else {
        return;
    };
    p.stats = ProtocolStats::default();
    for conn in p.connections_mut() {
        conn.packets_sent = 0;
        conn.packets_received = 0;
        conn.packets_lost = 0;
    }
    clog!(INFO, c"Protocol statistics reset");
}

/// `bool protocol_send_reliable(...)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn protocol_send_reliable(
    protocol: *mut NetworkProtocol,
    connection_id: u32,
    message_type: c_uint,
    data: *const c_void,
    data_size: u16,
) -> bool {
    // SAFETY: forwarded.
    unsafe {
        protocol_send_packet(
            protocol,
            connection_id,
            message_type,
            data,
            data_size,
            PACKET_FLAG_RELIABLE,
        )
    }
}

/// `bool protocol_send_unreliable(...)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn protocol_send_unreliable(
    protocol: *mut NetworkProtocol,
    connection_id: u32,
    message_type: c_uint,
    data: *const c_void,
    data_size: u16,
) -> bool {
    // SAFETY: forwarded.
    unsafe { protocol_send_packet(protocol, connection_id, message_type, data, data_size, 0) }
}

#[cfg(test)]
mod tests;
