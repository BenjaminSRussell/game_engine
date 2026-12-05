//! Port of `src/engine/network/transport/reliable_channel.c`: sequenced,
//! acknowledged, retransmitting delivery over a UDP socket.
//!
//! `ReliableChannel` and its packet slots mirror
//! `network/transport/reliable_channel.h` field for field (callers read
//! them), and the channel is allocated with the C allocator as in C.
//!
//! Wire format (native byte order): a 12-byte header (`u32` sequence, `u32`
//! ack = the receiver's next expected sequence, `u32` ack bits), then the
//! payload. A header alone is an ack.
//!
//! Sequence arithmetic: C computes `(u32)((i32)b - (i32)a)`, which relies on
//! signed overflow, and `1 << 31` on an `int`. Both are undefined in C;
//! unoptimised builds wrap, and this port wraps explicitly.
//!
//! The header also declares `reliable_channel_get_stats`, `_is_empty`,
//! `_is_full`, `_get_pending_count`, `_get_unacked_count`, `_reset_stats`,
//! `_set_timeout`, `_set_max_retries` and `_set_resend_interval`, which the
//! C file never implemented; they are not exported here either.

#![allow(
    clippy::missing_safety_doc,
    reason = "each export has the contract of the C function of the same name"
)]

use core::ffi::{c_char, c_void};
use core::ptr;

use crate::engine::{Level, calloc, free, get_current_time_ms, log, malloc, udp_socket_send_to};

/// `RELIABLE_CHANNEL_BUFFER_SIZE`.
pub const BUFFER_SIZE: usize = 1024;
/// `RELIABLE_CHANNEL_MAX_RETRIES`.
pub const MAX_RETRIES: u32 = 32;
/// `RELIABLE_CHANNEL_TIMEOUT_MS`.
pub const TIMEOUT_MS: u64 = 5000;
/// `RELIABLE_CHANNEL_RESEND_INTERVAL_MS`.
pub const RESEND_INTERVAL_MS: u64 = 100;
const HEADER_SIZE: u32 = 12;
const MAX_PACKET_SIZE: u32 = 1200;

/// `UDPSocket` (only passed through to `udp_socket_send_to`).
#[repr(C)]
pub struct UDPSocket {
    _opaque: [u8; 0],
}

/// `NetworkAddress` (`udp_socket.h`): `char address[64]; u16 port; struct
/// sockaddr_in addr;` (16 bytes, 4-aligned on Linux and macOS).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct NetworkAddress {
    /// `address`.
    pub address: [c_char; 64],
    /// `port`.
    pub port: u16,
    /// `addr`.
    pub addr: [u32; 4],
}

/// `ReliableMode`.
pub type ReliableMode = i32;

/// `ReliablePacket`: one send slot.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct ReliablePacket {
    /// `sequence`.
    pub sequence: u32,
    /// `data`, `malloc`ed; NULL when the slot is free.
    pub data: *mut u8,
    /// `size`.
    pub size: u32,
    /// `timestamp`: ms of the last send attempt.
    pub timestamp: u64,
    /// `retry_count`.
    pub retry_count: u32,
    /// `acked`.
    pub acked: bool,
    /// `in_flight`.
    pub in_flight: bool,
}

/// `ReceivedPacket`: one receive slot.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct ReceivedPacket {
    /// `sequence`.
    pub sequence: u32,
    /// `data`, `malloc`ed.
    pub data: *mut u8,
    /// `size`.
    pub size: u32,
    /// `received`.
    pub received: bool,
}

/// `ReliableChannel`.
#[repr(C)]
#[derive(Debug)]
pub struct ReliableChannel {
    /// `mode` (stored, not used).
    pub mode: ReliableMode,
    /// `socket`.
    pub socket: *mut UDPSocket,
    /// `remote_address`.
    pub remote_address: NetworkAddress,
    /// `send_buffer`, indexed round-robin by `send_tail`.
    pub send_buffer: [ReliablePacket; BUFFER_SIZE],
    /// `send_sequence`: next sequence to send.
    pub send_sequence: u32,
    /// `send_head`.
    pub send_head: u32,
    /// `send_tail`.
    pub send_tail: u32,
    /// `send_count`.
    pub send_count: u32,
    /// `recv_buffer`, indexed by `sequence % BUFFER_SIZE`.
    pub recv_buffer: [ReceivedPacket; BUFFER_SIZE],
    /// `recv_sequence`: next sequence to deliver.
    pub recv_sequence: u32,
    /// `recv_head` (unused).
    pub recv_head: u32,
    /// `recv_tail` (unused).
    pub recv_tail: u32,
    /// `recv_count` (unused).
    pub recv_count: u32,
    /// `remote_sequence` (unused).
    pub remote_sequence: u32,
    /// `ack_bits`.
    pub ack_bits: u32,
    /// `last_ack`: the ack field of the last packet processed.
    pub last_ack: u32,
    /// `last_ack_bits`.
    pub last_ack_bits: u32,
    /// `last_ack_send_time`.
    pub last_ack_send_time: u64,
    /// `last_ack_receive_time` (unused).
    pub last_ack_receive_time: u64,
    /// `packets_sent` (unused).
    pub packets_sent: u32,
    /// `packets_received` (unused).
    pub packets_received: u32,
    /// `packets_resent` (unused).
    pub packets_resent: u32,
    /// `packets_dropped` (unused).
    pub packets_dropped: u32,
    /// `acks_sent` (unused).
    pub acks_sent: u32,
    /// `acks_received` (unused).
    pub acks_received: u32,
    /// `rtt_ms` (unused).
    pub rtt_ms: f32,
    /// `packet_loss_rate` (unused).
    pub packet_loss_rate: f32,
    /// `is_initialized` (never set).
    pub is_initialized: bool,
}

#[cfg(target_pointer_width = "64")]
const _: () = {
    assert!(size_of::<NetworkAddress>() == 84);
    assert!(size_of::<ReliablePacket>() == 40);
    assert!(size_of::<ReceivedPacket>() == 24);
    assert!(size_of::<ReliableChannel>() == 65744);
};

/// `sequence_diff(a, b)`: `b - a` modulo 2^32.
fn sequence_diff(a: u32, b: u32) -> u32 {
    b.wrapping_sub(a)
}

/// `sequence_greater_than(a, b)`: true when `b` is at most 2^31 - 1 ahead of
/// `a` (including equal).
fn sequence_greater_than(a: u32, b: u32) -> bool {
    sequence_diff(a, b) < 0x8000_0000
}

unsafe fn channel<'a>(p: *mut ReliableChannel) -> Option<&'a mut ReliableChannel> {
    // SAFETY: NULL or a channel from reliable_channel_create.
    unsafe { p.as_mut() }
}

/// `ReliableChannel *reliable_channel_create(ReliableMode, UDPSocket *, const
/// NetworkAddress *)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn reliable_channel_create(
    mode: ReliableMode,
    socket: *mut UDPSocket,
    remote_address: *const NetworkAddress,
) -> *mut ReliableChannel {
    if socket.is_null() || remote_address.is_null() {
        log(
            Level::Error,
            format_args!("Invalid parameters for reliable channel creation"),
        );
        return ptr::null_mut();
    }
    // SAFETY: zeroed allocation (valid for every field); `remote_address`
    // checked non-NULL.
    unsafe {
        let c = calloc(1, size_of::<ReliableChannel>()).cast::<ReliableChannel>();
        if c.is_null() {
            log(
                Level::Error,
                format_args!("Failed to allocate reliable channel"),
            );
            return ptr::null_mut();
        }
        (*c).mode = mode;
        (*c).socket = socket;
        (*c).remote_address = *remote_address;
        (*c).last_ack_send_time = get_current_time_ms();
        log(
            Level::Info,
            format_args!("Created reliable channel (mode: {mode})"),
        );
        c
    }
}

/// `void reliable_channel_destroy(ReliableChannel *)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn reliable_channel_destroy(channel_ptr: *mut ReliableChannel) {
    if channel_ptr.is_null() {
        return;
    }
    // SAFETY: every data pointer is NULL or malloc'ed.
    unsafe {
        let c = &*channel_ptr;
        for p in &c.send_buffer {
            if !p.data.is_null() {
                free(p.data.cast());
            }
        }
        for p in &c.recv_buffer {
            if !p.data.is_null() {
                free(p.data.cast());
            }
        }
        free(channel_ptr.cast());
    }
    log(Level::Info, format_args!("Destroyed reliable channel"));
}

/// `bool reliable_channel_send(ReliableChannel *, const void *data, u32 size)`:
/// queues the payload (1..=1200 bytes) in the next send slot and sends it.
/// True once queued, even if the datagram send fails.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn reliable_channel_send(
    channel_ptr: *mut ReliableChannel,
    data: *const c_void,
    size: u32,
) -> bool {
    // SAFETY: see `channel`; `data` holds `size` bytes.
    unsafe {
        let Some(c) = channel(channel_ptr) else {
            return false;
        };
        if data.is_null() || size == 0 {
            return false;
        }
        if size > MAX_PACKET_SIZE {
            log(
                Level::Error,
                format_args!("Packet too large: {size} bytes (max: {MAX_PACKET_SIZE})"),
            );
            return false;
        }
        if c.send_count as usize >= BUFFER_SIZE {
            log(
                Level::Warn,
                format_args!("Send buffer full, dropping packet"),
            );
            return false;
        }
        let slot = c.send_tail as usize;
        let packet = &mut c.send_buffer[slot];
        if !packet.data.is_null() {
            free(packet.data.cast());
        }
        packet.data = malloc(size as usize).cast();
        if packet.data.is_null() {
            log(Level::Error, format_args!("Failed to allocate packet data"));
            return false;
        }
        ptr::copy(data.cast::<u8>(), packet.data, size as usize);
        packet.size = size;
        packet.sequence = c.send_sequence;
        c.send_sequence = c.send_sequence.wrapping_add(1);
        packet.timestamp = get_current_time_ms();
        packet.retry_count = 0;
        packet.acked = false;
        packet.in_flight = true;

        c.send_tail = (c.send_tail + 1) % BUFFER_SIZE as u32;
        c.send_count += 1;

        send_packet(c, slot);
        let sequence = c.send_buffer[slot].sequence;
        log(
            Level::Debug,
            format_args!("Sent packet {sequence} ({size} bytes)"),
        );
        true
    }
}

/// `bool reliable_channel_receive(ReliableChannel *, void *data, u32 *size)`.
/// Scans the receive slots in index order: a stored packet ahead of
/// `recv_sequence` moves it forward (skipping lost packets); the packet at
/// `recv_sequence` is delivered if `*size` is large enough. `*size` is set
/// to 0 when nothing is delivered and no slot matched.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn reliable_channel_receive(
    channel_ptr: *mut ReliableChannel,
    data: *mut c_void,
    size: *mut u32,
) -> bool {
    // SAFETY: see `channel`; `data` has room for `*size` bytes.
    unsafe {
        let Some(c) = channel(channel_ptr) else {
            return false;
        };
        if data.is_null() || size.is_null() {
            return false;
        }
        for i in 0..BUFFER_SIZE {
            let p = c.recv_buffer[i];
            if !(p.received && !p.data.is_null() && p.size > 0) {
                continue;
            }
            if sequence_greater_than(p.sequence, c.recv_sequence) {
                c.recv_sequence = p.sequence;
            }
            if p.sequence == c.recv_sequence {
                if *size >= p.size {
                    ptr::copy(p.data, data.cast::<u8>(), p.size as usize);
                    *size = p.size;
                    free(p.data.cast());
                    c.recv_buffer[i].data = ptr::null_mut();
                    c.recv_buffer[i].received = false;
                    c.recv_sequence = c.recv_sequence.wrapping_add(1);
                    log(
                        Level::Debug,
                        format_args!("Received packet {} ({} bytes)", p.sequence, *size),
                    );
                    return true;
                }
                log(
                    Level::Error,
                    format_args!(
                        "Receive buffer too small: {} bytes needed, {} available",
                        p.size, *size
                    ),
                );
                return false;
            }
        }
        *size = 0;
        false
    }
}

/// `void reliable_channel_update(ReliableChannel *, f32 delta_time)`:
/// retransmits overdue packets and frees old ones.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn reliable_channel_update(
    channel_ptr: *mut ReliableChannel,
    _delta_time: f32,
) {
    // SAFETY: see `channel`.
    unsafe {
        let Some(c) = channel(channel_ptr) else {
            return;
        };
        let now = get_current_time_ms();
        c.last_ack_send_time = now;
        retransmit_lost(c, now);
        cleanup_old(c, now);
    }
}

/// `reliable_channel_calculate_ack_bits`: bit i set if packet
/// `recv_sequence - i - 1` is stored. (The `sequence` argument is unused in C.)
fn ack_bits(c: &ReliableChannel) -> u32 {
    let mut bits = 0u32;
    for i in 0..32u32 {
        let seq = c.recv_sequence.wrapping_sub(i).wrapping_sub(1);
        if c.recv_buffer
            .iter()
            .any(|p| p.received && p.sequence == seq)
        {
            bits |= 1 << i;
        }
    }
    bits
}

fn header_bytes(sequence: u32, ack: u32, bits: u32) -> [u8; HEADER_SIZE as usize] {
    let mut h = [0u8; HEADER_SIZE as usize];
    h[0..4].copy_from_slice(&sequence.to_ne_bytes());
    h[4..8].copy_from_slice(&ack.to_ne_bytes());
    h[8..12].copy_from_slice(&bits.to_ne_bytes());
    h
}

/// `reliable_channel_send_packet` for send slot `slot`.
unsafe fn send_packet(c: &mut ReliableChannel, slot: usize) {
    let p = c.send_buffer[slot];
    if p.data.is_null() {
        return;
    }
    let ack = c.recv_sequence;
    let mut buf = Vec::with_capacity((HEADER_SIZE + p.size) as usize);
    buf.extend_from_slice(&header_bytes(p.sequence, ack, ack_bits(c)));
    // SAFETY: `p.data` holds `p.size` bytes; socket and address are the
    // channel's.
    unsafe {
        buf.extend_from_slice(core::slice::from_raw_parts(p.data, p.size as usize));
        let ok = udp_socket_send_to(
            c.socket,
            &raw const c.remote_address,
            buf.as_ptr().cast(),
            buf.len() as u32,
        );
        if ok {
            c.send_buffer[slot].timestamp = get_current_time_ms();
            c.send_buffer[slot].in_flight = true;
            log(
                Level::Debug,
                format_args!("Sent packet {} with ack {ack}", p.sequence),
            );
        } else {
            log(
                Level::Error,
                format_args!("Failed to send packet {}", p.sequence),
            );
        }
    }
}

/// `void reliable_channel_send_packet(ReliableChannel *, ReliablePacket *)`.
/// `packet` is normally one of the channel's send slots; any packet works.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn reliable_channel_send_packet(
    channel_ptr: *mut ReliableChannel,
    packet: *mut ReliablePacket,
) {
    // SAFETY: see `channel`; `packet` is NULL or a live packet.
    unsafe {
        let Some(c) = channel(channel_ptr) else {
            return;
        };
        if packet.is_null() {
            return;
        }
        let base = c.send_buffer.as_mut_ptr();
        let offset = (packet as usize).wrapping_sub(base as usize);
        let stride = size_of::<ReliablePacket>();
        if offset % stride == 0 && offset / stride < BUFFER_SIZE {
            send_packet(c, offset / stride);
            return;
        }
        // A packet outside the channel: same steps on a copy, written back.
        let p = *packet;
        if p.data.is_null() {
            return;
        }
        let ack = c.recv_sequence;
        let mut buf = header_bytes(p.sequence, ack, ack_bits(c)).to_vec();
        buf.extend_from_slice(core::slice::from_raw_parts(p.data, p.size as usize));
        if udp_socket_send_to(
            c.socket,
            &raw const c.remote_address,
            buf.as_ptr().cast(),
            buf.len() as u32,
        ) {
            (*packet).timestamp = get_current_time_ms();
            (*packet).in_flight = true;
            log(
                Level::Debug,
                format_args!("Sent packet {} with ack {ack}", p.sequence),
            );
        } else {
            log(
                Level::Error,
                format_args!("Failed to send packet {}", p.sequence),
            );
        }
    }
}

/// `void reliable_channel_send_ack(ReliableChannel *)`: a header-only
/// packet with sequence 0.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn reliable_channel_send_ack(channel_ptr: *mut ReliableChannel) {
    // SAFETY: see `channel`.
    unsafe {
        let Some(c) = channel(channel_ptr) else {
            return;
        };
        let ack = c.recv_sequence;
        let bits = ack_bits(c);
        let h = header_bytes(0, ack, bits);
        if udp_socket_send_to(
            c.socket,
            &raw const c.remote_address,
            h.as_ptr().cast(),
            HEADER_SIZE,
        ) {
            log(
                Level::Debug,
                format_args!("Sent ack {ack} (bits: 0x{bits:08X})"),
            );
        } else {
            log(Level::Error, format_args!("Failed to send ack packet"));
        }
    }
}

/// `void reliable_channel_process_packet(ReliableChannel *, const u8 *data,
/// u32 size)`: applies the header's ack, then stores the payload if any.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn reliable_channel_process_packet(
    channel_ptr: *mut ReliableChannel,
    data: *const u8,
    size: u32,
) {
    // SAFETY: see `channel`; `data` holds `size` bytes.
    unsafe {
        if channel_ptr.is_null() || data.is_null() || size < HEADER_SIZE {
            return;
        }
        let bytes = core::slice::from_raw_parts(data, size as usize);
        let word = |i: usize| u32::from_ne_bytes(bytes[i..i + 4].try_into().unwrap());
        let (sequence, ack, bits) = (word(0), word(4), word(8));
        reliable_channel_process_ack(channel_ptr, ack, bits);
        if size == HEADER_SIZE {
            log(
                Level::Debug,
                format_args!("Received ack-only packet (ack: {ack}, bits: 0x{bits:08X})"),
            );
            return;
        }
        reliable_channel_process_data_packet(
            channel_ptr,
            sequence,
            data.add(HEADER_SIZE as usize),
            size - HEADER_SIZE,
        );
    }
}

/// `void reliable_channel_process_ack(ReliableChannel *, u32 ack, u32
/// ack_bits)`: marks in-flight packets acked (the one equal to `ack`, and
/// those 1..=32 behind it whose bit is set), then frees acked slots.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn reliable_channel_process_ack(
    channel_ptr: *mut ReliableChannel,
    ack: u32,
    ack_bits: u32,
) {
    // SAFETY: see `channel`.
    let Some(c) = (unsafe { channel(channel_ptr) }) else {
        return;
    };
    c.last_ack = ack;
    c.last_ack_bits = ack_bits;
    for p in c.send_buffer.iter_mut().filter(|p| p.in_flight) {
        if p.sequence == ack {
            p.acked = true;
            p.in_flight = false;
            log(Level::Debug, format_args!("Packet {} acked", p.sequence));
        } else if sequence_greater_than(ack, p.sequence) {
            // Same test as C, which never acks here: this branch is taken
            // only when the packet is at or after `ack`, and then
            // `ack - sequence` is at least 2^31, never 1..=32.
            let diff = sequence_diff(p.sequence, ack);
            if (1..=32).contains(&diff) && ack_bits & (1u32 << (diff - 1)) != 0 {
                p.acked = true;
                p.in_flight = false;
                log(
                    Level::Debug,
                    format_args!("Packet {} acked (bits)", p.sequence),
                );
            }
        }
    }
    cleanup_acked(c);
}

/// `void reliable_channel_process_data_packet(ReliableChannel *, u32
/// sequence, const u8 *data, u32 size)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn reliable_channel_process_data_packet(
    channel_ptr: *mut ReliableChannel,
    sequence: u32,
    data: *const u8,
    size: u32,
) {
    // SAFETY: see `channel`; `data` holds `size` bytes.
    unsafe {
        let Some(c) = channel(channel_ptr) else {
            return;
        };
        if data.is_null() || size == 0 {
            return;
        }
        if !sequence_greater_than(sequence, c.recv_sequence) {
            log(
                Level::Debug,
                format_args!(
                    "Discarding old packet {sequence} (current: {})",
                    c.recv_sequence
                ),
            );
            return;
        }
        if c.recv_buffer
            .iter()
            .any(|p| p.received && p.sequence == sequence)
        {
            log(
                Level::Debug,
                format_args!("Duplicate packet {sequence}, discarding"),
            );
            return;
        }
        let p = &mut c.recv_buffer[sequence as usize % BUFFER_SIZE];
        if !p.data.is_null() {
            free(p.data.cast());
        }
        p.data = malloc(size as usize).cast();
        if p.data.is_null() {
            log(
                Level::Error,
                format_args!("Failed to allocate receive packet data"),
            );
            return;
        }
        ptr::copy(data, p.data, size as usize);
        p.size = size;
        p.sequence = sequence;
        p.received = true;
        log(
            Level::Debug,
            format_args!("Received packet {sequence} ({size} bytes)"),
        );
    }
}

unsafe fn retransmit_lost(c: &mut ReliableChannel, now: u64) {
    for i in 0..BUFFER_SIZE {
        let p = c.send_buffer[i];
        if !(p.in_flight && !p.acked) || now.wrapping_sub(p.timestamp) <= RESEND_INTERVAL_MS {
            continue;
        }
        if p.retry_count < MAX_RETRIES {
            // SAFETY: slot `i` of this channel.
            unsafe { send_packet(c, i) };
            let p = &mut c.send_buffer[i];
            p.retry_count += 1;
            p.timestamp = now;
            log(
                Level::Debug,
                format_args!(
                    "Retransmitting packet {} (attempt {})",
                    p.sequence, p.retry_count
                ),
            );
        } else {
            log(
                Level::Warn,
                format_args!("Packet {} max retries exceeded, dropping", p.sequence),
            );
            c.send_buffer[i].in_flight = false;
        }
    }
}

/// `void reliable_channel_retransmit_lost_packets(ReliableChannel *, u64 now)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn reliable_channel_retransmit_lost_packets(
    channel_ptr: *mut ReliableChannel,
    current_time: u64,
) {
    // SAFETY: see `channel`.
    unsafe {
        if let Some(c) = channel(channel_ptr) {
            retransmit_lost(c, current_time);
        }
    }
}

unsafe fn cleanup_old(c: &mut ReliableChannel, now: u64) {
    for p in c.send_buffer.iter_mut() {
        if p.acked && !p.data.is_null() && now.wrapping_sub(p.timestamp) > TIMEOUT_MS {
            // SAFETY: malloc'ed data.
            unsafe { free(p.data.cast()) };
            p.data = ptr::null_mut();
            p.size = 0;
            p.acked = false;
            log(
                Level::Debug,
                format_args!("Cleaned up acked packet {}", p.sequence),
            );
        }
    }
    let recv_sequence = c.recv_sequence;
    for p in c.recv_buffer.iter_mut() {
        if p.received
            && !p.data.is_null()
            && sequence_diff(p.sequence, recv_sequence) > BUFFER_SIZE as u32
        {
            // SAFETY: malloc'ed data.
            unsafe { free(p.data.cast()) };
            p.data = ptr::null_mut();
            p.size = 0;
            p.received = false;
            log(
                Level::Debug,
                format_args!("Cleaned up old receive packet {}", p.sequence),
            );
        }
    }
}

/// `void reliable_channel_cleanup_old_packets(ReliableChannel *, u64 now)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn reliable_channel_cleanup_old_packets(
    channel_ptr: *mut ReliableChannel,
    current_time: u64,
) {
    // SAFETY: see `channel`.
    unsafe {
        if let Some(c) = channel(channel_ptr) {
            cleanup_old(c, current_time);
        }
    }
}

/// Frees acked send slots. `send_head` only advances when the freed slot is
/// the head, so `send_count` can stay high after out-of-order acks (as in C).
fn cleanup_acked(c: &mut ReliableChannel) {
    for i in 0..BUFFER_SIZE {
        let p = &mut c.send_buffer[i];
        if p.acked && !p.data.is_null() {
            // SAFETY: malloc'ed data.
            unsafe { free(p.data.cast()) };
            p.data = ptr::null_mut();
            p.size = 0;
            p.acked = false;
            if i as u32 == c.send_head {
                c.send_head = (c.send_head + 1) % BUFFER_SIZE as u32;
                c.send_count = c.send_count.wrapping_sub(1);
            }
        }
    }
}

/// `void reliable_channel_cleanup_acked_packets(ReliableChannel *)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn reliable_channel_cleanup_acked_packets(channel_ptr: *mut ReliableChannel) {
    // SAFETY: see `channel`.
    if let Some(c) = unsafe { channel(channel_ptr) } {
        cleanup_acked(c);
    }
}

/// `void reliable_channel_get_statistics(const ReliableChannel *, u32 *sent,
/// u32 *received, u32 *lost, f32 *rtt_ms)`: counts the occupied send slots.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn reliable_channel_get_statistics(
    channel_ptr: *const ReliableChannel,
    out_sent: *mut u32,
    out_received: *mut u32,
    out_lost: *mut u32,
    out_rtt_ms: *mut f32,
) {
    // SAFETY: NULL or live; outputs NULL or writable.
    unsafe {
        let Some(c) = channel_ptr.as_ref() else {
            return;
        };
        let (mut sent, mut received, mut lost) = (0u32, 0u32, 0u32);
        for p in c.send_buffer.iter().filter(|p| !p.data.is_null()) {
            sent += 1;
            if p.acked {
                received += 1;
            } else if p.retry_count >= MAX_RETRIES {
                lost += 1;
            }
        }
        let rtt = if received > 0 {
            RESEND_INTERVAL_MS as f32 * 2.0
        } else {
            0.0
        };
        if !out_sent.is_null() {
            *out_sent = sent;
        }
        if !out_received.is_null() {
            *out_received = received;
        }
        if !out_lost.is_null() {
            *out_lost = lost;
        }
        if !out_rtt_ms.is_null() {
            *out_rtt_ms = rtt;
        }
    }
}

/// `void reliable_channel_reset_statistics(ReliableChannel *)`: restarts
/// the retry count and timer of every queued packet and clears the last ack.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn reliable_channel_reset_statistics(channel_ptr: *mut ReliableChannel) {
    // SAFETY: see `channel`.
    unsafe {
        let Some(c) = channel(channel_ptr) else {
            return;
        };
        for p in c.send_buffer.iter_mut().filter(|p| !p.data.is_null()) {
            p.retry_count = 0;
            p.timestamp = get_current_time_ms();
        }
        c.last_ack = 0;
        c.last_ack_bits = 0;
        c.last_ack_send_time = get_current_time_ms();
    }
}

/// `bool reliable_channel_is_connected(const ReliableChannel *)`: true once
/// anything has been delivered.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn reliable_channel_is_connected(
    channel_ptr: *const ReliableChannel,
) -> bool {
    // SAFETY: NULL or live.
    unsafe { channel_ptr.as_ref() }.is_some_and(|c| c.recv_sequence > 0)
}

#[cfg(test)]
mod tests;
