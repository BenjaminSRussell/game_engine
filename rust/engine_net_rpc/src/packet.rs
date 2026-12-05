//! `packet.c`: big-endian packet serialization, fragmentation and
//! reassembly, and RLE compression.
//!
//! The structs are the C ones from `network/packet.h` and
//! `network/network_types.h` (sizes asserted below and in the parity test).
//! Values are written in network byte order. The packet header is the C
//! `PacketHeader` copied in host byte order.
//!
//! Where the C code has undefined behaviour, this port refuses the input
//! instead (the parity test does not feed it):
//! - `packet_write_bytes` with a size of 65534 or 65535: C narrows
//!   `2 + size` to `uint16_t`, the space check passes, and the copy runs
//!   past the buffer. Here it fails like any write that does not fit.
//! - `packet_compress` and `packet_decompress` on a packet whose `length` is
//!   not within `sizeof(PacketHeader)..=MAX_PACKET_SIZE`: C reads past the
//!   buffer (or underflows the payload size). Here they return false.

use core::ffi::{c_char, c_uint, c_void};
use core::mem::{offset_of, size_of};
use core::ptr;
use core::sync::atomic::{AtomicU16, Ordering};

use crate::c::clog;

/// `MAX_PACKET_SIZE`.
pub const MAX_PACKET_SIZE: usize = 1400;
/// `MAX_FRAGMENTS`.
pub const MAX_FRAGMENTS: usize = 32;
/// `FRAGMENT_HEADER_WIRE_SIZE`.
pub const FRAGMENT_HEADER_WIRE_SIZE: usize = 10;
/// `MAX_LARGE_PACKET_SIZE`.
pub const MAX_LARGE_PACKET_SIZE: usize = MAX_PACKET_SIZE * MAX_FRAGMENTS;
/// `NET_PACKET_FLAG_COMPRESSED`.
pub const NET_PACKET_FLAG_COMPRESSED: u8 = 1 << 1;
/// `NET_PACKET_FLAG_FRAGMENT`.
pub const NET_PACKET_FLAG_FRAGMENT: u8 = 1 << 2;

/// `sizeof(PacketHeader)`.
pub const HEADER_SIZE: usize = size_of::<PacketHeader>();
/// Offset of `PacketHeader.flags`.
const FLAGS_AT: usize = offset_of!(PacketHeader, flags);
/// Offset of `PacketHeader.data_size`.
const DATA_SIZE_AT: usize = offset_of!(PacketHeader, data_size);
/// Payload bytes per fragment.
const MAX_FRAGMENT_PAYLOAD: u32 =
    (MAX_PACKET_SIZE - HEADER_SIZE - FRAGMENT_HEADER_WIRE_SIZE) as u32;

/// C `Packet`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Packet {
    /// `buffer[MAX_PACKET_SIZE]`.
    pub buffer: [u8; MAX_PACKET_SIZE],
    /// `write_pos`.
    pub write_pos: u16,
    /// `read_pos`.
    pub read_pos: u16,
    /// `length`.
    pub length: u16,
}

impl Packet {
    /// An all-zero packet.
    pub const ZERO: Self = Self {
        buffer: [0; MAX_PACKET_SIZE],
        write_pos: 0,
        read_pos: 0,
        length: 0,
    };
}

/// C `PacketHeader` (`network/network_types.h`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PacketHeader {
    /// `packet_id`.
    pub packet_id: u32,
    /// `type`.
    pub packet_type: u8,
    /// `flags`.
    pub flags: u8,
    /// `sequence`.
    pub sequence: u16,
    /// `timestamp`.
    pub timestamp: u32,
    /// `data_size`.
    pub data_size: u16,
}

/// C `FragmentHeader`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FragmentHeader {
    /// `packet_id`.
    pub packet_id: u16,
    /// `fragment_index`.
    pub fragment_index: u16,
    /// `fragment_count`.
    pub fragment_count: u16,
    /// `total_size`.
    pub total_size: u32,
}

/// C `FragmentBuffer`.
#[repr(C)]
pub struct FragmentBuffer {
    /// `packet_id`.
    pub packet_id: u16,
    /// `received_mask`.
    pub received_mask: u32,
    /// `fragments_received`.
    pub fragments_received: u16,
    /// `total_fragments`.
    pub total_fragments: u16,
    /// `total_size`.
    pub total_size: u32,
    /// `buffer[MAX_LARGE_PACKET_SIZE]`.
    pub buffer: [u8; MAX_LARGE_PACKET_SIZE],
    /// `active`.
    pub active: bool,
    /// `timeout`.
    pub timeout: f32,
}

const _: () = {
    assert!(size_of::<Packet>() == 1406);
    assert!(size_of::<PacketHeader>() == 16);
    assert!(FLAGS_AT == 5 && DATA_SIZE_AT == 12);
    assert!(size_of::<FragmentHeader>() == 12);
    assert!(size_of::<FragmentBuffer>() == 44_824);
    assert!(offset_of!(FragmentBuffer, buffer) == 16);
    assert!(offset_of!(FragmentBuffer, timeout) == 44_820);
};

// ---- safe core on `Packet` values ----

impl Packet {
    fn has_space(&self, size: u16) -> bool {
        usize::from(self.write_pos) + usize::from(size) <= MAX_PACKET_SIZE
    }

    fn has_data(&self, size: u16) -> bool {
        u32::from(self.read_pos) + u32::from(size) <= u32::from(self.length)
    }

    fn put(&mut self, byte: u8) {
        self.buffer[usize::from(self.write_pos)] = byte;
        self.write_pos += 1;
    }

    fn at(&self, i: u16) -> u8 {
        self.buffer[usize::from(i)]
    }

    /// `packet_init_write`.
    pub fn init_write(&mut self, packet_type: u8, flags: u8) {
        *self = Self::ZERO;
        self.write_pos = HEADER_SIZE as u16;
        self.buffer[offset_of!(PacketHeader, packet_type)] = packet_type;
        self.buffer[FLAGS_AT] = flags;
    }

    /// `packet_write_u8`.
    pub fn write_u8(&mut self, value: u8) -> bool {
        if !self.has_space(1) {
            return false;
        }
        self.put(value);
        true
    }

    /// `packet_write_u16`, big-endian.
    pub fn write_u16(&mut self, value: u16) -> bool {
        if !self.has_space(2) {
            return false;
        }
        value.to_be_bytes().into_iter().for_each(|b| self.put(b));
        true
    }

    /// `packet_write_u32`, big-endian.
    pub fn write_u32(&mut self, value: u32) -> bool {
        if !self.has_space(4) {
            return false;
        }
        value.to_be_bytes().into_iter().for_each(|b| self.put(b));
        true
    }

    /// `packet_write_u64`, big-endian.
    pub fn write_u64(&mut self, value: u64) -> bool {
        if !self.has_space(8) {
            return false;
        }
        value.to_be_bytes().into_iter().for_each(|b| self.put(b));
        true
    }

    /// `packet_write_string`: a length byte (at most 255) and the bytes.
    /// Like C, the length is first narrowed to `uint16_t`.
    pub fn write_string(&mut self, s: &[u8]) -> bool {
        let len = (s.len() as u16).min(255);
        if !self.has_space(1 + len) {
            return false;
        }
        self.write_u8(len as u8);
        let at = usize::from(self.write_pos);
        self.buffer[at..at + usize::from(len)].copy_from_slice(&s[..usize::from(len)]);
        self.write_pos += len;
        true
    }

    /// `packet_write_bytes`: a u16 length and the bytes. `data` is not empty.
    pub fn write_bytes(&mut self, data: &[u8]) -> bool {
        let size = data.len();
        // C checks `(uint16_t)(2 + size)`; see the module docs.
        if size > usize::from(u16::MAX) - 2 || !self.has_space(2 + size as u16) {
            return false;
        }
        self.write_u16(size as u16);
        let at = usize::from(self.write_pos);
        self.buffer[at..at + size].copy_from_slice(data);
        self.write_pos += size as u16;
        true
    }

    /// `packet_read_u8`.
    pub fn read_u8(&mut self) -> Option<u8> {
        if !self.has_data(1) {
            return None;
        }
        let v = self.at(self.read_pos);
        self.read_pos += 1;
        Some(v)
    }

    /// `packet_read_u16`, big-endian.
    pub fn read_u16(&mut self) -> Option<u16> {
        if !self.has_data(2) {
            return None;
        }
        let p = self.read_pos;
        let v = u16::from_be_bytes([self.at(p), self.at(p + 1)]);
        self.read_pos += 2;
        Some(v)
    }

    /// `packet_read_u32`, big-endian.
    pub fn read_u32(&mut self) -> Option<u32> {
        if !self.has_data(4) {
            return None;
        }
        let p = self.read_pos;
        let v = u32::from_be_bytes([self.at(p), self.at(p + 1), self.at(p + 2), self.at(p + 3)]);
        self.read_pos += 4;
        Some(v)
    }

    /// `packet_read_u64`, big-endian.
    pub fn read_u64(&mut self) -> Option<u64> {
        if !self.has_data(8) {
            return None;
        }
        let p = usize::from(self.read_pos);
        let mut b = [0u8; 8];
        b.copy_from_slice(&self.buffer[p..p + 8]);
        self.read_pos += 8;
        Some(u64::from_be_bytes(b))
    }

    /// `packet_read_string` into `out` (`buffer_size` bytes, at least 1):
    /// copies at most `buffer_size - 1` bytes and a NUL, and skips the whole
    /// string.
    pub fn read_string(&mut self, out: &mut [u8]) -> bool {
        let Some(len) = self.read_u8() else {
            return false;
        };
        if !self.has_data(u16::from(len)) {
            return false;
        }
        let copy_len = usize::from(len).min(out.len() - 1);
        let p = usize::from(self.read_pos);
        out[..copy_len].copy_from_slice(&self.buffer[p..p + copy_len]);
        out[copy_len] = 0;
        self.read_pos += u16::from(len);
        true
    }

    /// `packet_read_bytes` into `out` (not empty): copies at most
    /// `out.len()` bytes and skips the whole field.
    pub fn read_bytes(&mut self, out: &mut [u8]) -> bool {
        let Some(data_size) = self.read_u16() else {
            return false;
        };
        if !self.has_data(data_size) {
            return false;
        }
        let copy_len = usize::from(data_size).min(out.len());
        let p = usize::from(self.read_pos);
        out[..copy_len].copy_from_slice(&self.buffer[p..p + copy_len]);
        self.read_pos += data_size;
        true
    }

    /// `packet_get_header`.
    pub fn header(&self) -> PacketHeader {
        let b = &self.buffer;
        PacketHeader {
            packet_id: u32::from_ne_bytes([b[0], b[1], b[2], b[3]]),
            packet_type: b[4],
            flags: b[FLAGS_AT],
            sequence: u16::from_ne_bytes([b[6], b[7]]),
            timestamp: u32::from_ne_bytes([b[8], b[9], b[10], b[11]]),
            data_size: u16::from_ne_bytes([b[DATA_SIZE_AT], b[DATA_SIZE_AT + 1]]),
        }
    }

    /// `packet_read_fragment_header`: reads at the read position without
    /// moving it.
    pub fn fragment_header(&self) -> Option<FragmentHeader> {
        if self.header().flags & NET_PACKET_FLAG_FRAGMENT == 0 {
            return None;
        }
        let mut probe = *self;
        Some(FragmentHeader {
            packet_id: probe.read_u16()?,
            fragment_index: probe.read_u16()?,
            fragment_count: probe.read_u16()?,
            total_size: probe.read_u32()?,
        })
    }

    /// `packet_finalize`: stores the payload size in the header.
    pub fn finalize(&mut self) -> u16 {
        let data_size = self.write_pos.wrapping_sub(HEADER_SIZE as u16);
        self.buffer[DATA_SIZE_AT..DATA_SIZE_AT + 2].copy_from_slice(&data_size.to_ne_bytes());
        self.length = self.write_pos;
        self.length
    }

    /// `packet_compress`: RLE over the payload, only when it gets smaller.
    pub fn compress(&mut self) -> bool {
        if self.header().flags & NET_PACKET_FLAG_COMPRESSED != 0 {
            return false;
        }
        let length = usize::from(self.length);
        if !(HEADER_SIZE..=MAX_PACKET_SIZE).contains(&length) {
            return false;
        }
        let payload_size = length - HEADER_SIZE;
        if payload_size == 0 {
            return true;
        }
        let payload = &self.buffer[HEADER_SIZE..length];
        let mut dest: Vec<u8> = Vec::with_capacity(payload_size);
        let mut read_idx = 0usize;
        while read_idx < payload_size {
            let mut run_len = 1usize;
            while read_idx + run_len < payload_size
                && run_len < 129
                && payload[read_idx + run_len] == payload[read_idx]
            {
                run_len += 1;
            }
            if run_len >= 2 {
                if dest.len() + 2 >= payload_size {
                    return false;
                }
                dest.push((run_len - 2 + 128) as u8);
                dest.push(payload[read_idx]);
                read_idx += run_len;
            } else {
                let mut lit_len = 0usize;
                while read_idx + lit_len < payload_size && lit_len < 128 {
                    if read_idx + lit_len + 1 < payload_size
                        && payload[read_idx + lit_len] == payload[read_idx + lit_len + 1]
                    {
                        break;
                    }
                    lit_len += 1;
                }
                if lit_len == 0 || dest.len() + 1 + lit_len >= payload_size {
                    return false;
                }
                dest.push((lit_len - 1) as u8);
                dest.extend_from_slice(&payload[read_idx..read_idx + lit_len]);
                read_idx += lit_len;
            }
        }
        if dest.len() < payload_size {
            self.buffer[HEADER_SIZE..HEADER_SIZE + dest.len()].copy_from_slice(&dest);
            self.write_pos = (HEADER_SIZE + dest.len()) as u16;
            self.buffer[FLAGS_AT] |= NET_PACKET_FLAG_COMPRESSED;
            self.finalize();
            return true;
        }
        false
    }

    /// `packet_decompress`: undoes [`Packet::compress`] when the result fits.
    pub fn decompress(&mut self) -> bool {
        if self.header().flags & NET_PACKET_FLAG_COMPRESSED == 0 {
            return false;
        }
        let length = usize::from(self.length);
        if !(HEADER_SIZE..=MAX_PACKET_SIZE).contains(&length) {
            return false;
        }
        let src = &self.buffer[HEADER_SIZE..length];
        let limit = MAX_PACKET_SIZE * 2;
        let mut dest: Vec<u8> = Vec::with_capacity(limit);
        let mut read_idx = 0usize;
        while read_idx < src.len() {
            let ctrl = src[read_idx];
            read_idx += 1;
            if ctrl >= 128 {
                if read_idx >= src.len() {
                    return false;
                }
                let len = usize::from(ctrl - 128) + 2;
                let val = src[read_idx];
                read_idx += 1;
                if dest.len() + len > limit {
                    return false;
                }
                dest.resize(dest.len() + len, val);
            } else {
                let len = usize::from(ctrl) + 1;
                if read_idx + len > src.len() || dest.len() + len > limit {
                    return false;
                }
                dest.extend_from_slice(&src[read_idx..read_idx + len]);
                read_idx += len;
            }
        }
        if dest.len() + HEADER_SIZE <= MAX_PACKET_SIZE {
            self.buffer[HEADER_SIZE..HEADER_SIZE + dest.len()].copy_from_slice(&dest);
            self.write_pos = (HEADER_SIZE + dest.len()) as u16;
            self.buffer[FLAGS_AT] &= !NET_PACKET_FLAG_COMPRESSED;
            self.finalize();
            return true;
        }
        false
    }
}

// ---- exports ----

/// `void packet_init_write(Packet *, uint8_t type, uint8_t flags)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn packet_init_write(packet: *mut Packet, packet_type: u8, flags: u8) {
    // SAFETY: NULL or a live packet.
    if let Some(p) = unsafe { packet.as_mut() } {
        p.init_write(packet_type, flags);
    }
}

/// `bool packet_init_read(Packet *, const void *data, uint16_t size)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn packet_init_read(
    packet: *mut Packet,
    data: *const c_void,
    size: u16,
) -> bool {
    if packet.is_null()
        || data.is_null()
        || usize::from(size) < HEADER_SIZE
        || usize::from(size) > MAX_PACKET_SIZE
    {
        return false;
    }
    // SAFETY: live packet; `data` holds `size` bytes.
    unsafe {
        let p = &mut *packet;
        *p = Packet::ZERO;
        ptr::copy_nonoverlapping(data.cast::<u8>(), p.buffer.as_mut_ptr(), usize::from(size));
        p.length = size;
        p.read_pos = HEADER_SIZE as u16;
    }
    true
}

macro_rules! write_export {
    ($(#[$doc:meta] $name:ident($t:ty) => $method:ident($conv:ty);)*) => {$(
        #[$doc]
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn $name(packet: *mut Packet, value: $t) -> bool {
            // SAFETY: NULL or a live packet.
            unsafe { packet.as_mut() }.is_some_and(|p| p.$method(value as $conv))
        }
    )*};
}

write_export! {
    /// `bool packet_write_u8(Packet *, uint8_t)`.
    packet_write_u8(u8) => write_u8(u8);
    /// `bool packet_write_u16(Packet *, uint16_t)`.
    packet_write_u16(u16) => write_u16(u16);
    /// `bool packet_write_u32(Packet *, uint32_t)`.
    packet_write_u32(u32) => write_u32(u32);
    /// `bool packet_write_u64(Packet *, uint64_t)`.
    packet_write_u64(u64) => write_u64(u64);
    /// `bool packet_write_i8(Packet *, int8_t)`.
    packet_write_i8(i8) => write_u8(u8);
    /// `bool packet_write_i16(Packet *, int16_t)`.
    packet_write_i16(i16) => write_u16(u16);
    /// `bool packet_write_i32(Packet *, int32_t)`.
    packet_write_i32(i32) => write_u32(u32);
}

/// `bool packet_write_float(Packet *, float)`: the bit pattern as a u32.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn packet_write_float(packet: *mut Packet, value: f32) -> bool {
    // SAFETY: NULL or a live packet.
    unsafe { packet.as_mut() }.is_some_and(|p| p.write_u32(value.to_bits()))
}

/// `bool packet_write_string(Packet *, const char *)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn packet_write_string(packet: *mut Packet, s: *const c_char) -> bool {
    if packet.is_null() || s.is_null() {
        return false;
    }
    // SAFETY: live packet; `s` is a NUL-terminated string.
    unsafe { (*packet).write_string(core::ffi::CStr::from_ptr(s).to_bytes()) }
}

/// `bool packet_write_bytes(Packet *, const void *data, uint16_t size)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn packet_write_bytes(
    packet: *mut Packet,
    data: *const c_void,
    size: u16,
) -> bool {
    if packet.is_null() || data.is_null() || size == 0 {
        return false;
    }
    // SAFETY: live packet; `data` holds `size` bytes.
    unsafe {
        (*packet).write_bytes(core::slice::from_raw_parts(
            data.cast::<u8>(),
            usize::from(size),
        ))
    }
}

macro_rules! read_export {
    ($(#[$doc:meta] $name:ident($t:ty) => $method:ident;)*) => {$(
        #[$doc]
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn $name(packet: *mut Packet, value: *mut $t) -> bool {
            if packet.is_null() || value.is_null() {
                return false;
            }
            // SAFETY: live packet; `value` is writable.
            unsafe {
                match (*packet).$method() {
                    Some(v) => {
                        *value = v as $t;
                        true
                    }
                    None => false,
                }
            }
        }
    )*};
}

read_export! {
    /// `bool packet_read_u8(Packet *, uint8_t *)`.
    packet_read_u8(u8) => read_u8;
    /// `bool packet_read_u16(Packet *, uint16_t *)`.
    packet_read_u16(u16) => read_u16;
    /// `bool packet_read_u32(Packet *, uint32_t *)`.
    packet_read_u32(u32) => read_u32;
    /// `bool packet_read_u64(Packet *, uint64_t *)`.
    packet_read_u64(u64) => read_u64;
    /// `bool packet_read_i8(Packet *, int8_t *)`.
    packet_read_i8(i8) => read_u8;
    /// `bool packet_read_i16(Packet *, int16_t *)`.
    packet_read_i16(i16) => read_u16;
    /// `bool packet_read_i32(Packet *, int32_t *)`.
    packet_read_i32(i32) => read_u32;
}

/// `bool packet_read_float(Packet *, float *)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn packet_read_float(packet: *mut Packet, value: *mut f32) -> bool {
    if packet.is_null() || value.is_null() {
        return false;
    }
    // SAFETY: live packet; `value` is writable.
    unsafe {
        match (*packet).read_u32() {
            Some(v) => {
                *value = f32::from_bits(v);
                true
            }
            None => false,
        }
    }
}

/// `bool packet_read_string(Packet *, char *buffer, uint16_t buffer_size)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn packet_read_string(
    packet: *mut Packet,
    buffer: *mut c_char,
    buffer_size: u16,
) -> bool {
    if packet.is_null() || buffer.is_null() || buffer_size == 0 {
        return false;
    }
    // SAFETY: live packet; `buffer` holds `buffer_size` bytes.
    unsafe {
        let out = core::slice::from_raw_parts_mut(buffer.cast::<u8>(), usize::from(buffer_size));
        (*packet).read_string(out)
    }
}

/// `bool packet_read_bytes(Packet *, void *buffer, uint16_t size)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn packet_read_bytes(
    packet: *mut Packet,
    buffer: *mut c_void,
    size: u16,
) -> bool {
    if packet.is_null() || buffer.is_null() || size == 0 {
        return false;
    }
    // SAFETY: live packet; `buffer` holds `size` bytes.
    unsafe {
        let out = core::slice::from_raw_parts_mut(buffer.cast::<u8>(), usize::from(size));
        (*packet).read_bytes(out)
    }
}

/// `PacketHeader packet_get_header(const Packet *)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn packet_get_header(packet: *const Packet) -> PacketHeader {
    // SAFETY: NULL or a live packet.
    unsafe { packet.as_ref() }.map_or_else(PacketHeader::default, Packet::header)
}

/// `bool packet_read_fragment_header(Packet *, FragmentHeader *)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn packet_read_fragment_header(
    packet: *mut Packet,
    header: *mut FragmentHeader,
) -> bool {
    if packet.is_null() || header.is_null() {
        return false;
    }
    // SAFETY: live packet; `header` is writable. C writes the fields it
    // managed to read even when a later one fails, so do the same.
    unsafe {
        let p = &*packet;
        if p.header().flags & NET_PACKET_FLAG_FRAGMENT == 0 {
            return false;
        }
        let mut probe = *p;
        let h = &mut *header;
        let Some(v) = probe.read_u16() else {
            return false;
        };
        h.packet_id = v;
        let Some(v) = probe.read_u16() else {
            return false;
        };
        h.fragment_index = v;
        let Some(v) = probe.read_u16() else {
            return false;
        };
        h.fragment_count = v;
        let Some(v) = probe.read_u32() else {
            return false;
        };
        h.total_size = v;
    }
    true
}

/// `uint16_t packet_finalize(Packet *)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn packet_finalize(packet: *mut Packet) -> u16 {
    // SAFETY: NULL or a live packet.
    unsafe { packet.as_mut() }.map_or(0, Packet::finalize)
}

/// The id of the next fragmented packet (C: a function-local static).
static NEXT_PACKET_ID: AtomicU16 = AtomicU16::new(1);

/// `uint16_t packet_fragment_data(const void *data, uint32_t size, uint8_t type, uint8_t flags, Packet *fragments, uint16_t max_fragments)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn packet_fragment_data(
    data: *const c_void,
    size: u32,
    packet_type: u8,
    flags: u8,
    fragments: *mut Packet,
    max_fragments: u16,
) -> u16 {
    if data.is_null() || size == 0 || fragments.is_null() || max_fragments == 0 {
        return 0;
    }
    let needed = size.wrapping_add(MAX_FRAGMENT_PAYLOAD - 1) / MAX_FRAGMENT_PAYLOAD;
    if needed > u32::from(max_fragments) {
        clog!(
            ERROR,
            c"packet_fragment: buffer too small, needed %u fragments, got %u",
            needed as c_uint,
            c_uint::from(max_fragments),
        );
        return 0;
    }
    let packet_id = NEXT_PACKET_ID.fetch_add(1, Ordering::Relaxed);
    let mut offset = 0u32;
    for i in 0..needed as u16 {
        // SAFETY: `fragments` holds `max_fragments >= needed` packets;
        // `data` holds `size` bytes.
        unsafe {
            let p = &mut *fragments.add(usize::from(i));
            p.init_write(packet_type, flags | NET_PACKET_FLAG_FRAGMENT);
            let chunk = size.wrapping_sub(offset).min(MAX_FRAGMENT_PAYLOAD) as usize;
            p.write_u16(packet_id);
            p.write_u16(i);
            p.write_u16(needed as u16);
            p.write_u32(size);
            let at = usize::from(p.write_pos);
            ptr::copy_nonoverlapping(
                data.cast::<u8>().add(offset as usize),
                p.buffer.as_mut_ptr().add(at),
                chunk,
            );
            p.write_pos += chunk as u16;
            p.finalize();
            offset = offset.wrapping_add(chunk as u32);
        }
    }
    needed as u16
}

/// `bool packet_reassemble_fragment(FragmentBuffer *, const Packet *fragment)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn packet_reassemble_fragment(
    buffer: *mut FragmentBuffer,
    fragment: *const Packet,
) -> bool {
    if buffer.is_null() || fragment.is_null() {
        return false;
    }
    // SAFETY: live buffer and fragment.
    let (b, f) = unsafe { (&mut *buffer, &*fragment) };
    let Some(fh) = f.fragment_header() else {
        return false;
    };
    if fh.fragment_count == 0 || fh.fragment_count > 32 || fh.fragment_index >= fh.fragment_count {
        return false;
    }
    if !b.active || b.packet_id != fh.packet_id {
        b.active = true;
        b.packet_id = fh.packet_id;
        b.total_fragments = fh.fragment_count;
        b.total_size = fh.total_size;
        b.received_mask = 0;
        b.fragments_received = 0;
        b.timeout = 0.0;
        if b.total_size as usize > MAX_LARGE_PACKET_SIZE {
            clog!(
                ERROR,
                c"Reassembly: Packet too large (%u)",
                b.total_size as c_uint
            );
            b.active = false;
            return false;
        }
    }
    let header_size = (HEADER_SIZE + FRAGMENT_HEADER_WIRE_SIZE) as u32;
    if u32::from(f.length) < header_size {
        return false;
    }
    let payload_size = u32::from(f.length) - header_size;
    let offset = u32::from(fh.fragment_index) * MAX_FRAGMENT_PAYLOAD;
    if offset + payload_size > b.total_size
        || (offset + payload_size) as usize > MAX_LARGE_PACKET_SIZE
    {
        clog!(ERROR, c"Reassembly: Buffer overflow");
        return false;
    }
    let (from, to, n) = (header_size as usize, offset as usize, payload_size as usize);
    b.buffer[to..to + n].copy_from_slice(&f.buffer[from..from + n]);
    let bit = 1u32 << fh.fragment_index;
    if b.received_mask & bit == 0 {
        b.received_mask |= bit;
        b.fragments_received = b.fragments_received.wrapping_add(1);
    }
    b.fragments_received == b.total_fragments
}

/// `bool packet_compress(Packet *)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn packet_compress(packet: *mut Packet) -> bool {
    // SAFETY: NULL or a live packet.
    unsafe { packet.as_mut() }.is_some_and(Packet::compress)
}

/// `bool packet_decompress(Packet *)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn packet_decompress(packet: *mut Packet) -> bool {
    // SAFETY: NULL or a live packet.
    unsafe { packet.as_mut() }.is_some_and(Packet::decompress)
}

#[cfg(test)]
mod tests;
