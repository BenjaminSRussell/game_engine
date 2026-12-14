//! `mass_system.c`: storage, spawning, targets and the per-frame update.
//!
//! The C file keeps one static context: three buffers sized at
//! `mass_system_init` and a bump-allocated `count`. Here the context lives in
//! a `Mutex`, and each buffer is a `Vec` reserved to the full capacity up
//! front and pushed on spawn, so its length is always `count` and it never
//! reallocates: pointers from `mass_entity_get_transform` stay valid until
//! the next `mass_system_init` or `mass_system_shutdown`, as in C.
//!
//! The update keeps the C operation order (the inline `vec3_*` helpers from
//! `vec3_ops.h`), so results match the C code bit for bit when that is built
//! with `-ffp-contract=off`.
//!
//! Deliberate differences from C:
//! - `mass_system_init` on a live system frees the old buffers; C leaked them.
//!   Either way, pointers handed out before stop being meaningful.
//! - If the buffers cannot be allocated, the system stays empty with capacity
//!   0, so `mass_entity_spawn` reports full. C kept the requested capacity
//!   with NULL buffers and crashed on the first spawn.

use std::sync::{Mutex, MutexGuard};

use engine_math::ffi::{CQuat, CVec3};
use engine_math::{Quat, Vec3};

/// C `MassEntity`: an index into the mass buffers.
pub type MassEntity = u32;

/// What `mass_entity_spawn` returns when the system is full.
pub const MASS_ENTITY_INVALID: MassEntity = 0xFFFF_FFFF;

/// C `MassFragment_Transform`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct MassFragmentTransform {
    /// `position`.
    pub position: CVec3,
    /// `rotation`.
    pub rotation: CQuat,
    /// `velocity`.
    pub velocity: CVec3,
    /// `scale`.
    pub scale: f32,
}

/// C `MassFragment_Movement`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct MassFragmentMovement {
    /// `move_speed`, in metres per second.
    pub move_speed: f32,
    /// `target_location`.
    pub target_location: CVec3,
    /// `avoidance_radius` (stored, not used by the update yet).
    pub avoidance_radius: f32,
}

// Layout must match src/engine/include/ecs/mass_system.h.
const _: () = {
    assert!(size_of::<MassFragmentTransform>() == 64);
    assert!(align_of::<MassFragmentTransform>() == 16);
    assert!(core::mem::offset_of!(MassFragmentTransform, rotation) == 16);
    assert!(core::mem::offset_of!(MassFragmentTransform, velocity) == 32);
    assert!(core::mem::offset_of!(MassFragmentTransform, scale) == 48);
    assert!(size_of::<MassFragmentMovement>() == 48);
    assert!(align_of::<MassFragmentMovement>() == 16);
    assert!(core::mem::offset_of!(MassFragmentMovement, target_location) == 16);
    assert!(core::mem::offset_of!(MassFragmentMovement, avoidance_radius) == 32);
};

/// The C `g_mass_context`, minus `count` (the length of each buffer).
struct MassContext {
    transforms: Vec<MassFragmentTransform>,
    movements: Vec<MassFragmentMovement>,
    active_flags: Vec<u8>,
    capacity: u32,
}

impl MassContext {
    /// Reserves all three buffers at `capacity`, or `None` if that fails.
    fn with_capacity(capacity: u32) -> Option<Self> {
        let n = capacity as usize;
        let mut transforms = Vec::new();
        let mut movements = Vec::new();
        let mut active_flags = Vec::new();
        transforms.try_reserve_exact(n).ok()?;
        movements.try_reserve_exact(n).ok()?;
        active_flags.try_reserve_exact(n).ok()?;
        Some(Self {
            transforms,
            movements,
            active_flags,
            capacity,
        })
    }
}

/// `None` is the state before `mass_system_init` and after shutdown:
/// capacity 0, count 0.
static CONTEXT: Mutex<Option<MassContext>> = Mutex::new(None);

fn context() -> MutexGuard<'static, Option<MassContext>> {
    CONTEXT
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

// ---- the inline vec3 helpers from vec3_ops.h, in the same order ----

type V3 = [f32; 3];

fn xyz(v: CVec3) -> V3 {
    // SAFETY: every bit pattern is a valid [f32; 4]; `e` overlays the whole
    // union.
    let e = unsafe { v.e };
    [e[0], e[1], e[2]]
}

/// `vec3_create`: the padding lane is set to 0.
fn cvec(v: V3) -> CVec3 {
    CVec3 {
        e: [v[0], v[1], v[2], 0.0],
    }
}

fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn mul(v: V3, s: f32) -> V3 {
    [v[0] * s, v[1] * s, v[2] * s]
}

fn length_sq(v: V3) -> f32 {
    v[0] * v[0] + v[1] * v[1] + v[2] * v[2]
}

fn length(v: V3) -> f32 {
    length_sq(v).sqrt()
}

/// `vec3_normalize`: zero below a length of 1e-6, else `v * (1 / len)`.
fn normalize(v: V3) -> V3 {
    let len = length(v);
    if len < 1e-6 {
        return [0.0; 3];
    }
    let inv = 1.0 / len;
    mul(v, inv)
}

fn lerp(a: V3, b: V3, t: f32) -> V3 {
    add(a, mul(sub(b, a), t))
}

// ---- exports ----

/// `void mass_system_init(u32 max_entities)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mass_system_init(max_entities: u32) {
    // Dropping the old context frees its buffers (C leaked them).
    *context() = MassContext::with_capacity(max_entities);
}

/// `void mass_system_shutdown(void)`. Safe to call twice.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mass_system_shutdown() {
    *context() = None;
}

/// `MassEntity mass_entity_spawn(Vec3 position, Vec3 velocity)`. Returns
/// `0xFFFFFFFF` when the system is full (or not initialised). `position` and
/// `velocity` are stored as passed, padding lane included.
#[unsafe(no_mangle)]
#[allow(
    improper_ctypes_definitions,
    reason = "CVec3 mirrors the C vec3 union, SIMD member included"
)]
pub unsafe extern "C" fn mass_entity_spawn(position: CVec3, velocity: CVec3) -> MassEntity {
    let mut guard = context();
    let Some(ctx) = guard.as_mut() else {
        return MASS_ENTITY_INVALID;
    };
    let id = ctx.transforms.len() as u32;
    if id >= ctx.capacity {
        return MASS_ENTITY_INVALID;
    }
    ctx.active_flags.push(1);
    ctx.transforms.push(MassFragmentTransform {
        position,
        rotation: CQuat::from(Quat::IDENTITY),
        velocity,
        scale: 1.0,
    });
    ctx.movements.push(MassFragmentMovement {
        move_speed: 1.0,
        target_location: position,
        avoidance_radius: 0.5,
    });
    id
}

/// `void mass_entity_set_target(MassEntity entity, Vec3 target)`. Unknown
/// ids are ignored.
#[unsafe(no_mangle)]
#[allow(
    improper_ctypes_definitions,
    reason = "CVec3 mirrors the C vec3 union, SIMD member included"
)]
pub unsafe extern "C" fn mass_entity_set_target(entity: MassEntity, target: CVec3) {
    if let Some(mv) = context()
        .as_mut()
        .and_then(|ctx| ctx.movements.get_mut(entity as usize))
    {
        mv.target_location = target;
    }
}

/// `const MassFragment_Transform *mass_entity_get_transform(MassEntity entity)`.
/// NULL for an unknown id. The pointer stays valid until the next
/// `mass_system_init` or `mass_system_shutdown`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mass_entity_get_transform(
    entity: MassEntity,
) -> *const MassFragmentTransform {
    context()
        .as_ref()
        .and_then(|ctx| ctx.transforms.get(entity as usize))
        .map_or(core::ptr::null(), core::ptr::from_ref)
}

/// `void mass_system_update(float dt)`: seek the target, blend the velocity
/// towards it, integrate the position and face the direction of travel.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mass_system_update(dt: f32) {
    let mut guard = context();
    let Some(ctx) = guard.as_mut() else {
        return;
    };
    let entities = ctx
        .transforms
        .iter_mut()
        .zip(ctx.movements.iter())
        .zip(ctx.active_flags.iter());
    for ((tf, mv), &active) in entities {
        if active == 0 {
            continue;
        }
        let position = xyz(tf.position);

        // 1. Seek the target.
        let to_target = sub(xyz(mv.target_location), position);
        let dist = length(to_target);
        let mut desired_velocity = [0.0; 3];
        if dist > 0.1 {
            desired_velocity = mul(normalize(to_target), mv.move_speed);
        }

        // 2. Avoidance: not implemented in C either.

        // 3. Integrate. The blend factor is clamped to [0, 1]. `f32::clamp`
        // gives the same bits as the two C comparisons: NaN and -0.0 pass
        // through unchanged.
        let steering_speed = 5.0f32;
        let blend = (dt * steering_speed).clamp(0.0, 1.0);
        let velocity = lerp(xyz(tf.velocity), desired_velocity, blend);
        tf.velocity = cvec(velocity);
        tf.position = cvec(add(position, mul(velocity, dt)));

        // 4. Face the velocity.
        if length_sq(velocity) > 0.01 {
            let dir = normalize(velocity);
            tf.rotation =
                Quat::look_rotation(Vec3::new(dir[0], dir[1], dir[2]), Vec3::new(0.0, 1.0, 0.0))
                    .into();
        }
    }
}
