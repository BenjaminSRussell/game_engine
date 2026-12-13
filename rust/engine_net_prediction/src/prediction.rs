//! `net_prediction_impl.c`: a frame history ring, per-entity predicted and
//! server state, reconciliation with rollback and replay, and smoothing.
//!
//! The structs are the C ones from `network/network_prediction.h`, field for
//! field (sizes and offsets are asserted below and in the parity test), and
//! the code reads and writes them through raw pointers in the C order, so
//! callers that pass overlapping arguments see what they saw in C.
//!
//! Two C initializer bugs are fixed here and in the C reference the parity
//! test builds (both now use designated initializers):
//! - `Quat` is `{w, x, y, z}`, but the C code built quaternions with
//!   positional literals written as `{x, y, z, w}`. `(Quat){0, 0, 0, 1}` set
//!   `z = 1` instead of the identity, and normalizing or building from an
//!   axis-angle rotated the components by one place. [`quat`] names them.
//! - `(PhysicsState){0, 0, 0, 0, 1.0f}`: by brace elision the `1.0f` landed
//!   in `torque.x` and `mass` stayed 0. The default is now mass 1, no torque.
//!
//! C quirks this port keeps on purpose (the parity test checks them):
//! - `prediction_reconcile_full_state` and the rollback copy custom-data
//!   pointers shallowly; `prediction_destroy` frees them.
//!
//! One difference: where the C code loops to a `custom_data_count` above 16
//! it reads past the array (undefined behaviour); this port stops at 16.

// `CVec3` carries the C union's SIMD member so the calling convention
// matches; rustc calls that "not FFI-safe", but it mirrors the C type.
#![allow(improper_ctypes_definitions)]

use core::ffi::{c_uint, c_void};
use core::mem::{offset_of, size_of};
use core::ptr;

use engine_math::ffi::{CQuat, CVec3};

use crate::c::{calloc, clog, free, malloc};

/// `MAX_PREDICTION_HISTORY`.
pub const MAX_PREDICTION_HISTORY: usize = 64;
/// `MAX_ENTITIES`.
pub const MAX_ENTITIES: usize = 1024;
/// `MAX_STATE_COMPONENTS`.
pub const MAX_STATE_COMPONENTS: usize = 16;
/// `ROLLBACK_BUFFER_SIZE`.
const ROLLBACK_BUFFER_SIZE: usize = 32;
/// The reconciliation threshold `prediction_reconcile_full_state` uses.
const RECONCILIATION_THRESHOLD: f32 = 0.5;
/// The fixed step the rollback replays with ("Assume 60 FPS").
const REPLAY_STEP: f32 = 0.016;

/// `STATE_COMPONENT_POSITION`.
pub const STATE_COMPONENT_POSITION: u32 = 1 << 0;
/// `STATE_COMPONENT_VELOCITY`.
pub const STATE_COMPONENT_VELOCITY: u32 = 1 << 1;
/// `STATE_COMPONENT_ROTATION`.
pub const STATE_COMPONENT_ROTATION: u32 = 1 << 2;
/// `STATE_COMPONENT_HEALTH`.
pub const STATE_COMPONENT_HEALTH: u32 = 1 << 5;
/// `STATE_COMPONENT_ANIMATION_STATE`.
pub const STATE_COMPONENT_ANIMATION_STATE: u32 = 1 << 6;

/// The layout of C `Vec3` (`union vec3 { struct { f32 x, y, z, _w; }; ... }`)
/// as a struct field. By-value arguments and results use [`CVec3`], which
/// also matches the C calling convention.
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec3 {
    /// `x`.
    pub x: f32,
    /// `y`.
    pub y: f32,
    /// `z`.
    pub z: f32,
    /// `_w`, padding.
    pub w: f32,
}

/// C `Quat`: `union { struct { f32 w, x, y, z; }; f32 data[4]; } K_ALIGN(16)`.
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Quat {
    /// `w`.
    pub w: f32,
    /// `x`.
    pub x: f32,
    /// `y`.
    pub y: f32,
    /// `z`.
    pub z: f32,
}

/// C `AnimationState`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AnimationState {
    /// `clip_id`.
    pub clip_id: u32,
    /// `playback_time`.
    pub playback_time: f32,
    /// `blend_weight`.
    pub blend_weight: f32,
    /// `state_flags`.
    pub state_flags: u32,
}

/// C `PhysicsState`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PhysicsState {
    /// `force`.
    pub force: Vec3,
    /// `torque`.
    pub torque: Vec3,
    /// `is_grounded`.
    pub is_grounded: bool,
    /// `is_sleeping`.
    pub is_sleeping: bool,
    /// `mass`.
    pub mass: f32,
}

/// C `CustomStateData`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct CustomStateData {
    /// `data_type`.
    pub data_type: u32,
    /// `data_size`.
    pub data_size: u32,
    /// `data`.
    pub data: *mut c_void,
}

/// C `PredictionFrame`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct PredictionFrame {
    /// `frame_number`.
    pub frame_number: u32,
    /// `position`.
    pub position: Vec3,
    /// `velocity`.
    pub velocity: Vec3,
    /// `acceleration`.
    pub acceleration: Vec3,
    /// `rotation`.
    pub rotation: Quat,
    /// `angular_velocity`.
    pub angular_velocity: Vec3,
    /// `scale`.
    pub scale: Vec3,
    /// `health`.
    pub health: f32,
    /// `animation_state`.
    pub animation_state: AnimationState,
    /// `physics_state`.
    pub physics_state: PhysicsState,
    /// `custom_data[MAX_STATE_COMPONENTS]`.
    pub custom_data: [CustomStateData; MAX_STATE_COMPONENTS],
    /// `custom_data_count`.
    pub custom_data_count: u32,
    /// `timestamp`.
    pub timestamp: f32,
    /// `input_state`.
    pub input_state: *mut c_void,
    /// `input_size`.
    pub input_size: u32,
    /// `component_mask`.
    pub component_mask: u32,
    /// `is_confirmed`.
    pub is_confirmed: bool,
}

/// C `EntityPrediction`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct EntityPrediction {
    /// `entity_id`.
    pub entity_id: u32,
    /// `predicted_position`.
    pub predicted_position: Vec3,
    /// `predicted_velocity`.
    pub predicted_velocity: Vec3,
    /// `predicted_rotation`.
    pub predicted_rotation: Quat,
    /// `predicted_angular_velocity`.
    pub predicted_angular_velocity: Vec3,
    /// `predicted_scale`.
    pub predicted_scale: Vec3,
    /// `predicted_health`.
    pub predicted_health: f32,
    /// `predicted_animation`.
    pub predicted_animation: AnimationState,
    /// `predicted_physics`.
    pub predicted_physics: PhysicsState,
    /// `predicted_custom`.
    pub predicted_custom: [CustomStateData; MAX_STATE_COMPONENTS],
    /// `predicted_custom_count`.
    pub predicted_custom_count: u32,
    /// `server_position`.
    pub server_position: Vec3,
    /// `server_velocity`.
    pub server_velocity: Vec3,
    /// `server_rotation`.
    pub server_rotation: Quat,
    /// `server_angular_velocity`.
    pub server_angular_velocity: Vec3,
    /// `server_scale`.
    pub server_scale: Vec3,
    /// `server_health`.
    pub server_health: f32,
    /// `server_animation`.
    pub server_animation: AnimationState,
    /// `server_physics`.
    pub server_physics: PhysicsState,
    /// `server_custom`.
    pub server_custom: [CustomStateData; MAX_STATE_COMPONENTS],
    /// `server_custom_count`.
    pub server_custom_count: u32,
    /// `position_error`.
    pub position_error: f32,
    /// `rotation_error`.
    pub rotation_error: f32,
    /// `velocity_error`.
    pub velocity_error: f32,
    /// `health_error`.
    pub health_error: f32,
    /// `needs_reconciliation`.
    pub needs_reconciliation: bool,
    /// `last_confirmed_frame`.
    pub last_confirmed_frame: u32,
    /// `component_mask`.
    pub component_mask: u32,
}

/// C `ClientPrediction`.
#[repr(C)]
pub struct ClientPrediction {
    /// `history`.
    pub history: [PredictionFrame; MAX_PREDICTION_HISTORY],
    /// `head`.
    pub head: u32,
    /// `count`.
    pub count: u32,
    /// `last_acknowledged_frame`.
    pub last_acknowledged_frame: u32,
    /// `mispredicted`.
    pub mispredicted: bool,
    /// `entities`.
    pub entities: [EntityPrediction; MAX_ENTITIES],
    /// `entity_count`.
    pub entity_count: u32,
    /// `smoothed_position`.
    pub smoothed_position: Vec3,
    /// `smoothed_rotation`.
    pub smoothed_rotation: Quat,
    /// `target_position`.
    pub target_position: Vec3,
    /// `target_rotation`.
    pub target_rotation: Quat,
    /// `smoothing_time`.
    pub smoothing_time: f32,
    /// `rollback_buffer`.
    pub rollback_buffer: [PredictionFrame; ROLLBACK_BUFFER_SIZE],
    /// `rollback_head`.
    pub rollback_head: u32,
    /// `rtt`.
    pub rtt: f32,
    /// `packet_loss`.
    pub packet_loss: f32,
    /// `prediction_accuracy`.
    pub prediction_accuracy: f32,
    /// `enabled_components`.
    pub enabled_components: u32,
    /// `component_weights`.
    pub component_weights: [f32; MAX_STATE_COMPONENTS],
}

// The C layout on LP64 targets (Linux and macOS); the parity test asserts
// the same numbers on the C side.
const _: () = {
    assert!(size_of::<Vec3>() == 16 && size_of::<Quat>() == 16);
    assert!(size_of::<CVec3>() == 16 && size_of::<CQuat>() == 16);
    assert!(size_of::<AnimationState>() == 16);
    assert!(size_of::<PhysicsState>() == 48);
    assert!(offset_of!(PhysicsState, mass) == 36);
    assert!(size_of::<CustomStateData>() == 16);
    assert!(size_of::<PredictionFrame>() == 480);
    assert!(offset_of!(PredictionFrame, physics_state) == 144);
    assert!(offset_of!(PredictionFrame, custom_data) == 192);
    assert!(offset_of!(PredictionFrame, input_state) == 456);
    assert!(offset_of!(PredictionFrame, is_confirmed) == 472);
    assert!(size_of::<EntityPrediction>() == 896);
    assert!(offset_of!(EntityPrediction, server_position) == 448);
    assert!(offset_of!(EntityPrediction, server_custom_count) == 864);
    assert!(offset_of!(EntityPrediction, component_mask) == 892);
    assert!(size_of::<ClientPrediction>() == 963_792);
    assert!(offset_of!(ClientPrediction, entities) == 30_736);
    assert!(offset_of!(ClientPrediction, entity_count) == 948_240);
    assert!(offset_of!(ClientPrediction, rollback_buffer) == 948_336);
    assert!(offset_of!(ClientPrediction, component_weights) == 963_716);
};

// ---- value helpers (the C `impl_*` statics) ----

/// `(Vec3){x, y, z}`: the padding lane is zero.
const fn v3(x: f32, y: f32, z: f32) -> Vec3 {
    Vec3 { x, y, z, w: 0.0 }
}

/// `(Quat){.x = x, .y = y, .z = z, .w = w}`.
const fn quat(x: f32, y: f32, z: f32, w: f32) -> Quat {
    Quat { w, x, y, z }
}

/// The identity rotation.
const QUAT_IDENTITY: Quat = quat(0.0, 0.0, 0.0, 1.0);

/// `(PhysicsState){.mass = 1.0f}`: at rest, unit mass.
const DEFAULT_PHYSICS: PhysicsState = PhysicsState {
    force: v3(0.0, 0.0, 0.0),
    torque: v3(0.0, 0.0, 0.0),
    is_grounded: false,
    is_sleeping: false,
    mass: 1.0,
};

/// `(AnimationState){0, 0.0f, 1.0f, 0}`.
const DEFAULT_ANIMATION: AnimationState = AnimationState {
    clip_id: 0,
    playback_time: 0.0,
    blend_weight: 1.0,
    state_flags: 0,
};

const NO_CUSTOM: CustomStateData = CustomStateData {
    data_type: 0,
    data_size: 0,
    data: ptr::null_mut(),
};

fn from_c(v: CVec3) -> Vec3 {
    // SAFETY: every bit pattern is a valid [f32; 4]; `e` covers the union.
    let e = unsafe { v.e };
    Vec3 {
        x: e[0],
        y: e[1],
        z: e[2],
        w: e[3],
    }
}

fn to_c(v: Vec3) -> CVec3 {
    CVec3 {
        e: [v.x, v.y, v.z, v.w],
    }
}

fn quat_from_c(q: CQuat) -> Quat {
    Quat {
        w: q.w,
        x: q.x,
        y: q.y,
        z: q.z,
    }
}

fn quat_to_c(q: Quat) -> CQuat {
    CQuat {
        w: q.w,
        x: q.x,
        y: q.y,
        z: q.z,
    }
}

fn vec3_distance(a: &Vec3, b: &Vec3) -> f32 {
    let dx = a.x - b.x;
    let dy = a.y - b.y;
    let dz = a.z - b.z;
    (dx * dx + dy * dy + dz * dz).sqrt()
}

fn vec3_lerp(a: &Vec3, b: &Vec3, t: f32) -> Vec3 {
    // C leaves the padding lane of its local uninitialised; it is never read.
    v3(
        a.x + (b.x - a.x) * t,
        a.y + (b.y - a.y) * t,
        a.z + (b.z - a.z) * t,
    )
}

fn vec3_length(v: &Vec3) -> f32 {
    (v.x * v.x + v.y * v.y + v.z * v.z).sqrt()
}

fn vec3_normalize(v: &Vec3) -> Vec3 {
    let length = (v.x * v.x + v.y * v.y + v.z * v.z).sqrt();
    if length < 0.0001 {
        return *v;
    }
    let inv_length = 1.0 / length;
    v3(v.x * inv_length, v.y * inv_length, v.z * inv_length)
}

fn vec3_scale(v: &Vec3, scale: f32) -> Vec3 {
    v3(v.x * scale, v.y * scale, v.z * scale)
}

fn quat_multiply(a: &Quat, b: &Quat) -> Quat {
    Quat {
        x: a.x * b.w + a.w * b.x + a.y * b.z - a.z * b.y,
        y: a.y * b.w + a.w * b.y + a.z * b.x - a.x * b.z,
        z: a.z * b.w + a.w * b.z + a.x * b.y - a.y * b.x,
        w: a.w * b.w - a.x * b.x - a.y * b.y - a.z * b.z,
    }
}

fn quat_normalize(q: &Quat) -> Quat {
    let length = (q.x * q.x + q.y * q.y + q.z * q.z + q.w * q.w).sqrt();
    if length < 0.0001 {
        return *q;
    }
    let inv_length = 1.0 / length;
    quat(
        q.x * inv_length,
        q.y * inv_length,
        q.z * inv_length,
        q.w * inv_length,
    )
}

/// `sinf(x)` kept apart from the `cosf(x)` next to it. LLVM would otherwise
/// merge the pair into one `sincos` call, which on Apple platforms can round
/// differently from the separate calls C makes.
fn separate_sin(x: f32) -> f32 {
    core::hint::black_box(x).sin()
}

fn quat_from_axis_angle(axis: &Vec3, angle: f32) -> Quat {
    let half_angle = angle * 0.5;
    let sin_half = separate_sin(half_angle);
    let cos_half = half_angle.cos();
    quat(
        axis.x * sin_half,
        axis.y * sin_half,
        axis.z * sin_half,
        cos_half,
    )
}

fn quat_angle(a: &Quat, b: &Quat) -> f32 {
    let dot = a.x * b.x + a.y * b.y + a.z * b.z + a.w * b.w;
    // fmaxf(-1, fminf(1, dot)): a NaN operand yields the other one, as here.
    let dot = (-1.0f32).max(1.0f32.min(dot));
    dot.acos()
}

/// `(head - 1 - i) % MAX_PREDICTION_HISTORY`, newest first.
fn newest(head: u32, i: u32) -> usize {
    (head.wrapping_sub(1).wrapping_sub(i) % MAX_PREDICTION_HISTORY as u32) as usize
}

/// `(head - count + i) % MAX_PREDICTION_HISTORY`, oldest first.
fn oldest(head: u32, count: u32, i: u32) -> usize {
    (head.wrapping_sub(count).wrapping_add(i) % MAX_PREDICTION_HISTORY as u32) as usize
}

/// Frees `data` of the first `count` entries (at most 16, see the module
/// docs). Does not clear the pointers, like C.
unsafe fn free_custom(custom: *mut [CustomStateData; MAX_STATE_COMPONENTS], count: u32) {
    for j in 0..(count as usize).min(MAX_STATE_COMPONENTS) {
        // SAFETY: `custom` points at a live array.
        unsafe {
            let data = (*custom)[j].data;
            if !data.is_null() {
                free(data);
            }
        }
    }
}

// ---- internal lookups ----

unsafe fn get_prediction_frame(
    pred: *mut ClientPrediction,
    frame_number: u32,
) -> *mut PredictionFrame {
    // SAFETY: `pred` is a live system.
    unsafe {
        for i in 0..(*pred).count {
            let frame = &raw mut (*pred).history[newest((*pred).head, i)];
            if (*frame).frame_number == frame_number {
                return frame;
            }
        }
    }
    ptr::null_mut()
}

/// Finds the entity, or appends a new one while there is room.
unsafe fn get_entity_prediction(
    pred: *mut ClientPrediction,
    entity_id: u32,
) -> *mut EntityPrediction {
    // SAFETY: `pred` is a live system.
    unsafe {
        let count = (*pred).entity_count;
        for i in 0..count as usize {
            if (*pred).entities[i].entity_id == entity_id {
                return &raw mut (*pred).entities[i];
            }
        }
        if (count as usize) < MAX_ENTITIES {
            let e = &raw mut (*pred).entities[count as usize];
            (*pred).entity_count = count + 1;
            (*e).entity_id = entity_id;
            (*e).predicted_position = v3(0.0, 0.0, 0.0);
            (*e).predicted_velocity = v3(0.0, 0.0, 0.0);
            (*e).server_position = v3(0.0, 0.0, 0.0);
            (*e).server_velocity = v3(0.0, 0.0, 0.0);
            (*e).predicted_rotation = QUAT_IDENTITY;
            (*e).predicted_angular_velocity = v3(0.0, 0.0, 0.0);
            (*e).server_rotation = QUAT_IDENTITY;
            (*e).server_angular_velocity = v3(0.0, 0.0, 0.0);
            (*e).predicted_scale = v3(1.0, 1.0, 1.0);
            (*e).server_scale = v3(1.0, 1.0, 1.0);
            (*e).predicted_health = 100.0;
            (*e).server_health = 100.0;
            (*e).predicted_animation = DEFAULT_ANIMATION;
            (*e).server_animation = DEFAULT_ANIMATION;
            (*e).predicted_physics = DEFAULT_PHYSICS;
            (*e).server_physics = DEFAULT_PHYSICS;
            (*e).predicted_custom_count = 0;
            (*e).server_custom_count = 0;
            (*e).predicted_custom = [NO_CUSTOM; MAX_STATE_COMPONENTS];
            (*e).server_custom = [NO_CUSTOM; MAX_STATE_COMPONENTS];
            (*e).position_error = 0.0;
            (*e).rotation_error = 0.0;
            (*e).velocity_error = 0.0;
            (*e).health_error = 0.0;
            (*e).needs_reconciliation = false;
            (*e).last_confirmed_frame = 0;
            (*e).component_mask = 0xFFFF;
            return e;
        }
    }
    ptr::null_mut()
}

/// The weighted error over the enabled components, as both
/// `prediction_reconcile_full_state` and `prediction_get_entity_accuracy`
/// compute it.
unsafe fn weighted_error(
    pred: *const ClientPrediction,
    pos: f32,
    rot: f32,
    vel: f32,
    health: f32,
) -> f32 {
    // SAFETY: `pred` is a live system.
    let (enabled, w) = unsafe { ((*pred).enabled_components, (*pred).component_weights) };
    let mut total_error = 0.0f32;
    let mut weight_sum = 0.0f32;
    if enabled & STATE_COMPONENT_POSITION != 0 {
        total_error += pos * w[0];
        weight_sum += w[0];
    }
    if enabled & STATE_COMPONENT_ROTATION != 0 {
        total_error += rot * w[2];
        weight_sum += w[2];
    }
    if enabled & STATE_COMPONENT_VELOCITY != 0 {
        total_error += vel * w[1];
        weight_sum += w[1];
    }
    if enabled & STATE_COMPONENT_HEALTH != 0 {
        total_error += health * w[5];
        weight_sum += w[5];
    }
    if weight_sum > 0.0 {
        total_error /= weight_sum;
    }
    total_error
}

// ---- exports ----

/// `ClientPrediction *prediction_create(void)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn prediction_create() -> *mut ClientPrediction {
    // SAFETY: a zeroed ClientPrediction is valid (null pointers, false,
    // zero); the fields C sets explicitly are set below.
    unsafe {
        let pred = calloc(1, size_of::<ClientPrediction>()).cast::<ClientPrediction>();
        if pred.is_null() {
            clog!(ERROR, c"Failed to allocate client prediction");
            return ptr::null_mut();
        }
        (*pred).rtt = 0.1;
        (*pred).packet_loss = 0.0;
        (*pred).prediction_accuracy = 1.0;
        (*pred).smoothed_position = v3(0.0, 0.0, 0.0);
        (*pred).smoothed_rotation = QUAT_IDENTITY;
        (*pred).target_position = v3(0.0, 0.0, 0.0);
        (*pred).target_rotation = QUAT_IDENTITY;
        (*pred).smoothing_time = 0.0;
        (*pred).enabled_components = 0xFFFF;
        (*pred).component_weights = [1.0; MAX_STATE_COMPONENTS];
        clog!(INFO, c"Enhanced client prediction system created");
        pred
    }
}

/// `void prediction_destroy(ClientPrediction *pred)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn prediction_destroy(pred: *mut ClientPrediction) {
    if pred.is_null() {
        return;
    }
    // SAFETY: `pred` came from prediction_create; every non-null pointer in
    // it was allocated with malloc (or handed over by the caller, as in C).
    unsafe {
        for i in 0..MAX_PREDICTION_HISTORY {
            let frame = &raw mut (*pred).history[i];
            if !(*frame).input_state.is_null() {
                free((*frame).input_state);
            }
            free_custom(&raw mut (*frame).custom_data, (*frame).custom_data_count);
        }
        for i in 0..(*pred).entity_count as usize {
            let e = &raw mut (*pred).entities[i];
            free_custom(&raw mut (*e).predicted_custom, (*e).predicted_custom_count);
            free_custom(&raw mut (*e).server_custom, (*e).server_custom_count);
        }
        for i in 0..ROLLBACK_BUFFER_SIZE {
            let input = (*pred).rollback_buffer[i].input_state;
            if !input.is_null() {
                free(input);
            }
        }
        free(pred.cast());
    }
    clog!(INFO, c"Enhanced client prediction system destroyed");
}

/// `void prediction_add_frame(ClientPrediction *, u32 frame, Vec3 pos, Vec3 vel)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn prediction_add_frame(
    pred: *mut ClientPrediction,
    frame: u32,
    pos: CVec3,
    vel: CVec3,
) {
    if pred.is_null() {
        return;
    }
    let (pos, vel) = (from_c(pos), from_c(vel));
    // SAFETY: `pred` is a live system.
    unsafe {
        let slot = &raw mut (*pred).history[(*pred).head as usize % MAX_PREDICTION_HISTORY];
        if !(*slot).input_state.is_null() {
            free((*slot).input_state);
            (*slot).input_state = ptr::null_mut();
        }
        (*slot).frame_number = frame;
        (*slot).position = pos;
        (*slot).velocity = vel;
        (*slot).acceleration = v3(0.0, 0.0, 0.0);
        (*slot).timestamp = 0.0;
        (*slot).input_state = ptr::null_mut();
        (*slot).is_confirmed = false;
        (*pred).head = (*pred).head.wrapping_add(1);
        if ((*pred).count as usize) < MAX_PREDICTION_HISTORY {
            (*pred).count += 1;
        }
    }
    clog!(
        DEBUG,
        c"Added prediction frame %u at position (%.2f, %.2f, %.2f)",
        frame as c_uint,
        f64::from(pos.x),
        f64::from(pos.y),
        f64::from(pos.z),
    );
}

/// `void prediction_add_frame_with_input(ClientPrediction *, u32, Vec3, Vec3, void *input, u32 size)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn prediction_add_frame_with_input(
    pred: *mut ClientPrediction,
    frame: u32,
    pos: CVec3,
    vel: CVec3,
    input_state: *mut c_void,
    input_size: u32,
) {
    if pred.is_null() {
        return;
    }
    // SAFETY: `pred` is a live system; `input_state` holds `input_size`
    // bytes when non-null.
    unsafe {
        let slot = &raw mut (*pred).history[(*pred).head as usize % MAX_PREDICTION_HISTORY];
        if !(*slot).input_state.is_null() {
            free((*slot).input_state);
        }
        (*slot).frame_number = frame;
        (*slot).position = from_c(pos);
        (*slot).velocity = from_c(vel);
        (*slot).acceleration = v3(0.0, 0.0, 0.0);
        (*slot).timestamp = 0.0;
        (*slot).is_confirmed = false;
        if !input_state.is_null() && input_size > 0 {
            let copy = malloc(input_size as usize);
            (*slot).input_state = copy;
            if copy.is_null() {
                (*slot).input_size = 0;
            } else {
                ptr::copy_nonoverlapping(
                    input_state.cast::<u8>(),
                    copy.cast::<u8>(),
                    input_size as usize,
                );
                (*slot).input_size = input_size;
            }
        } else {
            (*slot).input_state = ptr::null_mut();
            (*slot).input_size = 0;
        }
        (*pred).head = (*pred).head.wrapping_add(1);
        if ((*pred).count as usize) < MAX_PREDICTION_HISTORY {
            (*pred).count += 1;
        }
    }
}

/// Semi-implicit Euler, stored on the entity.
unsafe fn predict_position(
    pred: *mut ClientPrediction,
    entity_id: u32,
    current_pos: Vec3,
    current_vel: Vec3,
    current_acc: Vec3,
    delta_time: f32,
) -> Vec3 {
    // SAFETY: `pred` is a live system.
    unsafe {
        let e = get_entity_prediction(pred, entity_id);
        if e.is_null() {
            return current_pos;
        }
        let mut new_vel = current_vel;
        new_vel.x += current_acc.x * delta_time;
        new_vel.y += current_acc.y * delta_time;
        new_vel.z += current_acc.z * delta_time;
        let mut new_pos = current_pos;
        new_pos.x += new_vel.x * delta_time;
        new_pos.y += new_vel.y * delta_time;
        new_pos.z += new_vel.z * delta_time;
        (*e).predicted_position = new_pos;
        (*e).predicted_velocity = new_vel;
        new_pos
    }
}

/// `Vec3 prediction_predict_position(ClientPrediction *, u32, Vec3 pos, Vec3 vel, Vec3 acc, f32 dt)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn prediction_predict_position(
    pred: *mut ClientPrediction,
    entity_id: u32,
    current_pos: CVec3,
    current_vel: CVec3,
    current_acc: CVec3,
    delta_time: f32,
) -> CVec3 {
    if pred.is_null() {
        return current_pos;
    }
    // SAFETY: `pred` is a live system.
    let p = unsafe {
        predict_position(
            pred,
            entity_id,
            from_c(current_pos),
            from_c(current_vel),
            from_c(current_acc),
            delta_time,
        )
    };
    to_c(p)
}

/// `Quat prediction_predict_rotation(ClientPrediction *, u32, Quat rot, Vec3 angular_vel, f32 dt)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn prediction_predict_rotation(
    pred: *mut ClientPrediction,
    entity_id: u32,
    current_rot: CQuat,
    angular_vel: CVec3,
    delta_time: f32,
) -> CQuat {
    if pred.is_null() {
        return current_rot;
    }
    // SAFETY: `pred` is a live system.
    unsafe {
        let e = get_entity_prediction(pred, entity_id);
        if e.is_null() {
            return current_rot;
        }
        let angular_vel = from_c(angular_vel);
        let mut predicted_rot = quat_from_c(current_rot);
        let angle = vec3_length(&angular_vel) * delta_time;
        if angle > 0.0 {
            let axis = vec3_normalize(&angular_vel);
            let rotation_delta = quat_from_axis_angle(&axis, angle);
            predicted_rot = quat_multiply(&predicted_rot, &rotation_delta);
        }
        predicted_rot = quat_normalize(&predicted_rot);
        (*e).predicted_rotation = predicted_rot;
        quat_to_c(predicted_rot)
    }
}

/// `void prediction_predict_full_state(ClientPrediction *, u32, const PredictionFrame *current, f32 dt, PredictionFrame *predicted)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn prediction_predict_full_state(
    pred: *mut ClientPrediction,
    entity_id: u32,
    current_state: *const PredictionFrame,
    delta_time: f32,
    predicted_state: *mut PredictionFrame,
) {
    if pred.is_null() || current_state.is_null() || predicted_state.is_null() {
        return;
    }
    // SAFETY: live system and frames. The two frames may be the same frame;
    // every access goes through the raw pointers in the C order.
    unsafe {
        let e = get_entity_prediction(pred, entity_id);
        if e.is_null() {
            return;
        }
        let (cur, out) = (current_state, predicted_state);
        out.write(cur.read());
        (*out).frame_number = (*out).frame_number.wrapping_add(1);
        (*out).timestamp += delta_time;

        let enabled = (*pred).enabled_components;
        if enabled & STATE_COMPONENT_POSITION != 0 {
            let mut acceleration = (*cur).physics_state.force;
            if (*cur).physics_state.mass > 0.0 {
                acceleration = vec3_scale(&acceleration, 1.0 / (*cur).physics_state.mass);
            }
            let mut new_vel = (*cur).velocity;
            new_vel.x += acceleration.x * delta_time;
            new_vel.y += acceleration.y * delta_time;
            new_vel.z += acceleration.z * delta_time;
            (*out).position.x += new_vel.x * delta_time;
            (*out).position.y += new_vel.y * delta_time;
            (*out).position.z += new_vel.z * delta_time;
            (*out).velocity = new_vel;
        }
        if enabled & STATE_COMPONENT_ROTATION != 0 {
            let angle = vec3_length(&(*cur).angular_velocity) * delta_time;
            if angle > 0.0 {
                let axis = vec3_normalize(&(*cur).angular_velocity);
                let rotation_delta = quat_from_axis_angle(&axis, angle);
                (*out).rotation = quat_multiply(&(*cur).rotation, &rotation_delta);
                (*out).rotation = quat_normalize(&(*out).rotation);
            }
        }
        if enabled & STATE_COMPONENT_ANIMATION_STATE != 0 {
            (*out).animation_state.playback_time += delta_time;
        }

        (*e).predicted_position = (*out).position;
        (*e).predicted_velocity = (*out).velocity;
        (*e).predicted_rotation = (*out).rotation;
        (*e).predicted_angular_velocity = (*out).angular_velocity;
        (*e).predicted_scale = (*out).scale;
        (*e).predicted_health = (*out).health;
        (*e).predicted_animation = (*out).animation_state;
        (*e).predicted_physics = (*out).physics_state;
    }
}

/// `void prediction_reconcile_full_state(ClientPrediction *, u32, u32 confirmed_frame, const PredictionFrame *server)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn prediction_reconcile_full_state(
    pred: *mut ClientPrediction,
    entity_id: u32,
    confirmed_frame: u32,
    server_state: *const PredictionFrame,
) {
    if pred.is_null() || server_state.is_null() {
        return;
    }
    // SAFETY: live system and frame.
    unsafe {
        let e = get_entity_prediction(pred, entity_id);
        if e.is_null() {
            return;
        }
        let s = server_state;
        (*e).server_position = (*s).position;
        (*e).server_velocity = (*s).velocity;
        (*e).server_rotation = (*s).rotation;
        (*e).server_angular_velocity = (*s).angular_velocity;
        (*e).server_scale = (*s).scale;
        (*e).server_health = (*s).health;
        (*e).server_animation = (*s).animation_state;
        (*e).server_physics = (*s).physics_state;
        (*e).server_custom_count = (*s).custom_data_count;
        for i in 0..((*s).custom_data_count as usize).min(MAX_STATE_COMPONENTS) {
            (*e).server_custom[i] = (*s).custom_data[i];
        }
        (*e).last_confirmed_frame = confirmed_frame;

        let position_error = vec3_distance(&(*e).predicted_position, &(*s).position);
        let rotation_error = quat_angle(&(*e).predicted_rotation, &(*s).rotation);
        let velocity_error = vec3_distance(&(*e).predicted_velocity, &(*s).velocity);
        let health_error = ((*e).predicted_health - (*s).health).abs();
        (*e).position_error = position_error;
        (*e).rotation_error = rotation_error;
        (*e).velocity_error = velocity_error;
        (*e).health_error = health_error;

        let total_error = weighted_error(
            pred,
            position_error,
            rotation_error,
            velocity_error,
            health_error,
        );
        if total_error > RECONCILIATION_THRESHOLD {
            (*e).needs_reconciliation = true;
            (*pred).mispredicted = true;
            clog!(
                DEBUG,
                c"Multi-component prediction error %.3f for entity %u, triggering reconciliation",
                f64::from(total_error),
                entity_id as c_uint,
            );
            prediction_rollback_and_replay_full_state(pred, entity_id, confirmed_frame);
        } else {
            (*e).needs_reconciliation = false;
            (*pred).target_position = (*s).position;
            (*pred).target_rotation = (*s).rotation;
            (*pred).smoothing_time = 0.0;
        }

        let accuracy = 1.0 - (total_error / 10.0).min(1.0);
        (*pred).prediction_accuracy = ((*pred).prediction_accuracy * 0.9) + (accuracy * 0.1);
    }
}

/// `void prediction_rollback_and_replay(ClientPrediction *, u32 entity_id, u32 confirmed_frame)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn prediction_rollback_and_replay(
    pred: *mut ClientPrediction,
    entity_id: u32,
    confirmed_frame: u32,
) {
    if pred.is_null() {
        return;
    }
    // SAFETY: live system.
    unsafe {
        let e = get_entity_prediction(pred, entity_id);
        if e.is_null() {
            return;
        }
        if get_prediction_frame(pred, confirmed_frame).is_null() {
            clog!(
                ERROR,
                c"Cannot find confirmed frame %u for rollback",
                confirmed_frame as c_uint
            );
            return;
        }
        (*e).predicted_position = (*e).server_position;
        (*e).predicted_velocity = (*e).server_velocity;
        for i in 0..(*pred).count {
            let frame = &raw mut (*pred).history[newest((*pred).head, i)];
            if (*frame).frame_number > confirmed_frame && !(*frame).is_confirmed {
                let new_pos = predict_position(
                    pred,
                    entity_id,
                    (*e).predicted_position,
                    (*e).predicted_velocity,
                    (*frame).acceleration,
                    REPLAY_STEP,
                );
                (*frame).position = new_pos;
            }
        }
    }
    clog!(
        DEBUG,
        c"Rollback and replay completed for entity %u",
        entity_id as c_uint
    );
}

/// `void prediction_update_smoothing(ClientPrediction *, f32 dt)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn prediction_update_smoothing(pred: *mut ClientPrediction, delta_time: f32) {
    if pred.is_null() {
        return;
    }
    // SAFETY: live system.
    unsafe {
        if (*pred).mispredicted {
            (*pred).smoothing_time += delta_time;
            let t = ((*pred).smoothing_time / 0.2).min(1.0);
            (*pred).smoothed_position =
                vec3_lerp(&(*pred).smoothed_position, &(*pred).target_position, t);
            if t >= 1.0 {
                (*pred).mispredicted = false;
                (*pred).smoothed_position = (*pred).target_position;
            }
        } else {
            (*pred).smoothed_position = (*pred).target_position;
        }
    }
}

/// `Vec3 prediction_get_smoothed_position(ClientPrediction *, u32 entity_id)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn prediction_get_smoothed_position(
    pred: *mut ClientPrediction,
    entity_id: u32,
) -> CVec3 {
    if pred.is_null() {
        return to_c(v3(0.0, 0.0, 0.0));
    }
    // SAFETY: live system.
    unsafe {
        let e = get_entity_prediction(pred, entity_id);
        if e.is_null() {
            return to_c(v3(0.0, 0.0, 0.0));
        }
        to_c(if (*pred).mispredicted {
            (*pred).smoothed_position
        } else {
            (*e).predicted_position
        })
    }
}

/// `void prediction_set_network_quality(ClientPrediction *, f32 rtt, f32 packet_loss)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn prediction_set_network_quality(
    pred: *mut ClientPrediction,
    rtt: f32,
    packet_loss: f32,
) {
    if pred.is_null() {
        return;
    }
    // SAFETY: live system.
    unsafe {
        (*pred).rtt = rtt;
        (*pred).packet_loss = packet_loss;
    }
    if rtt > 0.2 || packet_loss > 0.1 {
        clog!(
            DEBUG,
            c"Poor network quality detected (RTT: %.3f, Loss: %.3f)",
            f64::from(rtt),
            f64::from(packet_loss),
        );
    }
}

/// `void prediction_get_stats(ClientPrediction *, f32 *accuracy, f32 *rtt, f32 *packet_loss, u32 *mispredictions)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn prediction_get_stats(
    pred: *mut ClientPrediction,
    accuracy: *mut f32,
    rtt: *mut f32,
    packet_loss: *mut f32,
    mispredictions: *mut u32,
) {
    if pred.is_null() {
        return;
    }
    // SAFETY: live system; each out-pointer is null or writable.
    unsafe {
        if !accuracy.is_null() {
            *accuracy = (*pred).prediction_accuracy;
        }
        if !rtt.is_null() {
            *rtt = (*pred).rtt;
        }
        if !packet_loss.is_null() {
            *packet_loss = (*pred).packet_loss;
        }
        if !mispredictions.is_null() {
            *mispredictions = u32::from((*pred).mispredicted);
        }
    }
}

/// `void prediction_clear_history(ClientPrediction *)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn prediction_clear_history(pred: *mut ClientPrediction) {
    if pred.is_null() {
        return;
    }
    // SAFETY: live system.
    unsafe {
        for i in 0..MAX_PREDICTION_HISTORY {
            let slot = &raw mut (*pred).history[i];
            if !(*slot).input_state.is_null() {
                free((*slot).input_state);
                (*slot).input_state = ptr::null_mut();
            }
        }
        (*pred).head = 0;
        (*pred).count = 0;
        (*pred).last_acknowledged_frame = 0;
        (*pred).mispredicted = false;
    }
    clog!(INFO, c"Prediction history cleared");
}

/// `void prediction_reconcile(ClientPrediction *, u32 entity_id, u32 confirmed_frame, Vec3 server_pos, Vec3 server_vel)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn prediction_reconcile(
    pred: *mut ClientPrediction,
    entity_id: u32,
    confirmed_frame: u32,
    server_pos: CVec3,
    server_vel: CVec3,
) {
    if pred.is_null() {
        return;
    }
    // SAFETY: an all-zero PredictionFrame is valid (`= {0}` in C); `pred`
    // is a live system.
    unsafe {
        let mut server_state: PredictionFrame = core::mem::zeroed();
        server_state.frame_number = confirmed_frame;
        server_state.position = from_c(server_pos);
        server_state.velocity = from_c(server_vel);
        server_state.scale = v3(1.0, 1.0, 1.0);
        server_state.health = 100.0;
        server_state.component_mask = STATE_COMPONENT_POSITION | STATE_COMPONENT_VELOCITY;
        prediction_reconcile_full_state(pred, entity_id, confirmed_frame, &raw const server_state);
    }
}

/// `bool prediction_get_frame(ClientPrediction *, u32 frame, PredictionFrame *out)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn prediction_get_frame(
    pred: *mut ClientPrediction,
    frame: u32,
    out_frame: *mut PredictionFrame,
) -> bool {
    if pred.is_null() || out_frame.is_null() {
        return false;
    }
    // SAFETY: live system; `out_frame` is writable.
    unsafe {
        let (head, count) = ((*pred).head, (*pred).count);
        for i in 0..count {
            let slot = &raw const (*pred).history[oldest(head, count, i)];
            if (*slot).frame_number == frame {
                out_frame.write(slot.read());
                return true;
            }
        }
    }
    false
}

/// `Vec3 prediction_get_current_position(ClientPrediction *)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn prediction_get_current_position(pred: *mut ClientPrediction) -> CVec3 {
    // SAFETY: live system or null.
    unsafe {
        if pred.is_null() || (*pred).count == 0 {
            return to_c(v3(0.0, 0.0, 0.0));
        }
        to_c((*pred).history[newest((*pred).head, 0)].position)
    }
}

/// `Vec3 prediction_get_current_velocity(ClientPrediction *)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn prediction_get_current_velocity(pred: *mut ClientPrediction) -> CVec3 {
    // SAFETY: live system or null.
    unsafe {
        if pred.is_null() || (*pred).count == 0 {
            return to_c(v3(0.0, 0.0, 0.0));
        }
        to_c((*pred).history[newest((*pred).head, 0)].velocity)
    }
}

/// `bool prediction_was_mispredicted(ClientPrediction *)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn prediction_was_mispredicted(pred: *mut ClientPrediction) -> bool {
    // SAFETY: live system or null.
    !pred.is_null() && unsafe { (*pred).mispredicted }
}

/// `u32 prediction_get_last_acknowledged_frame(ClientPrediction *)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn prediction_get_last_acknowledged_frame(
    pred: *mut ClientPrediction,
) -> u32 {
    if pred.is_null() {
        return 0;
    }
    // SAFETY: live system.
    unsafe { (*pred).last_acknowledged_frame }
}

/// `void prediction_clear_old_frames(ClientPrediction *, u32 before_frame)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn prediction_clear_old_frames(
    pred: *mut ClientPrediction,
    before_frame: u32,
) {
    if pred.is_null() {
        return;
    }
    let mut removed = 0u32;
    // SAFETY: live system.
    unsafe {
        let (head, count) = ((*pred).head, (*pred).count);
        for i in 0..count {
            let slot = &raw mut (*pred).history[oldest(head, count, i)];
            if (*slot).frame_number < before_frame {
                if !(*slot).input_state.is_null() {
                    free((*slot).input_state);
                    (*slot).input_state = ptr::null_mut();
                }
                removed += 1;
            } else {
                break;
            }
        }
        if removed > 0 {
            (*pred).count -= removed;
        }
    }
    if removed > 0 {
        clog!(
            DEBUG,
            c"Cleared %u old prediction frames",
            removed as c_uint
        );
    }
}

/// `void prediction_enable_components(ClientPrediction *, u32 mask)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn prediction_enable_components(
    pred: *mut ClientPrediction,
    component_mask: u32,
) {
    if !pred.is_null() {
        // SAFETY: live system.
        unsafe { (*pred).enabled_components = component_mask };
    }
}

/// `void prediction_set_component_weight(ClientPrediction *, u32 component, f32 weight)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn prediction_set_component_weight(
    pred: *mut ClientPrediction,
    component_id: u32,
    weight: f32,
) {
    if pred.is_null() || component_id as usize >= MAX_STATE_COMPONENTS {
        return;
    }
    // SAFETY: live system.
    unsafe { (*pred).component_weights[component_id as usize] = weight };
}

/// `void prediction_get_entity_state(ClientPrediction *, u32 entity_id, PredictionFrame *state)`:
/// the entity's server state.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn prediction_get_entity_state(
    pred: *mut ClientPrediction,
    entity_id: u32,
    state: *mut PredictionFrame,
) {
    if pred.is_null() || state.is_null() {
        return;
    }
    // SAFETY: live system; `state` is writable.
    unsafe {
        let e = get_entity_prediction(pred, entity_id);
        if e.is_null() {
            ptr::write_bytes(state, 0, 1);
            return;
        }
        (*state).position = (*e).server_position;
        (*state).velocity = (*e).server_velocity;
        (*state).rotation = (*e).server_rotation;
        (*state).angular_velocity = (*e).server_angular_velocity;
        (*state).scale = (*e).server_scale;
        (*state).health = (*e).server_health;
        (*state).animation_state = (*e).server_animation;
        (*state).physics_state = (*e).server_physics;
        (*state).custom_data_count = (*e).server_custom_count;
        for i in 0..((*e).server_custom_count as usize).min(MAX_STATE_COMPONENTS) {
            (*state).custom_data[i] = (*e).server_custom[i];
        }
        (*state).component_mask = (*e).component_mask;
    }
}

/// `void prediction_get_entity_errors(ClientPrediction *, u32, f32 *pos, f32 *rot, f32 *vel, f32 *health)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn prediction_get_entity_errors(
    pred: *mut ClientPrediction,
    entity_id: u32,
    pos_error: *mut f32,
    rot_error: *mut f32,
    vel_error: *mut f32,
    health_error: *mut f32,
) {
    if pred.is_null() {
        return;
    }
    // SAFETY: live system; each out-pointer is null or writable.
    unsafe {
        let e = get_entity_prediction(pred, entity_id);
        let values = if e.is_null() {
            [0.0; 4]
        } else {
            [
                (*e).position_error,
                (*e).rotation_error,
                (*e).velocity_error,
                (*e).health_error,
            ]
        };
        for (out, value) in [pos_error, rot_error, vel_error, health_error]
            .into_iter()
            .zip(values)
        {
            if !out.is_null() {
                *out = value;
            }
        }
    }
}

/// `f32 prediction_get_entity_accuracy(ClientPrediction *, u32 entity_id)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn prediction_get_entity_accuracy(
    pred: *mut ClientPrediction,
    entity_id: u32,
) -> f32 {
    if pred.is_null() {
        return 0.0;
    }
    // SAFETY: live system.
    unsafe {
        let e = get_entity_prediction(pred, entity_id);
        if e.is_null() {
            return 0.0;
        }
        let total_error = weighted_error(
            pred,
            (*e).position_error,
            (*e).rotation_error,
            (*e).velocity_error,
            (*e).health_error,
        );
        1.0 - (total_error / 10.0).min(1.0)
    }
}

/// `void prediction_add_enhanced_frame(ClientPrediction *, const PredictionFrame *frame)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn prediction_add_enhanced_frame(
    pred: *mut ClientPrediction,
    frame: *const PredictionFrame,
) {
    if pred.is_null() || frame.is_null() {
        return;
    }
    // SAFETY: live system and frame; the frame's pointers hold the sizes it
    // states.
    unsafe {
        let slot = &raw mut (*pred).history[(*pred).head as usize % MAX_PREDICTION_HISTORY];
        if !(*slot).input_state.is_null() {
            free((*slot).input_state);
            (*slot).input_state = ptr::null_mut();
        }
        free_custom(&raw mut (*slot).custom_data, (*slot).custom_data_count);

        slot.write(frame.read());

        if !(*frame).input_state.is_null() && (*frame).input_size > 0 {
            let copy = malloc((*frame).input_size as usize);
            (*slot).input_state = copy;
            if copy.is_null() {
                (*slot).input_size = 0;
            } else {
                ptr::copy_nonoverlapping(
                    (*frame).input_state.cast::<u8>(),
                    copy.cast::<u8>(),
                    (*frame).input_size as usize,
                );
                (*slot).input_size = (*frame).input_size;
            }
        }

        for i in 0..((*frame).custom_data_count as usize).min(MAX_STATE_COMPONENTS) {
            let src = (*frame).custom_data[i];
            if !src.data.is_null() && src.data_size > 0 {
                let dst = &raw mut (*slot).custom_data[i];
                (*dst).data_type = src.data_type;
                (*dst).data_size = src.data_size;
                let copy = malloc(src.data_size as usize);
                (*dst).data = copy;
                if !copy.is_null() {
                    ptr::copy_nonoverlapping(
                        src.data.cast::<u8>(),
                        copy.cast::<u8>(),
                        src.data_size as usize,
                    );
                }
            }
        }

        (*pred).head = (*pred).head.wrapping_add(1);
        if ((*pred).count as usize) < MAX_PREDICTION_HISTORY {
            (*pred).count += 1;
        }

        clog!(
            DEBUG,
            c"Added enhanced prediction frame %u with %u components",
            (*frame).frame_number as c_uint,
            (*frame).component_mask.count_ones() as c_uint,
        );
    }
}

/// `void prediction_rollback_and_replay_full_state(ClientPrediction *, u32 entity_id, u32 confirmed_frame)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn prediction_rollback_and_replay_full_state(
    pred: *mut ClientPrediction,
    entity_id: u32,
    confirmed_frame: u32,
) {
    if pred.is_null() {
        return;
    }
    // SAFETY: live system.
    unsafe {
        let e = get_entity_prediction(pred, entity_id);
        if e.is_null() {
            return;
        }
        if get_prediction_frame(pred, confirmed_frame).is_null() {
            clog!(
                ERROR,
                c"Cannot find confirmed frame %u for rollback",
                confirmed_frame as c_uint
            );
            return;
        }
        (*e).predicted_position = (*e).server_position;
        (*e).predicted_velocity = (*e).server_velocity;
        (*e).predicted_rotation = (*e).server_rotation;
        (*e).predicted_angular_velocity = (*e).server_angular_velocity;
        (*e).predicted_scale = (*e).server_scale;
        (*e).predicted_health = (*e).server_health;
        (*e).predicted_animation = (*e).server_animation;
        (*e).predicted_physics = (*e).server_physics;
        (*e).predicted_custom_count = (*e).server_custom_count;
        for i in 0..((*e).server_custom_count as usize).min(MAX_STATE_COMPONENTS) {
            (*e).predicted_custom[i] = (*e).server_custom[i];
        }

        for i in 0..(*pred).count {
            let frame = &raw mut (*pred).history[newest((*pred).head, i)];
            if (*frame).frame_number > confirmed_frame && !(*frame).is_confirmed {
                let mut next_state: PredictionFrame = core::mem::zeroed();
                prediction_predict_full_state(
                    pred,
                    entity_id,
                    frame,
                    REPLAY_STEP,
                    &raw mut next_state,
                );
                (*frame).position = next_state.position;
                (*frame).velocity = next_state.velocity;
                (*frame).rotation = next_state.rotation;
                (*frame).angular_velocity = next_state.angular_velocity;
                (*frame).scale = next_state.scale;
                (*frame).health = next_state.health;
                (*frame).animation_state = next_state.animation_state;
                (*frame).physics_state = next_state.physics_state;
                (*frame).custom_data_count = next_state.custom_data_count;
                let n = (next_state.custom_data_count as usize).min(MAX_STATE_COMPONENTS);
                (&mut (*frame).custom_data)[..n].copy_from_slice(&next_state.custom_data[..n]);
            }
        }
    }
    clog!(
        DEBUG,
        c"Full state rollback and replay completed for entity %u",
        entity_id as c_uint
    );
}

/// `u32 prediction_get_frames_to_resimulate(ClientPrediction *, PredictionFrame *frames, u32 max_frames)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn prediction_get_frames_to_resimulate(
    pred: *mut ClientPrediction,
    frames: *mut PredictionFrame,
    max_frames: u32,
) -> u32 {
    if pred.is_null() || frames.is_null() || max_frames == 0 {
        return 0;
    }
    let mut count = 0u32;
    // SAFETY: live system; `frames` holds `max_frames` frames.
    unsafe {
        let (head, n) = ((*pred).head, (*pred).count);
        let mut i = 0;
        while i < n && count < max_frames {
            let slot = &raw const (*pred).history[oldest(head, n, i)];
            if (*slot).frame_number > (*pred).last_acknowledged_frame {
                frames.add(count as usize).write(slot.read());
                count += 1;
            }
            i += 1;
        }
    }
    count
}

#[cfg(test)]
mod tests;
