//! Port of `src/engine/network/state_sync.c`.
//!
//! `StateSynchronizer` is opaque in the C header, so it is a Rust struct
//! here; one mutex guards it, as the C `pthread_mutex_t` does. The public
//! structs keep the C layout. Snapshots, their state arrays and compressed
//! buffers come from the C allocator (`malloc`/`calloc`), because C callers
//! may free or reallocate them.
//!
//! Behaviour kept from C:
//! - Snapshots copy transform, velocity and animation state only; property
//!   fields stay zero and `angular_velocity` is not copied. Every state
//!   carries the requested `change_mask` as its flags.
//! - Properties are stored by `state_sync_update_property` and never read.
//! - Unregistering moves the last entity into the freed slot.
//! - "Delta compression" copies the state array as is (padding included),
//!   and decompression copies the payload. A payload that is not exactly
//!   `entity_count` states is rejected with -4 (as the C fix in PR #592).
//! - `bytes_saved_by_delta` is never updated, so the compression ratio is
//!   always 0 once anything was compressed.
//! - The interpolated rotation is a normalised lerp, not a slerp.

use core::ffi::{c_int, c_void};
use core::mem::size_of;
use core::ptr;
use std::sync::{Mutex, MutexGuard, PoisonError};

#[cfg(test)]
mod tests;

/// `EntityID`.
pub type EntityId = u32;
/// `StateTimestamp`, milliseconds of `CLOCK_MONOTONIC`.
pub type StateTimestamp = u64;

/// `STATE_CHANGE_POSITION`.
pub const STATE_CHANGE_POSITION: u32 = 1;
/// `STATE_CHANGE_ROTATION`.
pub const STATE_CHANGE_ROTATION: u32 = 2;
/// `STATE_CHANGE_SCALE`.
pub const STATE_CHANGE_SCALE: u32 = 4;
/// `STATE_CHANGE_VELOCITY`.
pub const STATE_CHANGE_VELOCITY: u32 = 8;
/// `STATE_CHANGE_ANIMATION`.
pub const STATE_CHANGE_ANIMATION: u32 = 16;

const DEFAULT_UPDATE_RATE: u32 = 20;
const MAX_PROPERTIES_PER_ENTITY: u32 = 32;
const PROPERTY_SIZE: usize = 256;

/// `Vec3`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec3 {
    /// x.
    pub x: f32,
    /// y.
    pub y: f32,
    /// z.
    pub z: f32,
}

/// `Quat`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Quat {
    /// x.
    pub x: f32,
    /// y.
    pub y: f32,
    /// z.
    pub z: f32,
    /// w.
    pub w: f32,
}

/// `EntityState`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct EntityState {
    /// The entity.
    pub entity_id: EntityId,
    /// Its last update time.
    pub timestamp: StateTimestamp,
    /// Which fields `state_sync_apply_state` takes.
    pub change_flags: u32,
    /// Position.
    pub position: Vec3,
    /// Rotation.
    pub rotation: Quat,
    /// Scale.
    pub scale: Vec3,
    /// Velocity.
    pub velocity: Vec3,
    /// Angular velocity (never copied).
    pub angular_velocity: Vec3,
    /// Animation id.
    pub animation_id: u32,
    /// Animation time.
    pub animation_time: f32,
    /// Property count (never set).
    pub property_count: u32,
    /// Property data (never set).
    pub property_data: *mut u8,
    /// Property data size (never set).
    pub property_data_size: usize,
}

/// `StateSnapshot`.
#[repr(C)]
#[derive(Debug)]
pub struct StateSnapshot {
    /// `state_count` states.
    pub states: *mut EntityState,
    /// Number of states.
    pub state_count: u32,
    /// When it was taken (or decompressed).
    pub snapshot_time: StateTimestamp,
}

/// `InterpolatedState`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct InterpolatedState {
    /// Position.
    pub position: Vec3,
    /// Rotation.
    pub rotation: Quat,
    /// Scale.
    pub scale: Vec3,
    /// Velocity.
    pub velocity: Vec3,
    /// The interpolation time asked for.
    pub interpolation_factor: f32,
}

/// `DeltaCompressed`.
#[repr(C)]
#[derive(Debug)]
pub struct DeltaCompressed {
    /// `size` bytes.
    pub data: *mut u8,
    /// Size in bytes.
    pub size: usize,
    /// Number of states.
    pub entity_count: u32,
}

/// `SyncStatistics`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SyncStatistics {
    /// Registered entities.
    pub synchronized_entities: u32,
    /// Snapshots created.
    pub snapshots_created: u32,
    /// States applied.
    pub snapshots_applied: u32,
    /// Bytes "compressed".
    pub bytes_transmitted: u64,
    /// Never updated.
    pub bytes_saved_by_delta: u64,
    /// saved / transmitted.
    pub avg_delta_compression_ratio: f32,
}

const _: () = {
    assert!(size_of::<EntityState>() == 112);
    assert!(size_of::<StateSnapshot>() == 24);
    assert!(size_of::<InterpolatedState>() == 56);
    assert!(size_of::<DeltaCompressed>() == 24);
    assert!(size_of::<SyncStatistics>() == 40);
};

const ZERO_STATE: EntityState = EntityState {
    entity_id: 0,
    timestamp: 0,
    change_flags: 0,
    position: Vec3 {
        x: 0.0,
        y: 0.0,
        z: 0.0,
    },
    rotation: Quat {
        x: 0.0,
        y: 0.0,
        z: 0.0,
        w: 0.0,
    },
    scale: Vec3 {
        x: 0.0,
        y: 0.0,
        z: 0.0,
    },
    velocity: Vec3 {
        x: 0.0,
        y: 0.0,
        z: 0.0,
    },
    angular_velocity: Vec3 {
        x: 0.0,
        y: 0.0,
        z: 0.0,
    },
    animation_id: 0,
    animation_time: 0.0,
    property_count: 0,
    property_data: ptr::null_mut(),
    property_data_size: 0,
};

/// One stored property: its bytes and its size.
type Property = ([u8; PROPERTY_SIZE], usize);

struct Entity {
    entity_id: EntityId,
    position: Vec3,
    rotation: Quat,
    scale: Vec3,
    velocity: Vec3,
    animation_id: u32,
    animation_time: f32,
    last_state: EntityState,
    last_update_time: StateTimestamp,
    /// Stored and never read, as in C; allocated on first use.
    properties: Option<Box<[Property]>>,
}

struct Inner {
    /// Registered entities, in C slot order (`entity_count` is the length).
    entities: Vec<Entity>,
    max_entities: u32,
    update_rate: u32,
    interpolation_enabled: bool,
    prediction_enabled: bool,
    stats: SyncStatistics,
}

impl Inner {
    fn find(&mut self, entity_id: EntityId) -> Option<&mut Entity> {
        self.entities.iter_mut().find(|e| e.entity_id == entity_id)
    }
}

/// `StateSynchronizer` (opaque to C).
pub struct StateSynchronizer {
    inner: Mutex<Inner>,
}

/// `get_current_timestamp`: `CLOCK_MONOTONIC` in milliseconds.
#[cfg(unix)]
fn now_ms() -> StateTimestamp {
    // SAFETY: timespec is plain data.
    let mut ts: libc::timespec = unsafe { core::mem::zeroed() };
    // SAFETY: a valid out pointer.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts) };
    (ts.tv_sec as StateTimestamp)
        .wrapping_mul(1000)
        .wrapping_add((ts.tv_nsec / 1_000_000) as StateTimestamp)
}

/// Windows has no `clock_gettime` (the C file does not build there); a
/// monotonic clock with an arbitrary origin serves the same purpose.
#[cfg(not(unix))]
fn now_ms() -> StateTimestamp {
    use std::sync::OnceLock;
    use std::time::Instant;
    static ORIGIN: OnceLock<Instant> = OnceLock::new();
    let origin = *ORIGIN.get_or_init(Instant::now);
    1000 + origin.elapsed().as_millis() as StateTimestamp
}

/// Locks the synchronizer behind a C pointer.
unsafe fn lock<'a>(sync: *mut StateSynchronizer) -> Option<MutexGuard<'a, Inner>> {
    // SAFETY: null or a live synchronizer.
    unsafe { sync.as_ref() }.map(|s| s.inner.lock().unwrap_or_else(PoisonError::into_inner))
}

fn vec3_lerp(a: &Vec3, b: &Vec3, t: f32) -> Vec3 {
    Vec3 {
        x: a.x + (b.x - a.x) * t,
        y: a.y + (b.y - a.y) * t,
        z: a.z + (b.z - a.z) * t,
    }
}

fn quat_slerp(a: &Quat, b: &Quat, t: f32) -> Quat {
    let mut r = Quat {
        x: a.x + (b.x - a.x) * t,
        y: a.y + (b.y - a.y) * t,
        z: a.z + (b.z - a.z) * t,
        w: a.w + (b.w - a.w) * t,
    };
    let mag = (r.x * r.x + r.y * r.y + r.z * r.z + r.w * r.w).sqrt();
    if mag > 0.0 {
        r.x /= mag;
        r.y /= mag;
        r.z /= mag;
        r.w /= mag;
    }
    r
}

/// `state_sync_create`.
#[unsafe(no_mangle)]
pub extern "C" fn state_sync_create(max_entities: u32) -> *mut StateSynchronizer {
    let max_entities = if max_entities == 0 {
        1024
    } else {
        max_entities
    };
    Box::into_raw(Box::new(StateSynchronizer {
        inner: Mutex::new(Inner {
            entities: Vec::new(),
            max_entities,
            update_rate: DEFAULT_UPDATE_RATE,
            interpolation_enabled: true,
            prediction_enabled: false,
            stats: SyncStatistics::default(),
        }),
    }))
}

/// `state_sync_destroy`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn state_sync_destroy(sync: *mut StateSynchronizer) {
    if !sync.is_null() {
        // SAFETY: created by state_sync_create.
        drop(unsafe { Box::from_raw(sync) });
    }
}

/// `state_sync_register_entity`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn state_sync_register_entity(
    sync: *mut StateSynchronizer,
    entity_id: EntityId,
) -> c_int {
    if entity_id == 0 {
        return -1;
    }
    // SAFETY: null or a live synchronizer.
    let Some(mut s) = (unsafe { lock(sync) }) else {
        return -1;
    };
    if s.find(entity_id).is_some() {
        return -2;
    }
    if s.entities.len() as u32 >= s.max_entities {
        return -3;
    }
    s.entities.push(Entity {
        entity_id,
        position: Vec3::default(),
        rotation: Quat {
            w: 1.0,
            ..Quat::default()
        },
        scale: Vec3 {
            x: 1.0,
            y: 1.0,
            z: 1.0,
        },
        velocity: Vec3::default(),
        animation_id: 0,
        animation_time: 0.0,
        last_state: ZERO_STATE,
        last_update_time: now_ms(),
        properties: None,
    });
    0
}

/// `state_sync_unregister_entity`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn state_sync_unregister_entity(
    sync: *mut StateSynchronizer,
    entity_id: EntityId,
) -> c_int {
    // SAFETY: null or a live synchronizer.
    let Some(mut s) = (unsafe { lock(sync) }) else {
        return -1;
    };
    match s.entities.iter().position(|e| e.entity_id == entity_id) {
        // C moves the last slot into the freed one.
        Some(i) => {
            s.entities.swap_remove(i);
            0
        }
        None => -2,
    }
}

/// Runs `f` on a registered entity: -1 for a null synchronizer, `missing`
/// when the entity is unknown.
unsafe fn with_entity(
    sync: *mut StateSynchronizer,
    entity_id: EntityId,
    missing: c_int,
    f: impl FnOnce(&mut Entity),
) -> c_int {
    // SAFETY: null or a live synchronizer.
    let Some(mut s) = (unsafe { lock(sync) }) else {
        return -1;
    };
    match s.find(entity_id) {
        Some(e) => {
            f(e);
            e.last_update_time = now_ms();
            0
        }
        None => missing,
    }
}

/// `state_sync_update_position`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn state_sync_update_position(
    sync: *mut StateSynchronizer,
    entity_id: EntityId,
    position: *const Vec3,
) -> c_int {
    // SAFETY: null or a valid Vec3.
    let Some(&p) = (unsafe { position.as_ref() }) else {
        return -1;
    };
    // SAFETY: null or a live synchronizer.
    unsafe { with_entity(sync, entity_id, -2, |e| e.position = p) }
}

/// `state_sync_update_rotation`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn state_sync_update_rotation(
    sync: *mut StateSynchronizer,
    entity_id: EntityId,
    rotation: *const Quat,
) -> c_int {
    // SAFETY: null or a valid Quat.
    let Some(&r) = (unsafe { rotation.as_ref() }) else {
        return -1;
    };
    // SAFETY: null or a live synchronizer.
    unsafe { with_entity(sync, entity_id, -2, |e| e.rotation = r) }
}

/// `state_sync_update_velocity`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn state_sync_update_velocity(
    sync: *mut StateSynchronizer,
    entity_id: EntityId,
    velocity: *const Vec3,
) -> c_int {
    // SAFETY: null or a valid Vec3.
    let Some(&v) = (unsafe { velocity.as_ref() }) else {
        return -1;
    };
    // SAFETY: null or a live synchronizer.
    unsafe { with_entity(sync, entity_id, -2, |e| e.velocity = v) }
}

/// `state_sync_update_animation`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn state_sync_update_animation(
    sync: *mut StateSynchronizer,
    entity_id: EntityId,
    animation_id: u32,
    animation_time: f32,
) -> c_int {
    // SAFETY: null or a live synchronizer.
    unsafe {
        with_entity(sync, entity_id, -2, |e| {
            e.animation_id = animation_id;
            e.animation_time = animation_time;
        })
    }
}

/// `state_sync_update_property`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn state_sync_update_property(
    sync: *mut StateSynchronizer,
    entity_id: EntityId,
    property_id: u32,
    data: *const c_void,
    data_size: usize,
) -> c_int {
    if sync.is_null() || property_id >= MAX_PROPERTIES_PER_ENTITY || data.is_null() {
        return -1;
    }
    if data_size > PROPERTY_SIZE {
        return -2;
    }
    // SAFETY: the caller passes `data_size` readable bytes.
    let bytes = unsafe { core::slice::from_raw_parts(data.cast::<u8>(), data_size) };
    // SAFETY: a live synchronizer.
    unsafe {
        with_entity(sync, entity_id, -3, |e| {
            let props = e.properties.get_or_insert_with(|| {
                vec![([0u8; PROPERTY_SIZE], 0usize); MAX_PROPERTIES_PER_ENTITY as usize]
                    .into_boxed_slice()
            });
            let slot = &mut props[property_id as usize];
            slot.0[..data_size].copy_from_slice(bytes);
            slot.1 = data_size;
        })
    }
}

/// `state_sync_create_snapshot`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn state_sync_create_snapshot(
    sync: *mut StateSynchronizer,
    snapshot: *mut *mut StateSnapshot,
    change_mask: c_int,
) -> c_int {
    if snapshot.is_null() {
        return -1;
    }
    // SAFETY: null or a live synchronizer.
    let Some(mut s) = (unsafe { lock(sync) }) else {
        return -1;
    };
    // SAFETY: malloc has no preconditions.
    let snap = unsafe { libc::malloc(size_of::<StateSnapshot>()) }.cast::<StateSnapshot>();
    // SAFETY: the caller's out pointer.
    unsafe { *snapshot = snap };
    if snap.is_null() {
        return -2;
    }
    let count = s.entities.len();
    // SAFETY: calloc has no preconditions.
    let states = unsafe { libc::calloc(count, size_of::<EntityState>()) }.cast::<EntityState>();
    if states.is_null() {
        // SAFETY: malloc'ed above; the caller's out pointer.
        unsafe {
            libc::free(snap.cast());
            *snapshot = ptr::null_mut();
        }
        return -3;
    }
    for (i, e) in s.entities.iter().enumerate() {
        // SAFETY: `states` holds `count` zeroed states; only the fields C
        // sets are written, so the rest (padding included) stays zero.
        unsafe {
            let st = states.add(i);
            (*st).entity_id = e.entity_id;
            (*st).timestamp = e.last_update_time;
            (*st).change_flags = change_mask as u32;
            (*st).position = e.position;
            (*st).rotation = e.rotation;
            (*st).scale = e.scale;
            (*st).velocity = e.velocity;
            (*st).animation_id = e.animation_id;
            (*st).animation_time = e.animation_time;
        }
    }
    // SAFETY: a fresh snapshot.
    unsafe {
        snap.write(StateSnapshot {
            states,
            state_count: count as u32,
            snapshot_time: now_ms(),
        });
    }
    s.stats.snapshots_created = s.stats.snapshots_created.wrapping_add(1);
    0
}

/// `state_sync_free_snapshot`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn state_sync_free_snapshot(snapshot: *mut StateSnapshot) {
    if snapshot.is_null() {
        return;
    }
    // SAFETY: from create_snapshot or delta_decompress (C allocator).
    unsafe {
        libc::free((*snapshot).states.cast());
        libc::free(snapshot.cast());
    }
}

/// `state_sync_apply_state`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn state_sync_apply_state(
    sync: *mut StateSynchronizer,
    state: *const EntityState,
) -> c_int {
    // SAFETY: null or a valid state.
    let Some(&state) = (unsafe { state.as_ref() }) else {
        return -1;
    };
    // SAFETY: null or a live synchronizer.
    let Some(mut s) = (unsafe { lock(sync) }) else {
        return -1;
    };
    let Some(e) = s.find(state.entity_id) else {
        return -2;
    };
    let flags = state.change_flags;
    if flags & STATE_CHANGE_POSITION != 0 {
        e.position = state.position;
    }
    if flags & STATE_CHANGE_ROTATION != 0 {
        e.rotation = state.rotation;
    }
    if flags & STATE_CHANGE_SCALE != 0 {
        e.scale = state.scale;
    }
    if flags & STATE_CHANGE_VELOCITY != 0 {
        e.velocity = state.velocity;
    }
    if flags & STATE_CHANGE_ANIMATION != 0 {
        e.animation_id = state.animation_id;
        e.animation_time = state.animation_time;
    }
    e.last_state = state;
    s.stats.snapshots_applied = s.stats.snapshots_applied.wrapping_add(1);
    0
}

/// `state_sync_apply_snapshot`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn state_sync_apply_snapshot(
    sync: *mut StateSynchronizer,
    snapshot: *const StateSnapshot,
) -> c_int {
    if sync.is_null() {
        return -1;
    }
    // SAFETY: null or a valid snapshot.
    let Some(snap) = (unsafe { snapshot.as_ref() }) else {
        return -1;
    };
    for i in 0..snap.state_count as usize {
        // SAFETY: the snapshot holds `state_count` states.
        unsafe { state_sync_apply_state(sync, snap.states.add(i)) };
    }
    0
}

/// `state_sync_get_interpolated_state`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn state_sync_get_interpolated_state(
    sync: *mut StateSynchronizer,
    entity_id: EntityId,
    interpolation_time: f32,
    state: *mut InterpolatedState,
) -> c_int {
    // NaN passes both comparisons, as in C.
    if sync.is_null() || state.is_null() || interpolation_time < 0.0 || interpolation_time > 1.0 {
        return -1;
    }
    // SAFETY: a live synchronizer.
    let Some(mut s) = (unsafe { lock(sync) }) else {
        return -1;
    };
    let interpolate = s.interpolation_enabled;
    let Some(e) = s.find(entity_id) else {
        return -2;
    };
    // SAFETY: the caller's out pointer.
    let out = unsafe { &mut *state };
    if interpolate && e.last_state.entity_id != 0 {
        let last = &e.last_state;
        out.position = vec3_lerp(&last.position, &e.position, interpolation_time);
        out.rotation = quat_slerp(&last.rotation, &e.rotation, interpolation_time);
        out.scale = vec3_lerp(&last.scale, &e.scale, interpolation_time);
    } else {
        out.position = e.position;
        out.rotation = e.rotation;
        out.scale = e.scale;
    }
    out.velocity = e.velocity;
    out.interpolation_factor = interpolation_time;
    0
}

/// `state_sync_delta_compress_snapshot`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn state_sync_delta_compress_snapshot(
    sync: *mut StateSynchronizer,
    snapshot: *const StateSnapshot,
    compressed: *mut *mut DeltaCompressed,
) -> c_int {
    if sync.is_null() || compressed.is_null() {
        return -1;
    }
    // SAFETY: null or a valid snapshot.
    let Some(snap) = (unsafe { snapshot.as_ref() }) else {
        return -1;
    };
    // SAFETY: malloc has no preconditions.
    let out = unsafe { libc::malloc(size_of::<DeltaCompressed>()) }.cast::<DeltaCompressed>();
    // SAFETY: the caller's out pointer.
    unsafe { *compressed = out };
    if out.is_null() {
        return -2;
    }
    let data_size = (snap.state_count as usize).wrapping_mul(size_of::<EntityState>());
    // SAFETY: malloc has no preconditions.
    let data = unsafe { libc::malloc(data_size) }.cast::<u8>();
    if data.is_null() {
        // SAFETY: malloc'ed above; the caller's out pointer.
        unsafe {
            libc::free(out.cast());
            *compressed = ptr::null_mut();
        }
        return -3;
    }
    // SAFETY: the snapshot holds `state_count` states (`data_size` bytes,
    // copied raw like C's memcpy).
    unsafe {
        if data_size > 0 {
            ptr::copy_nonoverlapping(snap.states.cast::<u8>(), data, data_size);
        }
        out.write(DeltaCompressed {
            data,
            size: data_size,
            entity_count: snap.state_count,
        });
    }
    // SAFETY: a live synchronizer.
    if let Some(mut s) = unsafe { lock(sync) } {
        s.stats.bytes_transmitted = s.stats.bytes_transmitted.wrapping_add(data_size as u64);
    }
    0
}

/// `state_sync_free_delta_compressed`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn state_sync_free_delta_compressed(compressed: *mut DeltaCompressed) {
    if compressed.is_null() {
        return;
    }
    // SAFETY: from delta_compress_snapshot (C allocator).
    unsafe {
        libc::free((*compressed).data.cast());
        libc::free(compressed.cast());
    }
}

/// `state_sync_delta_decompress`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn state_sync_delta_decompress(
    sync: *mut StateSynchronizer,
    compressed: *const DeltaCompressed,
    snapshot: *mut *mut StateSnapshot,
) -> c_int {
    if sync.is_null() || snapshot.is_null() {
        return -1;
    }
    // SAFETY: null or a valid compressed buffer.
    let Some(c) = (unsafe { compressed.as_ref() }) else {
        return -1;
    };
    // The payload must hold exactly `entity_count` states: apply_state reads
    // `state_count` entries from the decoded buffer, so a mismatch would read
    // past its end.
    let state_size = size_of::<EntityState>();
    if c.size % state_size != 0 || c.size / state_size != c.entity_count as usize {
        // SAFETY: the caller's out pointer.
        unsafe { *snapshot = ptr::null_mut() };
        return -4;
    }
    // SAFETY: malloc has no preconditions.
    let snap = unsafe { libc::malloc(size_of::<StateSnapshot>()) }.cast::<StateSnapshot>();
    // SAFETY: the caller's out pointer.
    unsafe { *snapshot = snap };
    if snap.is_null() {
        return -2;
    }
    let time = now_ms();
    // SAFETY: malloc has no preconditions.
    let states = unsafe { libc::malloc(c.size) }.cast::<EntityState>();
    if states.is_null() {
        // SAFETY: malloc'ed above; the caller's out pointer.
        unsafe {
            libc::free(snap.cast());
            *snapshot = ptr::null_mut();
        }
        return -3;
    }
    // SAFETY: `c.data` holds `c.size` bytes.
    unsafe {
        if c.size > 0 {
            ptr::copy_nonoverlapping(c.data, states.cast::<u8>(), c.size);
        }
        snap.write(StateSnapshot {
            states,
            state_count: c.entity_count,
            snapshot_time: time,
        });
    }
    0
}

/// `state_sync_predict_state`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn state_sync_predict_state(
    sync: *mut StateSynchronizer,
    entity_id: EntityId,
    prediction_time: f32,
    predicted_position: *mut Vec3,
) -> c_int {
    if sync.is_null() || predicted_position.is_null() || prediction_time < 0.0 {
        return -1;
    }
    // SAFETY: a live synchronizer.
    let Some(mut s) = (unsafe { lock(sync) }) else {
        return -1;
    };
    let predict = s.prediction_enabled;
    let Some(e) = s.find(entity_id) else {
        return -2;
    };
    let p = if predict {
        Vec3 {
            x: e.position.x + e.velocity.x * prediction_time,
            y: e.position.y + e.velocity.y * prediction_time,
            z: e.position.z + e.velocity.z * prediction_time,
        }
    } else {
        e.position
    };
    // SAFETY: the caller's out pointer.
    unsafe { *predicted_position = p };
    0
}

/// `state_sync_get_statistics`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn state_sync_get_statistics(
    sync: *mut StateSynchronizer,
    stats: *mut SyncStatistics,
) -> c_int {
    if stats.is_null() {
        return -1;
    }
    // SAFETY: null or a live synchronizer.
    let Some(s) = (unsafe { lock(sync) }) else {
        return -1;
    };
    let mut out = s.stats;
    out.synchronized_entities = s.entities.len() as u32;
    if s.stats.bytes_transmitted > 0 {
        // C: (float)saved / transmitted, the u64 divisor converted to float.
        out.avg_delta_compression_ratio =
            s.stats.bytes_saved_by_delta as f32 / s.stats.bytes_transmitted as f32;
    }
    // SAFETY: the caller's out pointer.
    unsafe { *stats = out };
    0
}

/// `state_sync_set_update_rate`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn state_sync_set_update_rate(
    sync: *mut StateSynchronizer,
    updates_per_second: u32,
) -> c_int {
    if updates_per_second == 0 {
        return -1;
    }
    // SAFETY: null or a live synchronizer.
    let Some(mut s) = (unsafe { lock(sync) }) else {
        return -1;
    };
    s.update_rate = updates_per_second;
    0
}

/// `state_sync_set_interpolation_enabled`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn state_sync_set_interpolation_enabled(
    sync: *mut StateSynchronizer,
    enabled: bool,
) -> c_int {
    // SAFETY: null or a live synchronizer.
    let Some(mut s) = (unsafe { lock(sync) }) else {
        return -1;
    };
    s.interpolation_enabled = enabled;
    0
}

/// `state_sync_set_prediction_enabled`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn state_sync_set_prediction_enabled(
    sync: *mut StateSynchronizer,
    enabled: bool,
) -> c_int {
    // SAFETY: null or a live synchronizer.
    let Some(mut s) = (unsafe { lock(sync) }) else {
        return -1;
    };
    s.prediction_enabled = enabled;
    0
}
