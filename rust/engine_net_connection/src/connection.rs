//! Port of `src/engine/network/connection_manager.c`.
//!
//! `ConnectionManager` is opaque in the C header, so it is a Rust struct
//! here. The public structs (`TransportPacket`, `ConnectionInfo`,
//! `ConnectionStats`) keep the C layout. Packet data, the arrays
//! `connection_manager_receive_packets` returns and the queued copies are
//! `malloc`ed, because callers release them with `free` through
//! `connection_manager_free_packets`.
//!
//! The wire format and its quirks are kept:
//! - A packet goes out as two datagrams, a 16-byte header and then the data.
//!   The receiver parses every datagram as header plus data, so a header
//!   arrives as an empty packet and the data datagram is parsed as a header
//!   of its own.
//! - Sequence numbers, ack bits, duplicate and stale filtering, RTT and
//!   jitter smoothing, retransmission and reassembly follow the C code step
//!   by step, in `f32`/`f64` exactly where C uses `float`/`double`.
//! - Disconnecting a connection does not reset it. A slot that is reused
//!   keeps its queues, sequence numbers and statistics, as in C.
//! - A connection that timed out keeps its id, so its slot is not reused
//!   until it is disconnected.
//!
//! Deliberate differences, none of which a well-formed peer can observe:
//! - Header bytes 11..16 are zero. C sends them uninitialised.
//! - A datagram whose data is longer than its header's size field is
//!   copied into a buffer large enough for it. C overflows the heap.
//! - Fragments that fall outside their reassembly buffer are clipped. C
//!   writes past the buffer.
//! - Queued packets and buffers are freed by `connection_manager_destroy`.
//!   C leaks them.
//! - There are no mutexes. In C they guard single connection fields, but
//!   the lookups, statistics and callbacks are unlocked, so the C API is not
//!   thread-safe either. Callers must serialise calls, and callbacks must
//!   not call back into the manager (in C that deadlocks).

use core::ffi::{CStr, c_char, c_int, c_void};
use core::mem::{size_of, zeroed};
use core::ptr;

#[cfg(test)]
mod tests;

unsafe extern "C" {
    /// `<arpa/inet.h>`; the libc crate does not bind it.
    fn inet_pton(af: c_int, src: *const c_char, dst: *mut c_void) -> c_int;
}

/// `ConnectionID`.
pub type ConnectionId = u32;

/// `CONNECTION_DISCONNECTED`.
pub const CONNECTION_DISCONNECTED: c_int = 0;
/// `CONNECTION_CONNECTING`.
pub const CONNECTION_CONNECTING: c_int = 1;
/// `CONNECTION_CONNECTED`.
pub const CONNECTION_CONNECTED: c_int = 2;

/// `PACKET_DELIVERY_RELIABLE`.
pub const PACKET_DELIVERY_RELIABLE: c_int = 1;
/// `PACKET_DELIVERY_SEQUENCED`.
pub const PACKET_DELIVERY_SEQUENCED: c_int = 2;
/// `PACKET_TYPE_ACK`.
pub const PACKET_TYPE_ACK: c_int = 20;
/// `PACKET_TYPE_FRAGMENT`.
pub const PACKET_TYPE_FRAGMENT: c_int = 21;

const MAX_PACKET_QUEUE_SIZE: u32 = 1024;
const DEFAULT_TIMEOUT_MS: u32 = 30000;
/// The header is 16 bytes on the wire; C fills only the first 11.
pub const PACKET_HEADER_SIZE: usize = 16;
/// The largest size field a received header may carry.
pub const MAX_PACKET_SIZE: usize = 64 * 1024;
const RELIABLE_BUFFER_SIZE: u32 = 256;
const RTT_SMOOTHING_FACTOR: f32 = 0.1;
const RESEND_TIMEOUT_MULTIPLIER: f32 = 1.5;
const INITIAL_RTT_MS: f32 = 100.0;
/// Packets larger than this are fragmented.
pub const FRAGMENT_SIZE: usize = 1024;
const MAX_REASSEMBLY_BUFFERS: usize = 16;

/// `TransportPacket`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct TransportPacket {
    /// The payload (`malloc`ed when the manager hands it out).
    pub data: *mut u8,
    /// Payload size in bytes.
    pub size: usize,
    /// `PacketType`.
    pub r#type: c_int,
    /// `PacketDeliveryType`.
    pub delivery_type: c_int,
    /// Sequence number.
    pub sequence_number: u32,
    /// Receive (or send) time, `CLOCK_MONOTONIC`.
    pub timestamp: libc::timespec,
}

/// `ConnectionInfo`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ConnectionInfo {
    /// Connection id.
    pub id: ConnectionId,
    /// The address passed to connect; points into the manager.
    pub remote_address: *const c_char,
    /// The peer port.
    pub remote_port: u16,
    /// `ConnectionState`.
    pub state: c_int,
    /// Datagram pairs sent.
    pub packets_sent: u32,
    /// Packets queued for the application.
    pub packets_received: u32,
    /// Bytes sent, truncated to 32 bits as in C.
    pub bytes_sent: u32,
    /// Bytes received, truncated to 32 bits as in C.
    pub bytes_received: u32,
    /// Smoothed RTT.
    pub latency_ms: f32,
    /// Loss estimate from the ack bits.
    pub packet_loss: f32,
    /// Smoothed RTT variation.
    pub jitter_ms: f32,
    /// When connect was called.
    pub connect_time: libc::timespec,
}

/// `ConnectionStats`.
#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct ConnectionStats {
    /// `max_connections`.
    pub total_connections: u32,
    /// Connections in `CONNECTION_CONNECTED`.
    pub active_connections: u32,
    /// Payload bytes accepted by send.
    pub total_bytes_sent: u64,
    /// Never updated (as in C).
    pub total_bytes_received: u64,
    /// Packets accepted by send.
    pub total_packets_sent: u64,
    /// Never updated (as in C).
    pub total_packets_received: u64,
}

/// `ConnectionStateChangeCallback`.
pub type StateChangeCallback =
    Option<unsafe extern "C" fn(ConnectionId, c_int, c_int, *mut c_void)>;
/// `PacketReceivedCallback` (stored, never called, as in C).
pub type PacketReceivedCallback =
    Option<unsafe extern "C" fn(ConnectionId, *const TransportPacket, *mut c_void)>;
/// `DisconnectionCallback`.
pub type DisconnectionCallback =
    Option<unsafe extern "C" fn(ConnectionId, *const c_char, *mut c_void)>;

const _: () = {
    assert!(size_of::<TransportPacket>() == 48);
    assert!(size_of::<ConnectionInfo>() == 72);
    assert!(size_of::<ConnectionStats>() == 40);
};

fn zero_timespec() -> libc::timespec {
    // SAFETY: timespec is plain data; all-zero is valid.
    unsafe { zeroed() }
}

const EMPTY_PACKET: TransportPacket = TransportPacket {
    data: ptr::null_mut(),
    size: 0,
    r#type: 0,
    delivery_type: 0,
    sequence_number: 0,
    // SAFETY: timespec is plain data; all-zero is valid.
    timestamp: unsafe { zeroed() },
};

#[derive(Clone, Copy)]
struct ReassemblyBuffer {
    group_id: u32,
    total_fragments: u16,
    fragments_received: u16,
    original_type: u16,
    total_data_size: usize,
    buffer: *mut u8,
    /// Bytes `buffer` holds (C does not track it).
    capacity: usize,
    active: bool,
}

#[derive(Clone, Copy)]
struct ReliableSlot {
    packet: TransportPacket,
    sequence: u32,
    first_sent_time: libc::timespec,
    last_sent_time: libc::timespec,
    resend_count: u32,
    active: bool,
    acked: bool,
}

struct Connection {
    id: ConnectionId,
    socket: c_int,
    peer_address: libc::sockaddr_in,
    remote_address: [c_char; 64],
    state: c_int,
    packets_sent: u32,
    packets_received: u32,
    bytes_sent: u64,
    bytes_received: u64,
    latency_ms: f32,
    connect_time: libc::timespec,
    last_activity_time: libc::timespec,
    timeout_ms: u32,
    recv_queue: Box<[TransportPacket]>,
    recv_queue_head: u32,
    recv_queue_tail: u32,
    next_sequence_number: u32,
    remote_sequence_number: u32,
    ack_bits: u32,
    reliable_buffer: Box<[ReliableSlot]>,
    next_group_id: u32,
    reassembly_buffers: [ReassemblyBuffer; MAX_REASSEMBLY_BUFFERS],
    packet_loss: f32,
    jitter_ms: f32,
    last_rtt_ms: f32,
    bandwidth_limit: u32,
    bandwidth_tokens: i32,
    last_bandwidth_update: libc::timespec,
}

impl Connection {
    /// A `calloc`ed C connection with `socket = -1`.
    fn new() -> Self {
        Self {
            id: 0,
            socket: -1,
            // SAFETY: sockaddr_in is plain data; all-zero is valid.
            peer_address: unsafe { zeroed() },
            remote_address: [0; 64],
            state: CONNECTION_DISCONNECTED,
            packets_sent: 0,
            packets_received: 0,
            bytes_sent: 0,
            bytes_received: 0,
            latency_ms: 0.0,
            connect_time: zero_timespec(),
            last_activity_time: zero_timespec(),
            timeout_ms: 0,
            recv_queue: vec![EMPTY_PACKET; MAX_PACKET_QUEUE_SIZE as usize].into_boxed_slice(),
            recv_queue_head: 0,
            recv_queue_tail: 0,
            next_sequence_number: 0,
            remote_sequence_number: 0,
            ack_bits: 0,
            reliable_buffer: vec![
                ReliableSlot {
                    packet: EMPTY_PACKET,
                    sequence: 0,
                    first_sent_time: zero_timespec(),
                    last_sent_time: zero_timespec(),
                    resend_count: 0,
                    active: false,
                    acked: false,
                };
                RELIABLE_BUFFER_SIZE as usize
            ]
            .into_boxed_slice(),
            next_group_id: 0,
            reassembly_buffers: [ReassemblyBuffer {
                group_id: 0,
                total_fragments: 0,
                fragments_received: 0,
                original_type: 0,
                total_data_size: 0,
                buffer: ptr::null_mut(),
                capacity: 0,
                active: false,
            }; MAX_REASSEMBLY_BUFFERS],
            packet_loss: 0.0,
            jitter_ms: 0.0,
            last_rtt_ms: 0.0,
            bandwidth_limit: 0,
            bandwidth_tokens: 0,
            last_bandwidth_update: zero_timespec(),
        }
    }
}

#[derive(Clone, Copy)]
struct Callbacks {
    state_change: StateChangeCallback,
    packet_received: PacketReceivedCallback,
    disconnection: DisconnectionCallback,
    user_data: *mut c_void,
}

/// `ConnectionManager` (opaque to C).
pub struct ConnectionManager {
    connections: Box<[Connection]>,
    max_connections: u16,
    next_connection_id: u32,
    server_socket: c_int,
    // SAFETY note: only ever written, as in C.
    server_address: libc::sockaddr_in,
    is_server: bool,
    callbacks: Callbacks,
    stats: ConnectionStats,
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// `clock_gettime(CLOCK_MONOTONIC, ...)`.
fn now() -> libc::timespec {
    let mut ts = zero_timespec();
    // SAFETY: a valid out pointer.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts) };
    ts
}

/// `time_diff_ms`, in the same `double` operation order.
fn time_diff_ms(start: libc::timespec, end: libc::timespec) -> f64 {
    (end.tv_sec - start.tv_sec) as f64 * 1000.0 + (end.tv_nsec - start.tv_nsec) as f64 / 1e6
}

/// C's `(int32_t)double`, which is undefined out of range: this is what the
/// hardware does. x86-64 `cvttsd2si` gives `INT32_MIN`; aarch64 `fcvtzs`
/// saturates (and gives 0 for NaN), which is also Rust's `as`.
fn c_double_to_i32(x: f64) -> i32 {
    #[cfg(target_arch = "x86_64")]
    {
        if x.is_nan() || x >= 2_147_483_648.0 || x <= -2_147_483_649.0 {
            return i32::MIN;
        }
    }
    x as i32
}

fn set_connection_state(callbacks: &Callbacks, conn: &mut Connection, new_state: c_int) {
    if conn.state == new_state {
        return;
    }
    let old_state = conn.state;
    conn.state = new_state;
    if let Some(cb) = callbacks.state_change {
        // SAFETY: the caller's callback, with the caller's user data.
        unsafe { cb(conn.id, old_state, new_state, callbacks.user_data) };
    }
}

fn find_connection(manager: &ConnectionManager, connection_id: ConnectionId) -> Option<usize> {
    if connection_id == 0 {
        return None;
    }
    manager
        .connections
        .iter()
        .position(|c| c.id == connection_id)
}

fn find_free_connection(manager: &ConnectionManager) -> Option<usize> {
    manager
        .connections
        .iter()
        .position(|c| c.id == 0 && c.state == CONNECTION_DISCONNECTED)
}

/// `malloc(size)` plus a copy of `size` bytes from `src`.
unsafe fn malloc_copy(src: *const u8, size: usize) -> *mut u8 {
    // SAFETY: malloc has no preconditions.
    let data = unsafe { libc::malloc(size) }.cast::<u8>();
    if !data.is_null() && size > 0 {
        // SAFETY: the caller guarantees `size` readable bytes at `src`.
        unsafe { ptr::copy_nonoverlapping(src, data, size) };
    }
    data
}

fn enqueue_received_packet(conn: &mut Connection, packet: &TransportPacket) -> bool {
    let next_tail = (conn.recv_queue_tail + 1) % MAX_PACKET_QUEUE_SIZE;
    if next_tail == conn.recv_queue_head {
        return false;
    }
    // SAFETY: `packet.data` holds `packet.size` bytes.
    let data = unsafe { malloc_copy(packet.data, packet.size) };
    if data.is_null() {
        return false;
    }
    let slot = &mut conn.recv_queue[conn.recv_queue_tail as usize];
    slot.data = data;
    slot.size = packet.size;
    slot.r#type = packet.r#type;
    slot.delivery_type = packet.delivery_type;
    slot.sequence_number = packet.sequence_number;
    slot.timestamp = packet.timestamp;
    conn.recv_queue_tail = next_tail;
    conn.packets_received = conn.packets_received.wrapping_add(1);
    true
}

fn dequeue_received_packet(conn: &mut Connection) -> Option<TransportPacket> {
    if conn.recv_queue_head == conn.recv_queue_tail {
        return None;
    }
    let packet = conn.recv_queue[conn.recv_queue_head as usize];
    conn.recv_queue_head = (conn.recv_queue_head + 1) % MAX_PACKET_QUEUE_SIZE;
    Some(packet)
}

/// The header C writes: `[type(2)] [delivery(1)] [sequence(4)] [size(4)]`,
/// native byte order, padded to 16 bytes.
fn header(r#type: u16, delivery: u8, sequence: u32, size: u32) -> [u8; PACKET_HEADER_SIZE] {
    let mut h = [0u8; PACKET_HEADER_SIZE];
    h[0..2].copy_from_slice(&r#type.to_ne_bytes());
    h[2] = delivery;
    h[3..7].copy_from_slice(&sequence.to_ne_bytes());
    h[7..11].copy_from_slice(&size.to_ne_bytes());
    h
}

/// `sendto(conn->socket, buf, len, 0, &conn->peer_address, ...)`.
unsafe fn send_to_peer(conn: &Connection, buf: *const u8, len: usize) -> isize {
    // SAFETY: the caller guarantees `len` readable bytes at `buf`; the
    // address is a sockaddr_in.
    unsafe {
        libc::sendto(
            conn.socket,
            buf.cast(),
            len,
            0,
            (&raw const conn.peer_address).cast(),
            size_of::<libc::sockaddr_in>() as libc::socklen_t,
        )
    }
}

fn u16_at(data: &[u8], at: usize) -> u16 {
    u16::from_ne_bytes([data[at], data[at + 1]])
}

fn u32_at(data: &[u8], at: usize) -> u32 {
    u32::from_ne_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]])
}

// ---------------------------------------------------------------------------
// Network operations
// ---------------------------------------------------------------------------

unsafe fn send_packet_on_socket(conn: &mut Connection, packet: &TransportPacket) -> c_int {
    if packet.data.is_null() {
        return -1;
    }
    if packet.delivery_type == PACKET_DELIVERY_RELIABLE {
        let index = (packet.sequence_number % RELIABLE_BUFFER_SIZE) as usize;
        let slot = &mut conn.reliable_buffer[index];
        if slot.active && !slot.packet.data.is_null() {
            // SAFETY: the slot owns its malloc'ed copy.
            unsafe { libc::free(slot.packet.data.cast()) };
            slot.packet.data = ptr::null_mut();
        }
        slot.active = true;
        slot.acked = false;
        slot.sequence = packet.sequence_number;
        slot.resend_count = 0;
        slot.first_sent_time = now();
        slot.last_sent_time = slot.first_sent_time;
        slot.packet = *packet;
        // SAFETY: `packet.data` holds `packet.size` bytes.
        slot.packet.data = unsafe { malloc_copy(packet.data, packet.size) };
        if slot.packet.data.is_null() {
            slot.active = false;
        }
    }

    let h = header(
        packet.r#type as u16,
        packet.delivery_type as u8,
        packet.sequence_number,
        packet.size as u32,
    );
    // SAFETY: the header is 16 bytes; `packet.data` holds `packet.size`.
    unsafe {
        if send_to_peer(conn, h.as_ptr(), PACKET_HEADER_SIZE) < 0 {
            return -2;
        }
        if send_to_peer(conn, packet.data, packet.size) < 0 {
            return -3;
        }
    }
    conn.bytes_sent = conn
        .bytes_sent
        .wrapping_add((PACKET_HEADER_SIZE + packet.size) as u64);
    conn.packets_sent = conn.packets_sent.wrapping_add(1);
    conn.last_activity_time = now();
    0
}

fn send_ack(conn: &mut Connection) {
    let h = header(PACKET_TYPE_ACK as u16, 0, conn.next_sequence_number, 8);
    let mut payload = [0u8; 8];
    payload[0..4].copy_from_slice(&conn.remote_sequence_number.to_ne_bytes());
    payload[4..8].copy_from_slice(&conn.ack_bits.to_ne_bytes());
    // SAFETY: both buffers are the lengths passed.
    unsafe {
        if send_to_peer(conn, h.as_ptr(), PACKET_HEADER_SIZE) < 0 {
            return;
        }
        if send_to_peer(conn, payload.as_ptr(), 8) < 0 {
            return;
        }
    }
    conn.bytes_sent = conn
        .bytes_sent
        .wrapping_add((PACKET_HEADER_SIZE + 8) as u64);
    conn.packets_sent = conn.packets_sent.wrapping_add(1);
    conn.last_activity_time = now();
}

fn process_ack(conn: &mut Connection, ack_seq: u32, ack_bits: u32) {
    let now = now();
    for i in 0..RELIABLE_BUFFER_SIZE as usize {
        let slot = &mut conn.reliable_buffer[i];
        if !slot.active || slot.acked {
            continue;
        }
        let mut acked = false;
        if slot.sequence == ack_seq {
            acked = true;
        } else if slot.sequence < ack_seq {
            let diff = ack_seq - slot.sequence;
            if diff <= 32 && ack_bits & (1u32 << (diff - 1)) != 0 {
                acked = true;
            }
        }
        if !acked {
            continue;
        }
        slot.acked = true;
        slot.active = false;
        let rtt = time_diff_ms(slot.first_sent_time, now);
        if conn.latency_ms == 0.0 {
            conn.latency_ms = rtt as f32;
            conn.jitter_ms = 0.0;
            conn.last_rtt_ms = rtt as f32;
        } else {
            let mut delta = rtt as f32 - conn.last_rtt_ms;
            if delta < 0.0 {
                delta = -delta;
            }
            conn.jitter_ms = (conn.jitter_ms * 0.9) + (delta * 0.1);
            conn.latency_ms = (conn.latency_ms * (1.0 - RTT_SMOOTHING_FACTOR))
                + (rtt as f32 * RTT_SMOOTHING_FACTOR);
            conn.last_rtt_ms = rtt as f32;
        }
        if !slot.packet.data.is_null() {
            // SAFETY: the slot owns its malloc'ed copy.
            unsafe { libc::free(slot.packet.data.cast()) };
            slot.packet.data = ptr::null_mut();
        }
    }
}

fn process_fragment(conn: &mut Connection, packet: &TransportPacket) {
    if packet.size < 10 {
        return;
    }
    // SAFETY: `packet.data` holds `packet.size` (>= 10) bytes.
    let data = unsafe { core::slice::from_raw_parts(packet.data, packet.size) };
    let group_id = u32_at(data, 0);
    let frag_index = u16_at(data, 4);
    let total_frags = u16_at(data, 6);
    let original_type = u16_at(data, 8);
    let data_size = packet.size - 10;

    let mut found = conn
        .reassembly_buffers
        .iter()
        .position(|b| b.active && b.group_id == group_id);
    if found.is_none() {
        if let Some(i) = conn.reassembly_buffers.iter().position(|b| !b.active) {
            let b = &mut conn.reassembly_buffers[i];
            b.active = true;
            b.group_id = group_id;
            b.total_fragments = total_frags;
            b.fragments_received = 0;
            b.original_type = original_type;
            b.total_data_size = 0;
            b.capacity = usize::from(total_frags) * FRAGMENT_SIZE;
            // SAFETY: calloc has no preconditions.
            b.buffer = unsafe { libc::calloc(usize::from(total_frags), FRAGMENT_SIZE) }.cast();
            let _created = now();
            found = Some(i);
        }
    }
    let Some(i) = found else { return };
    let b = &mut conn.reassembly_buffers[i];
    if b.buffer.is_null() {
        return;
    }
    let offset = usize::from(frag_index) * FRAGMENT_SIZE;
    // C copies `data_size` bytes at `offset` unchecked; clip to the buffer.
    let fits = b.capacity.saturating_sub(offset).min(data_size);
    if fits > 0 {
        // SAFETY: `fits` bytes are in bounds on both sides.
        unsafe { ptr::copy_nonoverlapping(data[10..].as_ptr(), b.buffer.add(offset), fits) };
    }
    b.fragments_received = b.fragments_received.wrapping_add(1);
    b.total_data_size += data_size;
    if b.fragments_received != b.total_fragments {
        return;
    }
    let size = b.total_data_size;
    // SAFETY: malloc has no preconditions.
    let assembled_data = unsafe { libc::malloc(size) }.cast::<u8>();
    if !assembled_data.is_null() && size > 0 {
        let have = size.min(b.capacity);
        // SAFETY: `have` bytes are in bounds on both sides; the rest of the
        // new buffer (only reachable when C would read past its own) is
        // zeroed.
        unsafe {
            ptr::copy_nonoverlapping(b.buffer, assembled_data, have);
            ptr::write_bytes(assembled_data.add(have), 0, size - have);
        }
    }
    let assembled = TransportPacket {
        data: assembled_data,
        size,
        r#type: c_int::from(b.original_type),
        delivery_type: packet.delivery_type,
        sequence_number: 0,
        timestamp: packet.timestamp,
    };
    // SAFETY: the buffer was calloc'ed above.
    unsafe { libc::free(b.buffer.cast()) };
    b.buffer = ptr::null_mut();
    b.active = false;
    if !assembled_data.is_null() {
        enqueue_received_packet(conn, &assembled);
    }
    // SAFETY: malloc'ed above (or null).
    unsafe { libc::free(assembled_data.cast()) };
}

fn receive_packets_on_socket(conn: &mut Connection) -> c_int {
    if conn.socket < 0 {
        return -1;
    }
    let mut buffer = vec![0u8; MAX_PACKET_SIZE + PACKET_HEADER_SIZE];
    loop {
        // SAFETY: sockaddr_in is plain data.
        let mut from: libc::sockaddr_in = unsafe { zeroed() };
        let mut from_len = size_of::<libc::sockaddr_in>() as libc::socklen_t;
        // SAFETY: a live socket, a buffer of the length passed and an
        // address of the length passed.
        let bytes = unsafe {
            libc::recvfrom(
                conn.socket,
                buffer.as_mut_ptr().cast(),
                buffer.len(),
                libc::MSG_DONTWAIT,
                (&raw mut from).cast(),
                &mut from_len,
            )
        };
        if bytes < 0 {
            let errno = std::io::Error::last_os_error().raw_os_error();
            if errno == Some(libc::EAGAIN) || errno == Some(libc::EWOULDBLOCK) {
                break;
            }
            return -2;
        }
        let bytes = bytes as usize;
        if bytes < PACKET_HEADER_SIZE {
            continue;
        }
        let r#type = c_int::from(u16_at(&buffer, 0));
        let delivery_type = c_int::from(buffer[2]);
        let sequence_number = u32_at(&buffer, 3);
        let packet_size = u32_at(&buffer, 7) as usize;
        if packet_size > MAX_PACKET_SIZE {
            continue;
        }
        let n = bytes - PACKET_HEADER_SIZE;
        // The payload must be exactly the declared size: C drops any other
        // datagram (it would overflow the `packet_size` buffer, #581).
        if n != packet_size {
            continue;
        }
        // SAFETY: malloc has no preconditions.
        let data = unsafe { libc::malloc(packet_size) }.cast::<u8>();
        if data.is_null() {
            continue;
        }
        if n > 0 {
            // SAFETY: `n` bytes follow the header; the buffer holds them.
            unsafe { ptr::copy_nonoverlapping(buffer[PACKET_HEADER_SIZE..].as_ptr(), data, n) };
        }
        let pkt = TransportPacket {
            data,
            size: n,
            r#type,
            delivery_type,
            sequence_number,
            timestamp: now(),
        };
        let discard = |pkt: &TransportPacket| {
            // SAFETY: malloc'ed above.
            unsafe { libc::free(pkt.data.cast()) };
        };

        if pkt.sequence_number > conn.remote_sequence_number {
            let shift = pkt.sequence_number - conn.remote_sequence_number;
            if shift < 32 {
                conn.ack_bits <<= shift;
                conn.ack_bits |= 1u32 << (shift - 1);
            } else {
                conn.ack_bits = 0;
            }
            conn.remote_sequence_number = pkt.sequence_number;
        } else if pkt.sequence_number < conn.remote_sequence_number {
            if pkt.delivery_type == PACKET_DELIVERY_SEQUENCED {
                discard(&pkt);
                continue;
            }
            let diff = conn.remote_sequence_number - pkt.sequence_number;
            if diff <= 32 {
                if conn.ack_bits & (1u32 << (diff - 1)) != 0 {
                    discard(&pkt);
                    continue;
                }
                conn.ack_bits |= 1u32 << (diff - 1);
            } else {
                discard(&pkt);
                continue;
            }
        } else {
            discard(&pkt);
            continue;
        }

        if conn.remote_sequence_number > 32 {
            conn.packet_loss = 1.0 - (conn.ack_bits.count_ones() as f32 / 32.0);
        }

        if pkt.r#type == PACKET_TYPE_ACK {
            if pkt.size >= 8 {
                // SAFETY: at least 8 bytes.
                let d = unsafe { core::slice::from_raw_parts(pkt.data, 8) };
                process_ack(conn, u32_at(d, 0), u32_at(d, 4));
            }
            discard(&pkt);
            conn.bytes_received = conn.bytes_received.wrapping_add(bytes as u64);
            conn.last_activity_time = now();
            continue;
        }

        if pkt.r#type == PACKET_TYPE_FRAGMENT {
            process_fragment(conn, &pkt);
            discard(&pkt);
            conn.bytes_received = conn.bytes_received.wrapping_add(bytes as u64);
            conn.last_activity_time = now();
            if pkt.delivery_type == PACKET_DELIVERY_RELIABLE {
                send_ack(conn);
            }
            continue;
        }

        // C leaks the received copy once it is queued; free it either way.
        if enqueue_received_packet(conn, &pkt) && pkt.delivery_type == PACKET_DELIVERY_RELIABLE {
            send_ack(conn);
        }
        discard(&pkt);
        conn.bytes_received = conn.bytes_received.wrapping_add(bytes as u64);
        conn.last_activity_time = now();
    }
    0
}

unsafe fn send_fragmented_packet(conn: &mut Connection, packet: &TransportPacket) -> c_int {
    let group_id = conn.next_group_id;
    conn.next_group_id = conn.next_group_id.wrapping_add(1);
    let total_size = packet.size as u32;
    let total_fragments =
        (total_size.wrapping_add(FRAGMENT_SIZE as u32 - 1) / FRAGMENT_SIZE as u32) as u16;
    if packet.data.is_null() {
        // C reads through the null pointer here and crashes.
        return -1;
    }
    let mut result = 0;
    for i in 0..total_fragments {
        let offset = u32::from(i) * FRAGMENT_SIZE as u32;
        let size = if total_size - offset > FRAGMENT_SIZE as u32 {
            FRAGMENT_SIZE as u32
        } else {
            total_size - offset
        } as usize;
        // SAFETY: malloc has no preconditions.
        let frag = unsafe { libc::malloc(10 + size) }.cast::<u8>();
        if frag.is_null() {
            return -3;
        }
        // SAFETY: `frag` holds 10 + size bytes; the packet holds
        // `offset + size` bytes.
        unsafe {
            ptr::copy_nonoverlapping(group_id.to_ne_bytes().as_ptr(), frag, 4);
            ptr::copy_nonoverlapping(i.to_ne_bytes().as_ptr(), frag.add(4), 2);
            ptr::copy_nonoverlapping(total_fragments.to_ne_bytes().as_ptr(), frag.add(6), 2);
            ptr::copy_nonoverlapping(
                (packet.r#type as u16).to_ne_bytes().as_ptr(),
                frag.add(8),
                2,
            );
            ptr::copy_nonoverlapping(packet.data.add(offset as usize), frag.add(10), size);
        }
        let frag_pkt = TransportPacket {
            data: frag,
            size: 10 + size,
            r#type: PACKET_TYPE_FRAGMENT,
            delivery_type: packet.delivery_type,
            sequence_number: conn.next_sequence_number,
            timestamp: packet.timestamp,
        };
        conn.next_sequence_number = conn.next_sequence_number.wrapping_add(1);
        // SAFETY: a valid packet.
        let res = unsafe { send_packet_on_socket(conn, &frag_pkt) };
        if res != 0 {
            result = res;
        }
        // SAFETY: malloc'ed above.
        unsafe { libc::free(frag.cast()) };
    }
    result
}

fn check_timeouts_and_resend(conn: &mut Connection) {
    let now = now();
    let resend_delay = f64::from(if conn.latency_ms > 0.0 {
        conn.latency_ms * RESEND_TIMEOUT_MULTIPLIER
    } else {
        INITIAL_RTT_MS
    });
    for i in 0..RELIABLE_BUFFER_SIZE as usize {
        let slot = conn.reliable_buffer[i];
        if !slot.active || slot.acked {
            continue;
        }
        let elapsed = time_diff_ms(slot.last_sent_time, now);
        if elapsed <= resend_delay {
            continue;
        }
        let h = header(
            slot.packet.r#type as u16,
            slot.packet.delivery_type as u8,
            slot.packet.sequence_number,
            slot.packet.size as u32,
        );
        // SAFETY: the header is 16 bytes; an active slot owns
        // `packet.size` bytes.
        let sent = unsafe {
            send_to_peer(conn, h.as_ptr(), PACKET_HEADER_SIZE) >= 0
                && send_to_peer(conn, slot.packet.data, slot.packet.size) >= 0
        };
        if sent {
            conn.bytes_sent = conn
                .bytes_sent
                .wrapping_add((PACKET_HEADER_SIZE + slot.packet.size) as u64);
            conn.packets_sent = conn.packets_sent.wrapping_add(1);
        }
        let slot = &mut conn.reliable_buffer[i];
        slot.last_sent_time = now;
        slot.resend_count = slot.resend_count.wrapping_add(1);
    }
}

// ---------------------------------------------------------------------------
// Public API
// ---------------------------------------------------------------------------

/// `connection_manager_create`.
#[unsafe(no_mangle)]
pub extern "C" fn connection_manager_create(max_connections: u16) -> *mut ConnectionManager {
    let max_connections = if max_connections == 0 {
        32
    } else {
        max_connections
    };
    let manager = ConnectionManager {
        connections: (0..max_connections).map(|_| Connection::new()).collect(),
        max_connections,
        next_connection_id: 1,
        server_socket: -1,
        // SAFETY: sockaddr_in is plain data.
        server_address: unsafe { zeroed() },
        is_server: false,
        callbacks: Callbacks {
            state_change: None,
            packet_received: None,
            disconnection: None,
            user_data: ptr::null_mut(),
        },
        stats: ConnectionStats::default(),
    };
    Box::into_raw(Box::new(manager))
}

/// `connection_manager_destroy`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn connection_manager_destroy(manager: *mut ConnectionManager) {
    if manager.is_null() {
        return;
    }
    // SAFETY: created by connection_manager_create.
    let manager = unsafe { Box::from_raw(manager) };
    for conn in &manager.connections {
        // SAFETY: the connection owns these descriptors and allocations.
        unsafe {
            if conn.socket >= 0 {
                libc::close(conn.socket);
            }
            let mut i = conn.recv_queue_head;
            while i != conn.recv_queue_tail {
                libc::free(conn.recv_queue[i as usize].data.cast());
                i = (i + 1) % MAX_PACKET_QUEUE_SIZE;
            }
            for slot in &conn.reliable_buffer {
                if slot.active {
                    libc::free(slot.packet.data.cast());
                }
            }
            for b in &conn.reassembly_buffers {
                if b.active {
                    libc::free(b.buffer.cast());
                }
            }
        }
    }
    if manager.server_socket >= 0 {
        // SAFETY: the manager owns the descriptor.
        unsafe { libc::close(manager.server_socket) };
    }
}

/// `connection_manager_connect`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn connection_manager_connect(
    manager: *mut ConnectionManager,
    address: *const c_char,
    port: u16,
    timeout_ms: u32,
) -> ConnectionId {
    // SAFETY: null or a live manager.
    let Some(m) = (unsafe { manager.as_mut() }) else {
        return 0;
    };
    if address.is_null() {
        return 0;
    }
    let Some(index) = find_free_connection(m) else {
        return 0;
    };
    // SAFETY: plain socket calls.
    let sock = unsafe { libc::socket(libc::AF_INET, libc::SOCK_DGRAM, 0) };
    if sock < 0 {
        return 0;
    }
    // SAFETY: a socket we own.
    unsafe {
        let flags = libc::fcntl(sock, libc::F_GETFL);
        libc::fcntl(sock, libc::F_SETFL, flags | libc::O_NONBLOCK);
    }
    let conn = &mut m.connections[index];
    // SAFETY: sockaddr_in is plain data.
    conn.peer_address = unsafe { zeroed() };
    conn.peer_address.sin_family = libc::AF_INET as libc::sa_family_t;
    conn.peer_address.sin_port = port.to_be();
    // SAFETY: a NUL-terminated string and an in_addr to write.
    let parsed = unsafe {
        inet_pton(
            libc::AF_INET,
            address,
            (&raw mut conn.peer_address.sin_addr).cast(),
        )
    };
    if parsed <= 0 {
        // SAFETY: a socket we own.
        unsafe { libc::close(sock) };
        return 0;
    }
    conn.id = m.next_connection_id;
    m.next_connection_id = m.next_connection_id.wrapping_add(1);
    conn.socket = sock;
    // snprintf("%s") into 64 bytes: truncated, NUL-terminated.
    // SAFETY: a NUL-terminated string.
    let text = unsafe { CStr::from_ptr(address) }.to_bytes();
    let n = text.len().min(conn.remote_address.len() - 1);
    for (dst, &src) in conn.remote_address.iter_mut().zip(&text[..n]) {
        *dst = src as c_char;
    }
    conn.remote_address[n] = 0;
    conn.next_sequence_number = 1;
    conn.timeout_ms = if timeout_ms != 0 {
        timeout_ms
    } else {
        DEFAULT_TIMEOUT_MS
    };
    conn.connect_time = now();
    conn.last_activity_time = now();
    conn.bandwidth_limit = 0;
    conn.bandwidth_tokens = 0;
    conn.last_bandwidth_update = conn.connect_time;
    let callbacks = m.callbacks;
    set_connection_state(&callbacks, conn, CONNECTION_CONNECTING);
    conn.id
}

/// `connection_manager_disconnect`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn connection_manager_disconnect(
    manager: *mut ConnectionManager,
    connection_id: ConnectionId,
) -> c_int {
    // SAFETY: null or a live manager.
    let Some(m) = (unsafe { manager.as_mut() }) else {
        return -1;
    };
    let Some(index) = find_connection(m, connection_id) else {
        return -2;
    };
    let callbacks = m.callbacks;
    let conn = &mut m.connections[index];
    if conn.socket >= 0 {
        // SAFETY: the connection owns the descriptor.
        unsafe { libc::close(conn.socket) };
        conn.socket = -1;
    }
    set_connection_state(&callbacks, conn, CONNECTION_DISCONNECTED);
    conn.id = 0;
    if let Some(cb) = callbacks.disconnection {
        // SAFETY: the caller's callback, with the caller's user data.
        unsafe {
            cb(
                connection_id,
                c"Manual disconnect".as_ptr(),
                callbacks.user_data,
            )
        };
    }
    0
}

/// `connection_manager_get_state`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn connection_manager_get_state(
    manager: *mut ConnectionManager,
    connection_id: ConnectionId,
) -> c_int {
    // SAFETY: null or a live manager.
    let Some(m) = (unsafe { manager.as_ref() }) else {
        return CONNECTION_DISCONNECTED;
    };
    find_connection(m, connection_id).map_or(CONNECTION_DISCONNECTED, |i| m.connections[i].state)
}

/// `connection_manager_get_info`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn connection_manager_get_info(
    manager: *mut ConnectionManager,
    connection_id: ConnectionId,
    info: *mut ConnectionInfo,
) -> c_int {
    // SAFETY: null or a live manager.
    let Some(m) = (unsafe { manager.as_ref() }) else {
        return -1;
    };
    if info.is_null() {
        return -1;
    }
    let Some(index) = find_connection(m, connection_id) else {
        return -2;
    };
    let conn = &m.connections[index];
    // SAFETY: the caller's out pointer.
    unsafe {
        (*info).id = conn.id;
        (*info).remote_address = conn.remote_address.as_ptr();
        (*info).remote_port = u16::from_be(conn.peer_address.sin_port);
        (*info).state = conn.state;
        (*info).packets_sent = conn.packets_sent;
        (*info).packets_received = conn.packets_received;
        (*info).bytes_sent = conn.bytes_sent as u32;
        (*info).bytes_received = conn.bytes_received as u32;
        (*info).latency_ms = conn.latency_ms;
        (*info).packet_loss = conn.packet_loss;
        (*info).jitter_ms = conn.jitter_ms;
        (*info).connect_time = conn.connect_time;
    }
    0
}

/// `connection_manager_send_packet`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn connection_manager_send_packet(
    manager: *mut ConnectionManager,
    connection_id: ConnectionId,
    packet: *const TransportPacket,
) -> c_int {
    // SAFETY: null or a live manager / packet.
    let (Some(m), Some(packet)) = (unsafe { manager.as_mut() }, unsafe { packet.as_ref() }) else {
        return -1;
    };
    let Some(index) = find_connection(m, connection_id) else {
        return -2;
    };
    let conn = &mut m.connections[index];
    if conn.state != CONNECTION_CONNECTED {
        return -2;
    }

    if conn.bandwidth_limit > 0 {
        let now = now();
        let dt = time_diff_ms(conn.last_bandwidth_update, now) / 1000.0;
        conn.last_bandwidth_update = now;
        conn.bandwidth_tokens = conn
            .bandwidth_tokens
            .wrapping_add(c_double_to_i32(f64::from(conn.bandwidth_limit) * dt));
        if conn.bandwidth_tokens > conn.bandwidth_limit as i32 {
            conn.bandwidth_tokens = conn.bandwidth_limit as i32;
        }
        if conn.bandwidth_tokens < packet.size as i32 {
            return -4;
        }
        conn.bandwidth_tokens = conn.bandwidth_tokens.wrapping_sub(packet.size as i32);
    }

    let result = if packet.size > FRAGMENT_SIZE {
        // SAFETY: a valid packet.
        unsafe { send_fragmented_packet(conn, packet) }
    } else {
        let mut pkt = *packet;
        pkt.sequence_number = conn.next_sequence_number;
        conn.next_sequence_number = conn.next_sequence_number.wrapping_add(1);
        // SAFETY: a valid packet.
        unsafe { send_packet_on_socket(conn, &pkt) }
    };
    if result == 0 {
        m.stats.total_bytes_sent = m.stats.total_bytes_sent.wrapping_add(packet.size as u64);
        m.stats.total_packets_sent = m.stats.total_packets_sent.wrapping_add(1);
    }
    result
}

/// `connection_manager_receive_packets`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn connection_manager_receive_packets(
    manager: *mut ConnectionManager,
    connection_id: ConnectionId,
    packets: *mut *mut TransportPacket,
    packet_count: *mut u32,
) -> c_int {
    // SAFETY: null or a live manager.
    let Some(m) = (unsafe { manager.as_mut() }) else {
        return -1;
    };
    if packets.is_null() || packet_count.is_null() {
        return -1;
    }
    let Some(index) = find_connection(m, connection_id) else {
        return -2;
    };
    let conn = &mut m.connections[index];
    let count = (conn.recv_queue_tail + MAX_PACKET_QUEUE_SIZE - conn.recv_queue_head)
        % MAX_PACKET_QUEUE_SIZE;
    if count == 0 {
        // SAFETY: the caller's out pointers.
        unsafe {
            *packets = ptr::null_mut();
            *packet_count = 0;
        }
        return 0;
    }
    // SAFETY: malloc has no preconditions.
    let array = unsafe { libc::malloc(count as usize * size_of::<TransportPacket>()) }
        .cast::<TransportPacket>();
    // SAFETY: the caller's out pointer.
    unsafe { *packets = array };
    if array.is_null() {
        return -3;
    }
    for i in 0..count as usize {
        if let Some(p) = dequeue_received_packet(conn) {
            // SAFETY: `array` holds `count` packets.
            unsafe { array.add(i).write(p) };
        }
    }
    // SAFETY: the caller's out pointer.
    unsafe { *packet_count = count };
    0
}

/// `connection_manager_free_packet`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn connection_manager_free_packet(packet: *mut TransportPacket) {
    // SAFETY: null or a packet from this manager.
    if let Some(p) = unsafe { packet.as_mut() } {
        if !p.data.is_null() {
            // SAFETY: malloc'ed by the manager.
            unsafe { libc::free(p.data.cast()) };
            p.data = ptr::null_mut();
        }
    }
}

/// `connection_manager_free_packets`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn connection_manager_free_packets(
    packets: *mut TransportPacket,
    count: u32,
) {
    if packets.is_null() {
        return;
    }
    for i in 0..count as usize {
        // SAFETY: the array holds `count` packets.
        unsafe { connection_manager_free_packet(packets.add(i)) };
    }
    // SAFETY: malloc'ed by connection_manager_receive_packets.
    unsafe { libc::free(packets.cast()) };
}

/// `connection_manager_set_state_change_callback`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn connection_manager_set_state_change_callback(
    manager: *mut ConnectionManager,
    callback: StateChangeCallback,
    user_data: *mut c_void,
) {
    // SAFETY: null or a live manager.
    if let Some(m) = unsafe { manager.as_mut() } {
        m.callbacks.state_change = callback;
        m.callbacks.user_data = user_data;
    }
}

/// `connection_manager_set_packet_received_callback`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn connection_manager_set_packet_received_callback(
    manager: *mut ConnectionManager,
    callback: PacketReceivedCallback,
    user_data: *mut c_void,
) {
    // SAFETY: null or a live manager.
    if let Some(m) = unsafe { manager.as_mut() } {
        m.callbacks.packet_received = callback;
        m.callbacks.user_data = user_data;
    }
}

/// `connection_manager_set_disconnection_callback`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn connection_manager_set_disconnection_callback(
    manager: *mut ConnectionManager,
    callback: DisconnectionCallback,
    user_data: *mut c_void,
) {
    // SAFETY: null or a live manager.
    if let Some(m) = unsafe { manager.as_mut() } {
        m.callbacks.disconnection = callback;
        m.callbacks.user_data = user_data;
    }
}

/// `connection_manager_update`. `delta_time` is unused, as in C.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn connection_manager_update(
    manager: *mut ConnectionManager,
    _delta_time: f32,
) -> c_int {
    // SAFETY: null or a live manager.
    let Some(m) = (unsafe { manager.as_mut() }) else {
        return -1;
    };
    let now = now();
    let callbacks = m.callbacks;
    for conn in m.connections.iter_mut() {
        if conn.id == 0 {
            continue;
        }
        let inactive_time = time_diff_ms(conn.last_activity_time, now);
        if (conn.state == CONNECTION_CONNECTING || conn.state == CONNECTION_CONNECTED)
            && inactive_time > f64::from(conn.timeout_ms)
        {
            set_connection_state(&callbacks, conn, CONNECTION_DISCONNECTED);
            if let Some(cb) = callbacks.disconnection {
                // SAFETY: the caller's callback, with the caller's user data.
                unsafe { cb(conn.id, c"Timeout".as_ptr(), callbacks.user_data) };
            }
        }
        if conn.state == CONNECTION_CONNECTED || conn.state == CONNECTION_CONNECTING {
            receive_packets_on_socket(conn);
            check_timeouts_and_resend(conn);
            if conn.state == CONNECTION_CONNECTING && conn.recv_queue_head != conn.recv_queue_tail {
                set_connection_state(&callbacks, conn, CONNECTION_CONNECTED);
            }
        }
    }
    0
}

/// `connection_manager_set_bandwidth_limit`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn connection_manager_set_bandwidth_limit(
    manager: *mut ConnectionManager,
    connection_id: ConnectionId,
    bytes_per_second: u32,
) {
    // SAFETY: null or a live manager.
    let Some(m) = (unsafe { manager.as_mut() }) else {
        return;
    };
    if let Some(i) = find_connection(m, connection_id) {
        m.connections[i].bandwidth_limit = bytes_per_second;
    }
}

/// `connection_manager_get_statistics`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn connection_manager_get_statistics(
    manager: *mut ConnectionManager,
    stats: *mut ConnectionStats,
) -> c_int {
    // SAFETY: null or a live manager / out pointer.
    let (Some(m), Some(stats)) = (unsafe { manager.as_ref() }, unsafe { stats.as_mut() }) else {
        return -1;
    };
    *stats = m.stats;
    stats.active_connections = m
        .connections
        .iter()
        .filter(|c| c.state == CONNECTION_CONNECTED)
        .count() as u32;
    stats.total_connections = u32::from(m.max_connections);
    0
}

/// `connection_manager_create_server`. The socket is bound and never read,
/// as in C; a second call leaks the first socket, as in C.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn connection_manager_create_server(
    manager: *mut ConnectionManager,
    bind_address: *const c_char,
    port: u16,
) -> c_int {
    // SAFETY: null or a live manager.
    let Some(m) = (unsafe { manager.as_mut() }) else {
        return -1;
    };
    if bind_address.is_null() {
        return -1;
    }
    // SAFETY: plain socket calls on a socket we own, with a NUL-terminated
    // string and a sockaddr_in.
    unsafe {
        let sock = libc::socket(libc::AF_INET, libc::SOCK_DGRAM, 0);
        if sock < 0 {
            return -2;
        }
        m.server_address = zeroed();
        m.server_address.sin_family = libc::AF_INET as libc::sa_family_t;
        m.server_address.sin_port = port.to_be();
        if inet_pton(
            libc::AF_INET,
            bind_address,
            (&raw mut m.server_address.sin_addr).cast(),
        ) <= 0
        {
            libc::close(sock);
            return -3;
        }
        if libc::bind(
            sock,
            (&raw const m.server_address).cast(),
            size_of::<libc::sockaddr_in>() as libc::socklen_t,
        ) < 0
        {
            libc::close(sock);
            return -4;
        }
        m.server_socket = sock;
    }
    m.is_server = true;
    0
}

/// `connection_manager_shutdown_server`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn connection_manager_shutdown_server(
    manager: *mut ConnectionManager,
) -> c_int {
    // SAFETY: null or a live manager.
    let Some(m) = (unsafe { manager.as_mut() }) else {
        return -1;
    };
    if m.server_socket >= 0 {
        // SAFETY: the manager owns the descriptor.
        unsafe { libc::close(m.server_socket) };
        m.server_socket = -1;
    }
    m.is_server = false;
    0
}

/// `connection_manager_is_server`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn connection_manager_is_server(manager: *mut ConnectionManager) -> bool {
    // SAFETY: null or a live manager.
    unsafe { manager.as_ref() }.is_some_and(|m| m.is_server)
}
