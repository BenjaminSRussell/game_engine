//! Port of `src/engine/network/network_replication.c`: per-client delta
//! snapshots, entity ownership and distance relevancy.
//!
//! The server keeps up to 1024 entities. Every replication tick it sends
//! each connected client one snapshot of the relevant entities whose version
//! that client has not acknowledged yet. A client applies snapshots
//! (newest sequence wins per entity) and acknowledges them.
//!
//! Wire format, as in C (the network manager adds the transport
//! `PacketHeader`, 16 bytes; received buffers include it):
//! - a snapshot body is `flags u8 | sequence u16 BE | timestamp u32 BE`, then
//!   records of `id u32 BE | owner u32 BE | version u32 BE | position
//!   3 x f32 (native byte order, a raw memcpy in C) | field mask u32 BE |
//!   data size u16 BE | data`;
//! - an entity destroy is the id as `u32 BE`; an ack is the sequence as
//!   `u16 BE`.
//!
//! Behaviour kept from the C code:
//! - A client's known versions advance only when the snapshot that carried
//!   them is acknowledged. A later snapshot overwrites the in-flight record,
//!   so acknowledging the earlier sequence then does nothing.
//! - Version counters wrap, as `uint32_t` does.
//! - `process_ack` and the server tick give an unknown client id a tracking
//!   slot (the first free of 64); clients missing from a tick lose theirs.
//! - The client "view position" is the first entity it owns, else the
//!   origin; a NaN distance is never relevant.
//! - Removal moves the last entity (and every client's per-slot versions)
//!   into the freed slot.
//!
//! One difference: if `network_server_get_clients` reports more than 64
//! clients, C reads past its 64-entry array (undefined behaviour); this port
//! uses the first 64.
//!
//! The state sits behind a mutex. The network-manager callbacks run with it
//! held, so they must not call back into this module (C had no lock; such a
//! call would have seen half-updated state).

use crate::c::{self, clog};
use core::ffi::{c_int, c_uint, c_void};
use std::sync::{Mutex, MutexGuard, PoisonError};

/// `MAX_REPLICATED_ENTITIES`.
const MAX_REPLICATED_ENTITIES: usize = 1024;
/// `MAX_REPLICATION_FIELDS`.
const MAX_REPLICATION_FIELDS: usize = 64;
/// `DEFAULT_RELEVANCY_DISTANCE`.
const DEFAULT_RELEVANCY_DISTANCE: f32 = 1000.0;
/// `MAX_CLIENT_TRACKING`.
const MAX_CLIENT_TRACKING: usize = 64;
/// `MAX_CLIENTS` (`network/network_manager.h`).
const MAX_CLIENTS: usize = 64;
/// `SNAPSHOT_BODY_PREFIX`: flags, sequence, timestamp.
const SNAPSHOT_BODY_PREFIX: u32 = 7;
/// `MAX_PACKET_SIZE` (`network/packet.h`).
const MAX_PACKET_SIZE: u32 = 1400;
/// `sizeof(PacketHeader)` (`network/network_types.h`): 14 bytes of fields,
/// padded to 16.
const PACKET_HEADER_SIZE: u32 = 16;
/// The fixed part of an entity record.
const RECORD_HEADER: u32 = 30;
/// Records one snapshot may carry (`ReplicatedEntity decoded[64]` in C).
const MAX_DECODED: usize = 64;
/// `PACKET_TYPE_ENTITY_DESTROY`.
const PACKET_TYPE_ENTITY_DESTROY: c_int = 7;
/// `PACKET_TYPE_SNAPSHOT`.
const PACKET_TYPE_SNAPSHOT: c_int = 18;
/// `PACKET_TYPE_SNAPSHOT_ACK`.
const PACKET_TYPE_SNAPSHOT_ACK: c_int = 22;

/// `ReplicatedEntity`.
#[derive(Clone, Copy)]
struct Entity {
    entity_id: u32,
    field_mask: u32,
    data_size: u16,
    field_data: [u8; MAX_REPLICATION_FIELDS],
    changed: bool,
    always_replicate: bool,
    owner_id: u32,
    version: u32,
    position: [f32; 3],
}

impl Entity {
    /// A `memset` to zero.
    const ZERO: Self = Self {
        entity_id: 0,
        field_mask: 0,
        data_size: 0,
        field_data: [0; MAX_REPLICATION_FIELDS],
        changed: false,
        always_replicate: false,
        owner_id: 0,
        version: 0,
        position: [0.0; 3],
    };
}

/// `ClientEntityState`.
#[derive(Clone, Copy)]
struct ClientEntityState {
    entity_id: u32,
    last_sequence: u32,
    last_timestamp: u32,
    last_state: Entity,
    is_new: bool,
}

/// `ReplicationClient`; the arrays are indexed by server entity slot.
struct Client {
    client_id: u32,
    active: bool,
    last_sent_sequence: u16,
    last_acked_sequence: u16,
    known_versions: Vec<u32>,
    inflight_versions: Vec<u32>,
    inflight_sequences: Vec<u16>,
}

impl Client {
    fn new() -> Self {
        Self {
            client_id: 0,
            active: false,
            last_sent_sequence: 0,
            last_acked_sequence: 0,
            known_versions: vec![0; MAX_REPLICATED_ENTITIES],
            inflight_versions: vec![0; MAX_REPLICATED_ENTITIES],
            inflight_sequences: vec![0; MAX_REPLICATED_ENTITIES],
        }
    }

    /// `memset(client, 0, sizeof *client)`.
    fn reset(&mut self) {
        self.client_id = 0;
        self.active = false;
        self.last_sent_sequence = 0;
        self.last_acked_sequence = 0;
        self.known_versions.fill(0);
        self.inflight_versions.fill(0);
        self.inflight_sequences.fill(0);
    }
}

/// `NetworkReplication`. The C arrays and counts are `Vec`s whose length is
/// the count.
struct Replication {
    is_server: bool,
    replication_rate: u32,
    compression_enabled: bool,
    replication_timer: f32,
    last_sequence_number: u32,
    server_entities: Vec<Entity>,
    clients: Vec<Client>,
    client_states: Vec<ClientEntityState>,
    relevancy_distance: f32,
}

impl Replication {
    /// The zeroed `static NetworkReplication g_replication = {0}`.
    fn zeroed() -> Self {
        Self {
            is_server: false,
            replication_rate: 0,
            compression_enabled: false,
            replication_timer: 0.0,
            last_sequence_number: 0,
            server_entities: Vec::with_capacity(MAX_REPLICATED_ENTITIES),
            clients: (0..MAX_CLIENT_TRACKING).map(|_| Client::new()).collect(),
            client_states: Vec::with_capacity(MAX_REPLICATED_ENTITIES),
            relevancy_distance: 0.0,
        }
    }

    /// `get_replication_client`: the active slot for `client_id`, else the
    /// first free slot, cleared and claimed.
    fn client_slot(&mut self, client_id: u32) -> Option<usize> {
        if let Some(i) = self
            .clients
            .iter()
            .position(|c| c.active && c.client_id == client_id)
        {
            return Some(i);
        }
        let i = self.clients.iter().position(|c| !c.active)?;
        let client = &mut self.clients[i];
        client.reset();
        client.active = true;
        client.client_id = client_id;
        Some(i)
    }

    /// `clear_client_slot`.
    fn clear_client_slot(&mut self, index: usize) {
        for client in &mut self.clients {
            client.known_versions[index] = 0;
            client.inflight_versions[index] = 0;
            client.inflight_sequences[index] = 0;
        }
    }

    /// `move_client_slot`.
    fn move_client_slot(&mut self, dst: usize, src: usize) {
        for client in &mut self.clients {
            client.known_versions[dst] = client.known_versions[src];
            client.inflight_versions[dst] = client.inflight_versions[src];
            client.inflight_sequences[dst] = client.inflight_sequences[src];
        }
        self.clear_client_slot(src);
    }

    /// `client_view_position`.
    fn client_view_position(&self, client_id: u32) -> [f32; 3] {
        if client_id == 0 {
            return [0.0; 3];
        }
        self.server_entities
            .iter()
            .find(|e| e.owner_id == client_id)
            .map_or([0.0; 3], |e| e.position)
    }

    /// `entity_is_relevant`.
    fn is_relevant(&self, entity: &Entity, client_pos: &[f32; 3]) -> bool {
        if entity.always_replicate {
            return true;
        }
        let limit = self.relevancy_distance;
        dist_sq(&entity.position, client_pos) <= limit * limit
    }

    /// `network_replication_server_update`.
    fn server_update(&mut self) {
        if !self.is_server {
            return;
        }
        let mut client_ids = [0u32; MAX_CLIENTS];
        // SAFETY: room for `MAX_CLIENTS` ids.
        let client_count =
            unsafe { c::network_server_get_clients(client_ids.as_mut_ptr(), MAX_CLIENTS) };
        if client_count <= 0 {
            for client in &mut self.clients {
                client.active = false;
            }
            return;
        }
        // C reads past its array above 64; use what fits.
        let client_count = (client_count as usize).min(MAX_CLIENTS);

        self.last_sequence_number = self.last_sequence_number.wrapping_add(1);
        let sequence = self.last_sequence_number as u16;
        let timestamp = c::time_now();
        let mut payload = [0u8; (MAX_PACKET_SIZE - PACKET_HEADER_SIZE) as usize];
        let mut used = [false; MAX_CLIENT_TRACKING];

        for &client_id in &client_ids[..client_count] {
            let Some(slot) = self.client_slot(client_id) else {
                continue;
            };
            used[slot] = true;
            let client_pos = self.client_view_position(client_id);
            let mut w = Writer::new(&mut payload);
            // Seven bytes always fit in 1384.
            w.u8(u8::from(self.compression_enabled));
            w.u16(sequence);
            w.u32(timestamp);

            let mut any = false;
            for i in 0..self.server_entities.len() {
                let entity = self.server_entities[i];
                if !self.is_relevant(&entity, &client_pos) {
                    continue;
                }
                if entity.version <= self.clients[slot].known_versions[i] {
                    continue;
                }
                if !w.entity_record(&entity) {
                    break;
                }
                self.clients[slot].inflight_versions[i] = entity.version;
                self.clients[slot].inflight_sequences[i] = sequence;
                any = true;
            }
            if !any {
                continue;
            }

            self.clients[slot].last_sent_sequence = sequence;
            let size = w.off;
            // SAFETY: `size` bytes of `payload`.
            unsafe {
                c::network_server_send_to_client(
                    client_id,
                    PACKET_TYPE_SNAPSHOT,
                    payload.as_ptr().cast(),
                    size as usize,
                );
            }
            clog!(
                DEBUG,
                c"Sent snapshot %u to client %u (%u bytes)",
                c_uint::from(sequence),
                client_id,
                size
            );
        }

        for (client, used) in self.clients.iter_mut().zip(used) {
            if !used {
                client.active = false;
            }
        }
    }

    /// `apply_replicated_entity`.
    fn apply(&mut self, entity: &Entity, sequence: u16, timestamp: u32) {
        let index = match self
            .client_states
            .iter()
            .position(|s| s.entity_id == entity.entity_id)
        {
            Some(i) => i,
            None => {
                if self.client_states.len() >= MAX_REPLICATED_ENTITIES {
                    clog!(
                        WARN,
                        c"Client state array full, cannot create state for entity %u",
                        entity.entity_id
                    );
                    return;
                }
                self.client_states.push(ClientEntityState {
                    entity_id: entity.entity_id,
                    last_sequence: 0,
                    last_timestamp: 0,
                    last_state: Entity::ZERO,
                    is_new: true,
                });
                self.client_states.len() - 1
            }
        };
        let state = &mut self.client_states[index];
        let newer = state.is_new || sequence_is_newer(sequence, state.last_sequence as u16);
        if !newer {
            return;
        }
        state.is_new = false;
        state.last_sequence = u32::from(sequence);
        state.last_timestamp = timestamp;
        state.last_state = *entity;
        clog!(
            DEBUG,
            c"Entity %u updated (ver: %u, owner: %u)",
            entity.entity_id,
            entity.version,
            entity.owner_id
        );
    }

    /// The server entity with `entity_id`.
    fn server_entity(&mut self, entity_id: u32) -> Option<&mut Entity> {
        self.server_entities
            .iter_mut()
            .find(|e| e.entity_id == entity_id)
    }
}

static STATE: Mutex<Option<Replication>> = Mutex::new(None);

/// The state, made zeroed on first use.
fn with<R>(f: impl FnOnce(&mut Replication) -> R) -> R {
    let mut guard: MutexGuard<'_, Option<Replication>> =
        STATE.lock().unwrap_or_else(PoisonError::into_inner);
    f(guard.get_or_insert_with(Replication::zeroed))
}

/// `sequence_is_newer`.
fn sequence_is_newer(incoming: u16, prev: u16) -> bool {
    incoming != prev && incoming.wrapping_sub(prev) < 32768
}

/// `dist_sq`, in the C order.
fn dist_sq(a: &[f32; 3], b: &[f32; 3]) -> f32 {
    let dx = a[0] - b[0];
    let dy = a[1] - b[1];
    let dz = a[2] - b[2];
    dx * dx + dy * dy + dz * dz
}

fn read_u32_be(p: &[u8]) -> u32 {
    u32::from_be_bytes([p[0], p[1], p[2], p[3]])
}

fn read_u16_be(p: &[u8]) -> u16 {
    u16::from_be_bytes([p[0], p[1]])
}

/// The C `write_*` helpers over one buffer and offset.
struct Writer<'a> {
    buf: &'a mut [u8],
    off: u32,
}

impl<'a> Writer<'a> {
    fn new(buf: &'a mut [u8]) -> Self {
        Self { buf, off: 0 }
    }

    fn bytes(&mut self, src: &[u8]) -> bool {
        let n = src.len() as u32;
        if self.off + n > self.buf.len() as u32 {
            return false;
        }
        let at = self.off as usize;
        self.buf[at..at + src.len()].copy_from_slice(src);
        self.off += n;
        true
    }

    fn u8(&mut self, v: u8) -> bool {
        self.bytes(&[v])
    }

    fn u16(&mut self, v: u16) -> bool {
        self.bytes(&v.to_be_bytes())
    }

    fn u32(&mut self, v: u32) -> bool {
        self.bytes(&v.to_be_bytes())
    }

    /// `write_entity_record`: all of it, or nothing (the offset is restored).
    fn entity_record(&mut self, e: &Entity) -> bool {
        let start = self.off;
        let data_size = e.data_size.min(MAX_REPLICATION_FIELDS as u16);
        let mut position = [0u8; 12];
        for (out, p) in position.chunks_exact_mut(4).zip(e.position) {
            out.copy_from_slice(&p.to_ne_bytes());
        }
        let ok = self.u32(e.entity_id)
            && self.u32(e.owner_id)
            && self.u32(e.version)
            && self.bytes(&position)
            && self.u32(e.field_mask)
            && self.u16(data_size)
            && (data_size == 0 || self.bytes(&e.field_data[..usize::from(data_size)]));
        if !ok {
            self.off = start;
        }
        ok
    }
}

/// `decode_entity_record`: the entity and the bytes it used.
fn decode_entity_record(data: &[u8]) -> Option<(Entity, u32)> {
    if data.len() < RECORD_HEADER as usize {
        return None;
    }
    let mut e = Entity::ZERO;
    e.entity_id = read_u32_be(data);
    e.owner_id = read_u32_be(&data[4..]);
    e.version = read_u32_be(&data[8..]);
    for (k, p) in e.position.iter_mut().enumerate() {
        let at = 12 + 4 * k;
        *p = f32::from_ne_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]]);
    }
    e.field_mask = read_u32_be(&data[24..]);
    let data_size = read_u16_be(&data[28..]);
    if usize::from(data_size) > MAX_REPLICATION_FIELDS {
        return None;
    }
    let end = RECORD_HEADER as usize + usize::from(data_size);
    if data.len() < end {
        return None;
    }
    e.data_size = data_size;
    e.field_data[..usize::from(data_size)].copy_from_slice(&data[RECORD_HEADER as usize..end]);
    Some((e, end as u32))
}

/// `"yes"` / `"no"` for the `%s` log arguments.
fn yes_no(b: bool) -> *const core::ffi::c_char {
    if b { c"yes".as_ptr() } else { c"no".as_ptr() }
}

/// `bool network_replication_init(bool is_server, uint32_t replication_rate,
/// bool enable_compression)`.
#[unsafe(no_mangle)]
pub extern "C" fn network_replication_init(
    is_server: bool,
    replication_rate: u32,
    enable_compression: bool,
) -> bool {
    with(|r| {
        *r = Replication::zeroed();
        r.is_server = is_server;
        r.replication_rate = replication_rate;
        r.compression_enabled = enable_compression;
        r.relevancy_distance = DEFAULT_RELEVANCY_DISTANCE;
    });
    clog!(
        INFO,
        c"Network replication initialized (server: %s, rate: %u, compression: %s)",
        yes_no(is_server),
        replication_rate,
        yes_no(enable_compression)
    );
    true
}

/// `void network_replication_shutdown(void)`.
#[unsafe(no_mangle)]
pub extern "C" fn network_replication_shutdown() {
    with(|r| *r = Replication::zeroed());
    clog!(INFO, c"Network replication shutdown");
}

/// `void network_replication_server_update(void)`. Not in the header, but
/// exported by the C file.
#[unsafe(no_mangle)]
pub extern "C" fn network_replication_server_update() {
    with(Replication::server_update);
}

/// `void network_replication_client_update(void)`: does nothing, as in C.
#[unsafe(no_mangle)]
pub extern "C" fn network_replication_client_update() {}

/// `void network_replication_update(float delta_time)`.
#[unsafe(no_mangle)]
pub extern "C" fn network_replication_update(delta_time: f32) {
    with(|r| {
        if r.replication_rate == 0 {
            return;
        }
        r.replication_timer += delta_time;
        let interval = 1.0f32 / r.replication_rate as f32;
        if r.replication_timer >= interval {
            if r.is_server {
                r.server_update();
            }
            r.replication_timer = 0.0;
        }
    });
}

/// `void network_replication_set_relevancy_distance(float distance)`.
#[unsafe(no_mangle)]
pub extern "C" fn network_replication_set_relevancy_distance(distance: f32) {
    with(|r| r.relevancy_distance = distance);
}

/// `void network_replication_set_entity_position(uint32_t entity_id,
/// float x, float y, float z)`.
#[unsafe(no_mangle)]
pub extern "C" fn network_replication_set_entity_position(entity_id: u32, x: f32, y: f32, z: f32) {
    with(|r| {
        if !r.is_server {
            return;
        }
        let Some(e) = r.server_entity(entity_id) else {
            return;
        };
        if e.position[0] == x && e.position[1] == y && e.position[2] == z {
            return;
        }
        e.position = [x, y, z];
        e.changed = true;
        e.version = e.version.wrapping_add(1);
    });
}

/// `void network_replication_set_owner(uint32_t entity_id, uint32_t client_id)`.
#[unsafe(no_mangle)]
pub extern "C" fn network_replication_set_owner(entity_id: u32, client_id: u32) {
    with(|r| {
        if !r.is_server {
            return;
        }
        let Some(e) = r.server_entity(entity_id) else {
            return;
        };
        if e.owner_id == client_id {
            return;
        }
        e.owner_id = client_id;
        e.changed = true;
        e.version = e.version.wrapping_add(1);
    });
}

/// `uint32_t network_replication_get_owner(uint32_t entity_id)`.
#[unsafe(no_mangle)]
pub extern "C" fn network_replication_get_owner(entity_id: u32) -> u32 {
    with(|r| {
        if r.is_server {
            r.server_entity(entity_id).map_or(0, |e| e.owner_id)
        } else {
            r.client_states
                .iter()
                .find(|s| s.entity_id == entity_id)
                .map_or(0, |s| s.last_state.owner_id)
        }
    })
}

/// `void network_replication_process_ack(uint32_t client_id, uint16_t sequence)`.
#[unsafe(no_mangle)]
pub extern "C" fn network_replication_process_ack(client_id: u32, sequence: u16) {
    with(|r| {
        if !r.is_server {
            return;
        }
        let Some(slot) = r.client_slot(client_id) else {
            return;
        };
        let client = &mut r.clients[slot];
        client.last_acked_sequence = sequence;
        for i in 0..MAX_REPLICATED_ENTITIES {
            if client.inflight_sequences[i] != sequence {
                continue;
            }
            if client.inflight_versions[i] > client.known_versions[i] {
                client.known_versions[i] = client.inflight_versions[i];
            }
        }
    });
}

/// `bool network_replication_process_snapshot(const uint8_t *packet_data,
/// uint32_t packet_size)`.
///
/// # Safety
/// `packet_data` is null or points to `packet_size` readable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn network_replication_process_snapshot(
    packet_data: *const u8,
    packet_size: u32,
) -> bool {
    if packet_data.is_null() || packet_size < PACKET_HEADER_SIZE + SNAPSHOT_BODY_PREFIX {
        clog!(ERROR, c"Invalid snapshot packet data");
        return false;
    }
    // SAFETY: the caller's contract.
    let data = unsafe { core::slice::from_raw_parts(packet_data, packet_size as usize) };
    // `PacketHeader.type` is the byte after the 32-bit packet id.
    if c_int::from(data[4]) != PACKET_TYPE_SNAPSHOT {
        clog!(ERROR, c"Packet is not a snapshot packet");
        return false;
    }
    let body = &data[PACKET_HEADER_SIZE as usize..];
    let flags = body[0];
    let sequence = read_u16_be(&body[1..]);
    let timestamp = read_u32_be(&body[3..]);
    let mut off = SNAPSHOT_BODY_PREFIX as usize;
    let mut decoded = Vec::with_capacity(MAX_DECODED);
    while off < body.len() {
        let record = if decoded.len() >= MAX_DECODED {
            None
        } else {
            decode_entity_record(&body[off..])
        };
        let Some((entity, consumed)) = record else {
            clog!(
                ERROR,
                c"Failed to decode snapshot %u",
                c_uint::from(sequence)
            );
            return false;
        };
        off += consumed as usize;
        decoded.push(entity);
    }

    let is_server = with(|r| {
        for entity in &decoded {
            r.apply(entity, sequence, timestamp);
        }
        r.is_server
    });
    if !is_server {
        let ack = sequence.to_be_bytes();
        // SAFETY: two bytes.
        unsafe {
            c::network_client_send(PACKET_TYPE_SNAPSHOT_ACK, ack.as_ptr().cast::<c_void>(), 2);
        }
    }
    clog!(
        DEBUG,
        c"Processed snapshot %u with %u entities (flags 0x%02X)",
        c_uint::from(sequence),
        decoded.len() as c_uint,
        c_uint::from(flags)
    );
    true
}

/// `bool network_replication_process_destroy(const uint8_t *packet_data,
/// uint32_t packet_size)`.
///
/// # Safety
/// `packet_data` is null or points to `packet_size` readable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn network_replication_process_destroy(
    packet_data: *const u8,
    packet_size: u32,
) -> bool {
    if packet_data.is_null() || packet_size < PACKET_HEADER_SIZE + 4 {
        return false;
    }
    // SAFETY: the caller's contract.
    let data = unsafe { core::slice::from_raw_parts(packet_data, packet_size as usize) };
    let entity_id = read_u32_be(&data[PACKET_HEADER_SIZE as usize..]);
    let removed = with(|r| {
        let i = r
            .client_states
            .iter()
            .position(|s| s.entity_id == entity_id)?;
        r.client_states.swap_remove(i);
        Some(())
    });
    if removed.is_none() {
        return false;
    }
    clog!(DEBUG, c"Processed destroy for entity %u", entity_id);
    true
}

/// `uint32_t network_replication_add_entity(uint32_t entity_id,
/// bool always_replicate)`: the new entity count, or 0.
#[unsafe(no_mangle)]
pub extern "C" fn network_replication_add_entity(entity_id: u32, always_replicate: bool) -> u32 {
    let count = with(|r| {
        if !r.is_server || r.server_entities.len() >= MAX_REPLICATED_ENTITIES {
            return None;
        }
        r.server_entities.push(Entity {
            entity_id,
            always_replicate,
            changed: true,
            version: 1,
            ..Entity::ZERO
        });
        Some(r.server_entities.len() as u32)
    });
    let Some(count) = count else {
        return 0;
    };
    clog!(
        DEBUG,
        c"Added entity %u to replication (always_replicate: %s)",
        entity_id,
        yes_no(always_replicate)
    );
    count
}

/// `void network_replication_remove_entity(uint32_t entity_id)`.
#[unsafe(no_mangle)]
pub extern "C" fn network_replication_remove_entity(entity_id: u32) {
    if !with(|r| r.is_server) {
        return;
    }
    // network_replication_notify_destroy.
    let data = entity_id.to_be_bytes();
    // SAFETY: four bytes.
    unsafe {
        c::network_server_broadcast(PACKET_TYPE_ENTITY_DESTROY, data.as_ptr().cast(), 4);
    }
    clog!(DEBUG, c"Broadcasted destroy for entity %u", entity_id);

    let removed = with(|r| {
        let i = r
            .server_entities
            .iter()
            .position(|e| e.entity_id == entity_id)?;
        let last = r.server_entities.len() - 1;
        r.server_entities.swap_remove(i);
        if i < last {
            r.move_client_slot(i, last);
        } else {
            r.clear_client_slot(i);
        }
        Some(())
    });
    if removed.is_some() {
        clog!(DEBUG, c"Removed entity %u from replication", entity_id);
    }
}

/// `void network_replication_update_entity(uint32_t entity_id,
/// uint32_t field_mask, const void *field_data, uint16_t data_size)`.
///
/// # Safety
/// `field_data` is null or points to `data_size` readable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn network_replication_update_entity(
    entity_id: u32,
    field_mask: u32,
    field_data: *const c_void,
    data_size: u16,
) {
    // None: not the server; Some(false): no such entity.
    let found = with(|r| {
        if !r.is_server {
            return None;
        }
        let Some(e) = r.server_entity(entity_id) else {
            return Some(false);
        };
        e.field_mask |= field_mask;
        if !field_data.is_null()
            && data_size > 0
            && usize::from(data_size) <= MAX_REPLICATION_FIELDS
        {
            let n = usize::from(data_size);
            // SAFETY: the caller's contract; at most 64 bytes.
            let src = unsafe { core::slice::from_raw_parts(field_data.cast::<u8>(), n) };
            e.field_data[..n].copy_from_slice(src);
            e.data_size = data_size;
        }
        e.changed = true;
        e.version = e.version.wrapping_add(1);
        Some(true)
    });
    match found {
        None => {}
        Some(true) => clog!(
            DEBUG,
            c"Updated entity %u (mask: 0x%08X, size: %u)",
            entity_id,
            field_mask,
            c_uint::from(data_size)
        ),
        Some(false) => clog!(
            WARN,
            c"Entity %u not found for replication update",
            entity_id
        ),
    }
}

/// `void network_replication_set_replication_rate(uint32_t rate)`.
#[unsafe(no_mangle)]
pub extern "C" fn network_replication_set_replication_rate(rate: u32) {
    with(|r| r.replication_rate = rate);
    clog!(INFO, c"Set replication rate to %u Hz", rate);
}

/// `void network_replication_set_compression_enabled(bool enabled)`.
#[unsafe(no_mangle)]
pub extern "C" fn network_replication_set_compression_enabled(enabled: bool) {
    with(|r| r.compression_enabled = enabled);
    clog!(
        INFO,
        c"Set replication compression %s",
        if enabled {
            c"enabled".as_ptr()
        } else {
            c"disabled".as_ptr()
        }
    );
}

/// `uint32_t network_replication_get_entity_count(void)`.
#[unsafe(no_mangle)]
pub extern "C" fn network_replication_get_entity_count() -> u32 {
    with(|r| {
        if r.is_server {
            r.server_entities.len() as u32
        } else {
            r.client_states.len() as u32
        }
    })
}

/// `bool network_replication_is_server(void)`.
#[unsafe(no_mangle)]
pub extern "C" fn network_replication_is_server() -> bool {
    with(|r| r.is_server)
}

/// `uint32_t network_replication_get_last_sequence_number(void)`.
#[unsafe(no_mangle)]
pub extern "C" fn network_replication_get_last_sequence_number() -> u32 {
    with(|r| r.last_sequence_number)
}

/// `void network_replication_clear_all_entities(void)`.
#[unsafe(no_mangle)]
pub extern "C" fn network_replication_clear_all_entities() {
    with(|r| {
        if r.is_server {
            r.server_entities.clear();
            for i in 0..MAX_REPLICATED_ENTITIES {
                r.clear_client_slot(i);
            }
        } else {
            r.client_states.clear();
        }
    });
    clog!(INFO, c"Cleared all replicated entities");
}

/// `void network_replication_get_statistics(uint32_t *out_server_entities,
/// uint32_t *out_client_states, uint32_t *out_last_sequence,
/// bool *out_compression_enabled)`.
///
/// # Safety
/// Each pointer is null or writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn network_replication_get_statistics(
    out_server_entities: *mut u32,
    out_client_states: *mut u32,
    out_last_sequence: *mut u32,
    out_compression_enabled: *mut bool,
) {
    let (entities, states, sequence, compression) = with(|r| {
        (
            r.server_entities.len() as u32,
            r.client_states.len() as u32,
            r.last_sequence_number,
            r.compression_enabled,
        )
    });
    // SAFETY: the caller's contract.
    unsafe {
        if !out_server_entities.is_null() {
            *out_server_entities = entities;
        }
        if !out_client_states.is_null() {
            *out_client_states = states;
        }
        if !out_last_sequence.is_null() {
            *out_last_sequence = sequence;
        }
        if !out_compression_enabled.is_null() {
            *out_compression_enabled = compression;
        }
    }
}

#[cfg(test)]
mod tests;
