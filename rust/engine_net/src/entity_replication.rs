//! Port of `src/engine/network/replication/entity_replication.c`: replicated
//! entity slots with a priority queue, relevancy culling and a simple update
//! packet format.
//!
//! `ReplicationSystem` is opaque to C (`entity_replication.h` only declares
//! it), so it is a Rust-owned value behind the pointer.
//!
//! Packet format (native byte order): `u32` active entity count, then per
//! awake entity 3 bytes of id, 1 flag byte (0), `u32` data size and the
//! data.
//!
//! Kept from C on purpose: entity positions are never set (all at the
//! origin), so the distance tie-break in the queue sort never fires;
//! `set_entity_dormant(false)` on an awake entity queues it twice;
//! `replication_get_stats` leaves `avg_time_ms` untouched.
//! One change: sorting an empty queue is a no-op. In C it underflows
//! `queue_size - 1` and reads past the queue (undefined behaviour); that
//! happens when the priority of a dormant entity is set while no entity is
//! queued.

#![allow(
    clippy::missing_safety_doc,
    reason = "each export has the contract of the C function of the same name"
)]

use core::ptr;
use core::sync::atomic::{AtomicPtr, Ordering};

const MAX_ENTITIES: u32 = 4096;
const RELEVANCY_DISTANCE: f32 = 100.0;
const DATA_CAPACITY: u32 = 256;

#[derive(Clone, Copy)]
struct ReplicatedEntity {
    id: u32,
    component_mask: u32,
    owner_client_id: u32,
    priority: u8,
    dormant: bool,
    active: bool,
    data: [u8; DATA_CAPACITY as usize],
    data_size: u32,
    last_update_sequence: u32,
    position: [f32; 3],
    last_replication_time: f32,
}

impl ReplicatedEntity {
    const ZERO: Self = Self {
        id: 0,
        component_mask: 0,
        owner_client_id: 0,
        priority: 0,
        dormant: false,
        active: false,
        data: [0; DATA_CAPACITY as usize],
        data_size: 0,
        last_update_sequence: 0,
        position: [0.0; 3],
        last_replication_time: 0.0,
    };
}

/// `ReplicationSystem` (opaque in C).
pub struct ReplicationSystem {
    entities: Vec<ReplicatedEntity>,
    max_entities: u32,
    active_count: u32,
    bytes_sent: u32,
    packets_sent: u32,
    entities_replicated: u32,
    relevancy_distance: f32,
    reference_position: [f32; 3],
    priority_queue: Vec<u32>,
    queue_size: u32,
}

/// `g_replication_system`: the most recently created system.
static GLOBAL: AtomicPtr<ReplicationSystem> = AtomicPtr::new(ptr::null_mut());

/// Reads x, y, z of a C `Vec3` (a 16-byte union whose first three floats
/// are x, y, z).
unsafe fn read_vec3(v: *const f32) -> [f32; 3] {
    // SAFETY: caller passes a live Vec3.
    unsafe { [*v, *v.add(1), *v.add(2)] }
}

fn distance(a: &[f32; 3], b: &[f32; 3]) -> f32 {
    let dx = a[0] - b[0];
    let dy = a[1] - b[1];
    let dz = a[2] - b[2];
    (dx * dx + dy * dy + dz * dz).sqrt()
}

fn is_relevant(e: &ReplicatedEntity, reference: Option<&[f32; 3]>, max_distance: f32) -> bool {
    if !e.active || e.dormant {
        return false;
    }
    match reference {
        Some(r) if max_distance > 0.0 => distance(&e.position, r) <= max_distance,
        _ => true,
    }
}

impl ReplicationSystem {
    /// Bubble sort, higher `priority` value first, then nearer first.
    fn sort_queue(&mut self) {
        let n = self.queue_size as usize;
        if n == 0 {
            return;
        }
        for i in 0..n - 1 {
            for j in 0..n - i - 1 {
                let (a, b) = (self.priority_queue[j], self.priority_queue[j + 1]);
                let (ea, eb) = (&self.entities[a as usize], &self.entities[b as usize]);
                let swap = if ea.priority < eb.priority {
                    true
                } else if ea.priority == eb.priority {
                    distance(&ea.position, &self.reference_position)
                        > distance(&eb.position, &self.reference_position)
                } else {
                    false
                };
                if swap {
                    self.priority_queue[j] = b;
                    self.priority_queue[j + 1] = a;
                }
            }
        }
    }

    fn dequeue(&mut self, index: u32) {
        let n = self.queue_size as usize;
        if let Some(pos) = self.priority_queue[..n].iter().position(|&q| q == index) {
            self.priority_queue.copy_within(pos + 1..n, pos);
            self.queue_size -= 1;
        }
    }

    fn enqueue(&mut self, index: u32) {
        if self.queue_size < self.max_entities {
            self.priority_queue[self.queue_size as usize] = index;
            self.queue_size += 1;
            self.sort_queue();
        }
    }

    /// The active entity with this 1-based id.
    fn active_entity(&mut self, entity_id: u32) -> Option<&mut ReplicatedEntity> {
        if entity_id == 0 || entity_id > self.max_entities {
            return None;
        }
        let e = &mut self.entities[(entity_id - 1) as usize];
        e.active.then_some(e)
    }
}

unsafe fn system<'a>(p: *mut ReplicationSystem) -> Option<&'a mut ReplicationSystem> {
    // SAFETY: NULL or a pointer from replication_create.
    unsafe { p.as_mut() }
}

/// `ReplicationSystem *replication_create(u32 max_entities)`: 1..=4096.
#[unsafe(no_mangle)]
pub extern "C" fn replication_create(max_entities: u32) -> *mut ReplicationSystem {
    if max_entities == 0 || max_entities > MAX_ENTITIES {
        return ptr::null_mut();
    }
    let s = Box::new(ReplicationSystem {
        entities: vec![ReplicatedEntity::ZERO; max_entities as usize],
        max_entities,
        active_count: 0,
        bytes_sent: 0,
        packets_sent: 0,
        entities_replicated: 0,
        relevancy_distance: RELEVANCY_DISTANCE,
        reference_position: [0.0; 3],
        priority_queue: (0..MAX_ENTITIES)
            .map(|i| if i < max_entities { i } else { 0 })
            .collect(),
        queue_size: 0,
    });
    let p = Box::into_raw(s);
    GLOBAL.store(p, Ordering::SeqCst);
    p
}

/// `void replication_destroy(ReplicationSystem *system)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn replication_destroy(system: *mut ReplicationSystem) {
    if system.is_null() {
        return;
    }
    // SAFETY: from replication_create, destroyed once.
    drop(unsafe { Box::from_raw(system) });
    let _ = GLOBAL.compare_exchange(system, ptr::null_mut(), Ordering::SeqCst, Ordering::SeqCst);
}

/// `ReplicationSystem *replication_get_system(void)`.
#[unsafe(no_mangle)]
pub extern "C" fn replication_get_system() -> *mut ReplicationSystem {
    GLOBAL.load(Ordering::SeqCst)
}

/// `u32 replication_spawn_entity(ReplicationSystem *, u32 component_mask,
/// u32 owner_client_id)`: the 1-based id of the first free slot, or 0.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn replication_spawn_entity(
    system_ptr: *mut ReplicationSystem,
    component_mask: u32,
    owner_client_id: u32,
) -> u32 {
    // SAFETY: see `system`.
    let Some(s) = (unsafe { system(system_ptr) }) else {
        return 0;
    };
    if s.active_count >= s.max_entities {
        return 0;
    }
    let Some(i) = s.entities.iter().position(|e| !e.active) else {
        return 0;
    };
    let e = &mut s.entities[i];
    let id = i as u32 + 1;
    e.id = id;
    e.component_mask = component_mask;
    e.owner_client_id = owner_client_id;
    e.priority = 5;
    e.dormant = false;
    e.active = true;
    e.data_size = 0;
    e.last_update_sequence = 0;
    e.position = [0.0; 3];
    e.last_replication_time = 0.0;
    s.active_count += 1;
    s.enqueue(i as u32);
    id
}

/// `bool replication_despawn_entity(ReplicationSystem *, u32 entity_id)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn replication_despawn_entity(
    system_ptr: *mut ReplicationSystem,
    entity_id: u32,
) -> bool {
    // SAFETY: see `system`.
    let Some(s) = (unsafe { system(system_ptr) }) else {
        return false;
    };
    let Some(e) = s.active_entity(entity_id) else {
        return false;
    };
    e.active = false;
    s.active_count -= 1;
    s.dequeue(entity_id - 1);
    true
}

/// `bool replication_update_entity(ReplicationSystem *, u32 entity_id,
/// const void *data, u32 data_size)`. Data of 1..=256 bytes replaces the
/// entity's payload; the update counter advances either way.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn replication_update_entity(
    system_ptr: *mut ReplicationSystem,
    entity_id: u32,
    data: *const core::ffi::c_void,
    data_size: u32,
) -> bool {
    // SAFETY: see `system`; `data` holds `data_size` bytes.
    unsafe {
        let Some(s) = system(system_ptr) else {
            return false;
        };
        let Some(e) = s.active_entity(entity_id) else {
            return false;
        };
        if !data.is_null() && data_size > 0 && data_size <= DATA_CAPACITY {
            ptr::copy(data.cast::<u8>(), e.data.as_mut_ptr(), data_size as usize);
            e.data_size = data_size;
        }
        e.last_update_sequence = e.last_update_sequence.wrapping_add(1);
        true
    }
}

/// `bool replication_set_entity_priority(ReplicationSystem *, u32, u8)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn replication_set_entity_priority(
    system_ptr: *mut ReplicationSystem,
    entity_id: u32,
    priority: u8,
) -> bool {
    // SAFETY: see `system`.
    let Some(s) = (unsafe { system(system_ptr) }) else {
        return false;
    };
    let Some(e) = s.active_entity(entity_id) else {
        return false;
    };
    e.priority = priority;
    s.sort_queue();
    true
}

/// `bool replication_set_entity_dormant(ReplicationSystem *, u32, bool)`:
/// dormant entities leave the queue; waking one appends it again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn replication_set_entity_dormant(
    system_ptr: *mut ReplicationSystem,
    entity_id: u32,
    dormant: bool,
) -> bool {
    // SAFETY: see `system`.
    let Some(s) = (unsafe { system(system_ptr) }) else {
        return false;
    };
    let Some(e) = s.active_entity(entity_id) else {
        return false;
    };
    e.dormant = dormant;
    if dormant {
        s.dequeue(entity_id - 1);
    } else {
        s.enqueue(entity_id - 1);
    }
    true
}

/// `bool replication_set_relevancy_distance(ReplicationSystem *, f32)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn replication_set_relevancy_distance(
    system_ptr: *mut ReplicationSystem,
    distance: f32,
) -> bool {
    // SAFETY: see `system`.
    let Some(s) = (unsafe { system(system_ptr) }) else {
        return false;
    };
    s.relevancy_distance = distance;
    true
}

/// `bool replication_set_reference_position(ReplicationSystem *, const Vec3 *)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn replication_set_reference_position(
    system_ptr: *mut ReplicationSystem,
    position: *const f32,
) -> bool {
    // SAFETY: see `system`; `position` is a live Vec3.
    unsafe {
        let Some(s) = system(system_ptr) else {
            return false;
        };
        if position.is_null() {
            return false;
        }
        s.reference_position = read_vec3(position);
        true
    }
}

/// `void replication_update(ReplicationSystem *, float delta_time)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn replication_update(system_ptr: *mut ReplicationSystem, delta_time: f32) {
    // SAFETY: see `system`.
    let Some(s) = (unsafe { system(system_ptr) }) else {
        return;
    };
    for e in s.entities.iter_mut().filter(|e| e.active && !e.dormant) {
        e.last_replication_time += delta_time;
    }
}

/// `u32 replication_get_entities_to_replicate(ReplicationSystem *, u32
/// *entity_ids, u32 max_count, const Vec3 *reference_pos)`: ids in queue
/// order. A NULL reference or a non-positive relevancy distance skips the
/// range test.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn replication_get_entities_to_replicate(
    system_ptr: *mut ReplicationSystem,
    entity_ids: *mut u32,
    max_count: u32,
    reference_pos: *const f32,
) -> u32 {
    // SAFETY: see `system`; `entity_ids` has room for `max_count` ids.
    unsafe {
        let Some(s) = system(system_ptr) else {
            return 0;
        };
        if entity_ids.is_null() || max_count == 0 {
            return 0;
        }
        let reference = (!reference_pos.is_null()).then(|| read_vec3(reference_pos));
        let mut count = 0;
        for &index in &s.priority_queue[..s.queue_size as usize] {
            if count >= max_count {
                break;
            }
            if is_relevant(
                &s.entities[index as usize],
                reference.as_ref(),
                s.relevancy_distance,
            ) {
                *entity_ids.add(count as usize) = index + 1;
                count += 1;
            }
        }
        count
    }
}

/// `void replication_get_stats(const ReplicationSystem *, u32 *active_count,
/// u32 *bytes_sent, u32 *packets_sent, f32 *avg_time_ms)`. `avg_time_ms` is
/// not written, as in C.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn replication_get_stats(
    system_ptr: *const ReplicationSystem,
    active_count: *mut u32,
    bytes_sent: *mut u32,
    packets_sent: *mut u32,
    _avg_time_ms: *mut f32,
) {
    // SAFETY: NULL or live; outputs are NULL or writable.
    unsafe {
        let Some(s) = system_ptr.as_ref() else { return };
        if !active_count.is_null() {
            *active_count = s.active_count;
        }
        if !bytes_sent.is_null() {
            *bytes_sent = s.bytes_sent;
        }
        if !packets_sent.is_null() {
            *packets_sent = s.packets_sent;
        }
    }
}

/// `void replication_reset_stats(ReplicationSystem *)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn replication_reset_stats(system_ptr: *mut ReplicationSystem) {
    // SAFETY: see `system`.
    let Some(s) = (unsafe { system(system_ptr) }) else {
        return;
    };
    s.bytes_sent = 0;
    s.packets_sent = 0;
    s.entities_replicated = 0;
}

/// `u32 replication_find_entities_by_owner(ReplicationSystem *, u32 owner,
/// u32 *entity_ids, u32 max_count)`: ids in slot order.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn replication_find_entities_by_owner(
    system_ptr: *mut ReplicationSystem,
    owner_client_id: u32,
    entity_ids: *mut u32,
    max_count: u32,
) -> u32 {
    // SAFETY: see `system`; `entity_ids` has room for `max_count` ids.
    unsafe {
        let Some(s) = system(system_ptr) else {
            return 0;
        };
        if entity_ids.is_null() || max_count == 0 {
            return 0;
        }
        let mut count = 0;
        for e in &s.entities {
            if count >= max_count {
                break;
            }
            if e.active && e.owner_client_id == owner_client_id {
                *entity_ids.add(count as usize) = e.id;
                count += 1;
            }
        }
        count
    }
}

/// `u32 replication_generate_update_packet(ReplicationSystem *, void *buffer,
/// u32 buffer_size)`: bytes written, or 0 if `buffer_size` < 8. Stops at the
/// first entity whose record (counted as 10 + data bytes) would not fit.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn replication_generate_update_packet(
    system_ptr: *mut ReplicationSystem,
    buffer: *mut core::ffi::c_void,
    buffer_size: u32,
) -> u32 {
    // SAFETY: see `system`; `buffer` holds `buffer_size` bytes and every
    // write is bounds-checked against it.
    unsafe {
        let Some(s) = system(system_ptr) else {
            return 0;
        };
        if buffer.is_null() || buffer_size < 8 {
            return 0;
        }
        let out = core::slice::from_raw_parts_mut(buffer.cast::<u8>(), buffer_size as usize);
        out[..4].copy_from_slice(&s.active_count.to_ne_bytes());
        let mut offset = 4usize;
        for e in s.entities.iter().filter(|e| e.active && !e.dormant) {
            if offset as u64 + 10 + u64::from(e.data_size) > u64::from(buffer_size) {
                break;
            }
            out[offset..offset + 3].copy_from_slice(&e.id.to_ne_bytes()[..3]);
            out[offset + 3] = 0;
            out[offset + 4..offset + 8].copy_from_slice(&e.data_size.to_ne_bytes());
            offset += 8;
            let n = e.data_size as usize;
            out[offset..offset + n].copy_from_slice(&e.data[..n]);
            offset += n;
            s.packets_sent = s.packets_sent.wrapping_add(1);
        }
        s.bytes_sent = s.bytes_sent.wrapping_add(offset as u32);
        offset as u32
    }
}

/// `bool replication_process_update_packet(ReplicationSystem *, const void
/// *buffer, u32 buffer_size)`: copies each record's data (up to 256 bytes)
/// into the active entity with that id. Unknown ids are skipped; parsing
/// stops at the first record that does not fit. True for any packet of at
/// least 4 bytes. Offsets use the same 32-bit wrapping arithmetic as C.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn replication_process_update_packet(
    system_ptr: *mut ReplicationSystem,
    buffer: *const core::ffi::c_void,
    buffer_size: u32,
) -> bool {
    // SAFETY: see `system`; `buffer` holds `buffer_size` bytes and every
    // read is bounds-checked against it.
    unsafe {
        let Some(s) = system(system_ptr) else {
            return false;
        };
        if buffer.is_null() || buffer_size < 4 {
            return false;
        }
        let input = core::slice::from_raw_parts(buffer.cast::<u8>(), buffer_size as usize);
        let u32_at =
            |o: u32| u32::from_ne_bytes(input[o as usize..o as usize + 4].try_into().unwrap());
        let entity_count = u32_at(0);
        let mut offset = 4u32;
        for _ in 0..entity_count {
            if offset.wrapping_add(8) > buffer_size {
                break;
            }
            let o = offset as usize;
            let entity_id = u32::from_ne_bytes([input[o], input[o + 1], input[o + 2], 0]);
            let data_size = u32_at(offset + 4);
            offset += 8;
            if offset.wrapping_add(data_size) > buffer_size {
                break;
            }
            let idx = entity_id.wrapping_sub(1);
            if idx < s.max_entities && s.entities[idx as usize].active && data_size <= DATA_CAPACITY
            {
                let e = &mut s.entities[idx as usize];
                let n = data_size as usize;
                e.data[..n].copy_from_slice(&input[offset as usize..offset as usize + n]);
                e.data_size = data_size;
            }
            offset = offset.wrapping_add(data_size);
        }
        true
    }
}

#[cfg(test)]
mod tests;
