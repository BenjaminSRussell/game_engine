//! Port of `src/engine/network/replication/net_replication.c`.
//!
//! The structs keep the C layout (`network/replication/net_replication.h`):
//! C code reads and writes `NetReplicationSystem` and its objects directly,
//! so the system (about 71.5 MB, like the C one) and every property baseline
//! come from the C allocator.
//!
//! Behaviour kept from the C code:
//! - Object ids are slot indexes; nothing unregisters an object
//!   (`net_unregister_object`, `net_call_rpc` and `net_receive_replication`
//!   are declared in the header but defined nowhere, so they are not ported).
//! - The packet layout: per object a 4-byte net id, then per changed
//!   property its index byte and value (a string is a 2-byte length and its
//!   characters). A property that does not fit ends that object's run but
//!   later objects are still tried; the client then counts as missed.
//! - A client is missed when it gets no buffer, its packet was cut, or the
//!   per-second byte budget refuses the packet; the baseline only advances
//!   for properties every relevant client received.
//! - Priorities, flags, conditions and RPC handlers are stored but unused.
//!
//! One difference: where `calloc` fails, C dereferences null; here
//! `net_replication_create` returns null.

use crate::c::{self, clog};
use core::ffi::{c_char, c_int, c_uint, c_void};
use core::mem::size_of;
use core::ptr;

/// `NET_MAX_REPLICATED_OBJECTS`.
pub const NET_MAX_REPLICATED_OBJECTS: usize = 10000;
/// `NET_MAX_PROPERTIES_PER_OBJECT`.
pub const NET_MAX_PROPERTIES_PER_OBJECT: usize = 64;
/// `NET_MAX_CLIENTS`.
pub const NET_MAX_CLIENTS: usize = 64;
/// `NET_MAX_STRING_PROPERTY_BYTES`.
pub const NET_MAX_STRING_PROPERTY_BYTES: u32 = 256;
/// RPC handler slots per object.
const MAX_RPCS: usize = 16;
/// `kPacketCap`: the buffer size asked of `get_packet_buffer`.
const PACKET_CAP: u32 = 8192;
/// `sizeof(u32)`: the per-object net id in a packet.
const ID_BYTES: u32 = 4;

/// `NET_PROP_*` values (`NetPropertyType`).
pub mod prop {
    use core::ffi::c_int;
    /// `NET_PROP_BOOL`.
    pub const BOOL: c_int = 0;
    /// `NET_PROP_INT`.
    pub const INT: c_int = 1;
    /// `NET_PROP_FLOAT`.
    pub const FLOAT: c_int = 2;
    /// `NET_PROP_VEC3`.
    pub const VEC3: c_int = 3;
    /// `NET_PROP_QUAT`.
    pub const QUAT: c_int = 4;
    /// `NET_PROP_STRING`.
    pub const STRING: c_int = 5;
}

/// `NET_AUTHORITY_SERVER`.
pub const NET_AUTHORITY_SERVER: c_int = 0;

/// `NetProperty`.
#[repr(C)]
pub struct NetProperty {
    /// `name`.
    pub name: [c_char; 64],
    /// `type` (`NetPropertyType`).
    pub kind: c_int,
    /// `offset`: where the value sits in the object.
    pub offset: u32,
    /// `capacity`: for strings, the bytes in the field, NUL included.
    pub capacity: u32,
    /// `flags` (`ReplicationFlags`).
    pub flags: c_int,
    /// `condition`.
    pub condition: Option<unsafe extern "C" fn(*mut c_void) -> bool>,
    /// `last_value`: the shared baseline.
    pub last_value: *mut c_void,
    /// `dirty`: forces the next send.
    pub dirty: bool,
}

/// `void (*)(void *object, void *data)`.
pub type RpcHandler = Option<unsafe extern "C" fn(*mut c_void, *mut c_void)>;

/// `ReplicatedObject`.
#[repr(C)]
pub struct ReplicatedObject {
    /// `net_id`.
    pub net_id: u32,
    /// `owner_client_id`.
    pub owner_client_id: u32,
    /// `object_ptr`.
    pub object_ptr: *mut c_void,
    /// `properties`.
    pub properties: [NetProperty; NET_MAX_PROPERTIES_PER_OBJECT],
    /// `property_count`.
    pub property_count: u32,
    /// `is_relevant`.
    pub is_relevant: [bool; NET_MAX_CLIENTS],
    /// `priority`.
    pub priority: [f32; NET_MAX_CLIENTS],
    /// `send_mask`.
    pub send_mask: u64,
    /// `missed_mask`.
    pub missed_mask: u64,
    /// `rpc_handlers`.
    pub rpc_handlers: [RpcHandler; MAX_RPCS],
    /// `rpc_count`.
    pub rpc_count: u32,
}

/// `NetReplicationSystem`.
#[repr(C)]
pub struct NetReplicationSystem {
    /// `objects`.
    pub objects: [ReplicatedObject; NET_MAX_REPLICATED_OBJECTS],
    /// `object_count`.
    pub object_count: u32,
    /// `authority` (`NetAuthority`).
    pub authority: c_int,
    /// `local_client_id`.
    pub local_client_id: u32,
    /// `bytes_per_second_limit`.
    pub bytes_per_second_limit: u32,
    /// `bytes_sent_this_second`.
    pub bytes_sent_this_second: u32,
    /// `second_accumulator`.
    pub second_accumulator: f32,
    /// `enable_delta_compression`.
    pub enable_delta_compression: bool,
}

#[cfg(target_pointer_width = "64")]
const _: () = {
    assert!(size_of::<NetProperty>() == 104);
    assert!(size_of::<ReplicatedObject>() == 7152);
    assert!(size_of::<NetReplicationSystem>() == 7152 * NET_MAX_REPLICATED_OBJECTS + 32);
};

/// `net_property_wire_size`: `sizeof(Vec3)` is 16, the C SIMD union.
fn wire_size(kind: c_int) -> u32 {
    match kind {
        prop::BOOL => 1,
        prop::INT | prop::FLOAT => 4,
        prop::VEC3 | prop::QUAT => 16,
        _ => 0,
    }
}

impl NetProperty {
    /// `net_property_storage_size`.
    fn storage_size(&self) -> u32 {
        if self.kind == prop::STRING {
            self.capacity
        } else {
            wire_size(self.kind)
        }
    }

    /// `net_property_payload_size`.
    ///
    /// # Safety
    /// `field` holds the property's value.
    unsafe fn payload_size(&self, field: *const u8) -> u32 {
        if self.kind == prop::STRING {
            // SAFETY: the caller's contract.
            2 + unsafe { string_length(field, self.capacity) }
        } else {
            wire_size(self.kind)
        }
    }
}

/// `net_string_length`: characters before the first NUL, at most `capacity`.
///
/// # Safety
/// `field` holds `capacity` bytes, or a NUL before them.
unsafe fn string_length(field: *const u8, capacity: u32) -> u32 {
    let mut n = 0;
    // SAFETY: reads stop at the NUL or the capacity.
    while n < capacity && unsafe { *field.add(n as usize) } != 0 {
        n += 1;
    }
    n
}

/// `net_write_payload`.
///
/// # Safety
/// `cursor` has room for the payload; `field` holds the value.
unsafe fn write_payload(cursor: *mut u8, prop: &NetProperty, field: *const u8) {
    // SAFETY: the caller's contract.
    unsafe {
        let size = prop.payload_size(field);
        if prop.kind == prop::STRING {
            let length = (size - 2) as u16;
            ptr::copy_nonoverlapping(length.to_ne_bytes().as_ptr(), cursor, 2);
            ptr::copy_nonoverlapping(field, cursor.add(2), usize::from(length));
        } else {
            ptr::copy_nonoverlapping(field, cursor, size as usize);
        }
    }
}

/// The value of property `prop` in `obj`'s object.
fn field_of(obj: &ReplicatedObject, prop: &NetProperty) -> *mut u8 {
    obj.object_ptr
        .cast::<u8>()
        .wrapping_add(prop.offset as usize)
}

/// `NetReplicationSystem *net_replication_create(NetAuthority authority,
/// u32 client_id)`.
#[unsafe(no_mangle)]
pub extern "C" fn net_replication_create(
    authority: c_int,
    client_id: u32,
) -> *mut NetReplicationSystem {
    // SAFETY: plain allocation; all-zero is a valid system.
    let net =
        unsafe { c::calloc(1, size_of::<NetReplicationSystem>()) }.cast::<NetReplicationSystem>();
    // SAFETY: null or a zeroed system.
    let Some(n) = (unsafe { net.as_mut() }) else {
        return net;
    };
    n.authority = authority;
    n.local_client_id = client_id;
    n.bytes_per_second_limit = 100_000;
    n.enable_delta_compression = true;
    clog!(
        INFO,
        c"Network replication created: authority=%d, clientID=%u",
        authority,
        client_id as c_uint
    );
    net
}

/// `void net_replication_destroy(NetReplicationSystem *net)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn net_replication_destroy(net: *mut NetReplicationSystem) {
    // SAFETY: null or a live system.
    let Some(n) = (unsafe { net.as_mut() }) else {
        return;
    };
    for obj in &n.objects[..(n.object_count as usize).min(NET_MAX_REPLICATED_OBJECTS)] {
        let count = (obj.property_count as usize).min(NET_MAX_PROPERTIES_PER_OBJECT);
        for p in &obj.properties[..count] {
            // SAFETY: null or from `calloc`.
            unsafe { c::free(p.last_value) };
        }
    }
    // SAFETY: from `calloc`.
    unsafe { c::free(net.cast()) };
}

/// `u32 net_register_object(NetReplicationSystem *net, void *object,
/// u32 owner_client_id)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn net_register_object(
    net: *mut NetReplicationSystem,
    object: *mut c_void,
    owner_client_id: u32,
) -> u32 {
    // SAFETY: null or a live system.
    let Some(n) = (unsafe { net.as_mut() })
        .filter(|n| (n.object_count as usize) < NET_MAX_REPLICATED_OBJECTS)
    else {
        clog!(ERROR, c"Cannot register object: limit reached");
        return 0;
    };
    let net_id = n.object_count;
    n.object_count += 1;
    let obj = &mut n.objects[net_id as usize];
    obj.net_id = net_id;
    obj.object_ptr = object;
    obj.owner_client_id = owner_client_id;
    obj.property_count = 0;
    obj.rpc_count = 0;
    obj.is_relevant = [true; NET_MAX_CLIENTS];
    obj.priority = [1.0; NET_MAX_CLIENTS];
    clog!(
        INFO,
        c"Registered replicated object: netID=%u, owner=%u",
        net_id as c_uint,
        owner_client_id as c_uint
    );
    net_id
}

/// `net_register_property`.
///
/// # Safety
/// `net` is null or live; `name` is null or a C string.
unsafe fn register_property(
    net: *mut NetReplicationSystem,
    net_id: u32,
    name: *const c_char,
    kind: c_int,
    offset: u32,
    capacity: u32,
    flags: c_int,
) {
    // SAFETY: the caller's contract.
    let Some(n) = (unsafe { net.as_mut() }) else {
        return;
    };
    if name.is_null() || net_id >= n.object_count || net_id as usize >= NET_MAX_REPLICATED_OBJECTS {
        return;
    }
    let obj = &mut n.objects[net_id as usize];
    if obj.property_count as usize >= NET_MAX_PROPERTIES_PER_OBJECT {
        clog!(ERROR, c"Cannot add property '%s': limit reached", name);
        return;
    }
    let p = &mut obj.properties[obj.property_count as usize];
    obj.property_count += 1;
    // strncpy(p->name, name, 63) then the terminator: zero-padded.
    p.name = [0; 64];
    for (i, slot) in p.name.iter_mut().take(63).enumerate() {
        // SAFETY: reads stop at the terminator.
        let ch = unsafe { *name.add(i) };
        if ch == 0 {
            break;
        }
        *slot = ch;
    }
    p.kind = kind;
    p.offset = offset;
    p.capacity = capacity;
    p.flags = flags;
    p.condition = None;
    p.dirty = true;
    let size = p.storage_size();
    p.last_value = if size > 0 {
        // SAFETY: plain allocation.
        unsafe { c::calloc(1, size as usize) }
    } else {
        ptr::null_mut()
    };
    clog!(
        INFO,
        c"Added replicated property '%s' to netID=%u",
        name,
        net_id as c_uint
    );
}

/// `name`, or the literal `"(null)"` the C code logs instead.
fn or_null(name: *const c_char) -> *const c_char {
    if name.is_null() {
        c"(null)".as_ptr()
    } else {
        name
    }
}

/// `void net_add_property(NetReplicationSystem *net, u32 net_id,
/// const char *name, NetPropertyType type, u32 offset, ReplicationFlags flags)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn net_add_property(
    net: *mut NetReplicationSystem,
    net_id: u32,
    name: *const c_char,
    kind: c_int,
    offset: u32,
    flags: c_int,
) {
    if kind == prop::STRING {
        clog!(
            ERROR,
            c"Cannot add property '%s' as NET_PROP_STRING: use net_add_string_property",
            or_null(name)
        );
        return;
    }
    // SAFETY: the caller's contract.
    unsafe { register_property(net, net_id, name, kind, offset, 0, flags) };
}

/// `void net_add_string_property(NetReplicationSystem *net, u32 net_id,
/// const char *name, u32 offset, u32 capacity, ReplicationFlags flags)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn net_add_string_property(
    net: *mut NetReplicationSystem,
    net_id: u32,
    name: *const c_char,
    offset: u32,
    capacity: u32,
    flags: c_int,
) {
    if capacity == 0 || capacity > NET_MAX_STRING_PROPERTY_BYTES {
        clog!(
            ERROR,
            c"Cannot add string property '%s': capacity %u is outside 1..%u",
            or_null(name),
            capacity as c_uint,
            NET_MAX_STRING_PROPERTY_BYTES as c_uint
        );
        return;
    }
    // SAFETY: the caller's contract.
    unsafe { register_property(net, net_id, name, prop::STRING, offset, capacity, flags) };
}

/// `void net_register_rpc(NetReplicationSystem *net, u32 net_id,
/// const char *rpc_name, void (*handler)(void *object, void *data))`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn net_register_rpc(
    net: *mut NetReplicationSystem,
    net_id: u32,
    rpc_name: *const c_char,
    handler: RpcHandler,
) {
    // SAFETY: null or a live system.
    let Some(n) = (unsafe { net.as_mut() }) else {
        return;
    };
    if rpc_name.is_null()
        || net_id >= n.object_count
        || net_id as usize >= NET_MAX_REPLICATED_OBJECTS
    {
        return;
    }
    let obj = &mut n.objects[net_id as usize];
    if obj.rpc_count as usize >= MAX_RPCS {
        clog!(ERROR, c"Cannot register RPC '%s': limit reached", rpc_name);
        return;
    }
    obj.rpc_handlers[obj.rpc_count as usize] = handler;
    obj.rpc_count += 1;
    clog!(
        INFO,
        c"Registered RPC '%s' for netID=%u",
        rpc_name,
        net_id as c_uint
    );
}

/// The object `net_id` when `net` is live and both ids are in range.
///
/// # Safety
/// `net` is null or live.
unsafe fn object_for_client<'a>(
    net: *mut NetReplicationSystem,
    net_id: u32,
    client_id: u32,
) -> Option<&'a mut ReplicatedObject> {
    // SAFETY: the caller's contract.
    let n = unsafe { net.as_mut() }?;
    if net_id >= n.object_count
        || net_id as usize >= NET_MAX_REPLICATED_OBJECTS
        || client_id as usize >= NET_MAX_CLIENTS
    {
        return None;
    }
    Some(&mut n.objects[net_id as usize])
}

/// `void net_update_relevancy(NetReplicationSystem *net, u32 net_id,
/// u32 client_id, bool relevant)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn net_update_relevancy(
    net: *mut NetReplicationSystem,
    net_id: u32,
    client_id: u32,
    relevant: bool,
) {
    // SAFETY: the caller's contract.
    let Some(obj) = (unsafe { object_for_client(net, net_id, client_id) }) else {
        return;
    };
    if relevant && !obj.is_relevant[client_id as usize] {
        let count = (obj.property_count as usize).min(NET_MAX_PROPERTIES_PER_OBJECT);
        for p in &mut obj.properties[..count] {
            p.dirty = true;
        }
    }
    obj.is_relevant[client_id as usize] = relevant;
}

/// `void net_set_priority(NetReplicationSystem *net, u32 net_id,
/// u32 client_id, f32 priority)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn net_set_priority(
    net: *mut NetReplicationSystem,
    net_id: u32,
    client_id: u32,
    priority: f32,
) {
    // SAFETY: the caller's contract.
    if let Some(obj) = unsafe { object_for_client(net, net_id, client_id) } {
        obj.priority[client_id as usize] = priority;
    }
}

/// `net_mark_client_missed`.
fn mark_client_missed(objects: &mut [ReplicatedObject], client: usize) {
    for obj in objects {
        if !obj.object_ptr.is_null() && obj.is_relevant[client] {
            obj.missed_mask |= obj.send_mask;
        }
    }
}

/// `void *(*get_packet_buffer)(u32 size)`.
pub type GetPacketBuffer = Option<unsafe extern "C" fn(u32) -> *mut c_void>;
/// `void (*send_packet)(u32 client_id, void *data, u32 size)`.
pub type SendPacket = Option<unsafe extern "C" fn(u32, *mut c_void, u32)>;

/// `void net_replicate_objects(NetReplicationSystem *net, f32 delta_time,
/// void *(*get_packet_buffer)(u32 size),
/// void (*send_packet)(u32 client_id, void *data, u32 size))`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn net_replicate_objects(
    net: *mut NetReplicationSystem,
    delta_time: f32,
    get_packet_buffer: GetPacketBuffer,
    send_packet: SendPacket,
) {
    // SAFETY: null or a live system.
    let Some(n) = (unsafe { net.as_mut() }) else {
        return;
    };
    if n.authority != NET_AUTHORITY_SERVER {
        return;
    }
    let (Some(get_packet_buffer), Some(send_packet)) = (get_packet_buffer, send_packet) else {
        return;
    };

    n.second_accumulator += delta_time;
    if n.second_accumulator >= 1.0 {
        n.bytes_sent_this_second = 0;
        n.second_accumulator = 0.0;
    }
    let count = (n.object_count as usize).min(NET_MAX_REPLICATED_OBJECTS);
    let delta = n.enable_delta_compression;

    // Phase 1: which properties differ from the shared baseline.
    for obj in &mut n.objects[..count] {
        obj.send_mask = 0;
        obj.missed_mask = 0;
        if obj.object_ptr.is_null() {
            continue;
        }
        let props = (obj.property_count as usize).min(NET_MAX_PROPERTIES_PER_OBJECT);
        for j in 0..props {
            let p = &obj.properties[j];
            let size = p.storage_size() as usize;
            if size == 0 {
                continue;
            }
            let mut send = true;
            if delta && !p.dirty && !p.last_value.is_null() {
                // SAFETY: the object holds the value; the baseline holds
                // `size` bytes.
                send = unsafe {
                    core::slice::from_raw_parts(field_of(obj, p), size)
                        != core::slice::from_raw_parts(p.last_value.cast::<u8>(), size)
                };
            }
            if send {
                obj.send_mask |= 1u64 << j;
            }
        }
    }

    // Phase 2: one packet per remote client.
    for client in 0..NET_MAX_CLIENTS as u32 {
        if client == n.local_client_id {
            continue;
        }
        // SAFETY: the caller's callback.
        let packet = unsafe { get_packet_buffer(PACKET_CAP) }.cast::<u8>();
        if packet.is_null() {
            mark_client_missed(&mut n.objects[..count], client as usize);
            continue;
        }
        let mut packet_size: u32 = 0;
        let mut complete = true;
        let mut write_ptr = packet;

        for obj in &n.objects[..count] {
            if !obj.is_relevant[client as usize] || obj.object_ptr.is_null() || obj.send_mask == 0 {
                continue;
            }
            if packet_size + ID_BYTES > PACKET_CAP {
                complete = false;
                break;
            }
            let header = write_ptr;
            // SAFETY: inside the 8192-byte buffer (checked above).
            let mut cursor = unsafe { write_ptr.add(ID_BYTES as usize) };
            let mut payload: u32 = 0;
            let props = (obj.property_count as usize).min(NET_MAX_PROPERTIES_PER_OBJECT);
            for j in 0..props {
                if obj.send_mask & (1u64 << j) == 0 {
                    continue;
                }
                let p = &obj.properties[j];
                let field = field_of(obj, p);
                // SAFETY: the object holds the value.
                let value_size = unsafe { p.payload_size(field) };
                if packet_size + ID_BYTES + payload + 1 + value_size > PACKET_CAP {
                    complete = false;
                    break;
                }
                // SAFETY: the bytes fit in the buffer (checked above).
                unsafe {
                    *cursor = j as u8;
                    cursor = cursor.add(1);
                    write_payload(cursor, p, field);
                    cursor = cursor.add(value_size as usize);
                }
                payload += 1 + value_size;
            }
            if payload == 0 {
                continue;
            }
            // SAFETY: the 4 header bytes reserved above.
            unsafe { ptr::copy_nonoverlapping(obj.net_id.to_ne_bytes().as_ptr(), header, 4) };
            write_ptr = cursor;
            packet_size += ID_BYTES + payload;
        }

        if packet_size > 0
            && n.bytes_sent_this_second.wrapping_add(packet_size) <= n.bytes_per_second_limit
        {
            // SAFETY: the caller's callback.
            unsafe { send_packet(client, packet.cast(), packet_size) };
            n.bytes_sent_this_second = n.bytes_sent_this_second.wrapping_add(packet_size);
        } else if packet_size > 0 {
            complete = false;
        }
        if !complete {
            mark_client_missed(&mut n.objects[..count], client as usize);
        }
    }

    // Phase 3: advance the baseline where every relevant client was sent.
    for obj in &mut n.objects[..count] {
        if obj.object_ptr.is_null() {
            continue;
        }
        let props = (obj.property_count as usize).min(NET_MAX_PROPERTIES_PER_OBJECT);
        for j in 0..props {
            let bit = 1u64 << j;
            if obj.send_mask & bit == 0 || obj.missed_mask & bit != 0 {
                continue;
            }
            let field = field_of(obj, &obj.properties[j]);
            let p = &mut obj.properties[j];
            let size = p.storage_size() as usize;
            if !p.last_value.is_null() && size > 0 {
                // SAFETY: the object holds the value; the baseline holds
                // `size` bytes.
                unsafe { ptr::copy_nonoverlapping(field, p.last_value.cast::<u8>(), size) };
            }
            p.dirty = false;
        }
    }
}

#[cfg(test)]
mod tests;
