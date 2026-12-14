//! `player_attack_entity` (`src/engine/gameplay/combat/player_combat.c`).
//!
//! The mirrors below are the C layouts of the types this function reads:
//! `Entity` (a 24-bit id and an 8-bit generation in one `u32`), `Vec3`,
//! `HealthComponent` and `TransformComponent`. The vector helpers are the
//! ones from `math/linear_algebra/vectors/vec3/vec3_ops.h`, with the same
//! operation order so the floats match.

#[cfg(target_arch = "aarch64")]
use core::arch::aarch64::float32x4_t as SimdVec;
#[cfg(target_arch = "x86")]
use core::arch::x86::__m128 as SimdVec;
#[cfg(target_arch = "x86_64")]
use core::arch::x86_64::__m128 as SimdVec;
use core::ffi::c_int;
use core::fmt;
use core::mem::{align_of, offset_of, size_of};
use core::ops::Deref;

use crate::c::{
    HEALTH_COMPONENT_ID, TRANSFORM_COMPONENT_ID, combat_create_melee_attack, ecs_get_component,
    ecs_has_component,
};
use crate::c::{PLAYER_COMPONENT_ID, clog_game};

/// `World` (`ecs/ecs.h`): opaque here.
#[repr(C)]
pub struct World {
    _opaque: [u8; 0],
}

/// `Entity` (`ecs/ecs.h`): a 24-bit id and an 8-bit generation in one `u32`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entity {
    bits: u32,
}

impl Entity {
    /// `(Entity){id, generation}`, with both fields truncated to their widths.
    pub const fn new(id: u32, generation: u32) -> Self {
        Self {
            bits: (id & 0x00FF_FFFF) | ((generation & 0xFF) << 24),
        }
    }

    /// The 24-bit id.
    pub const fn id(self) -> u32 {
        self.bits & 0x00FF_FFFF
    }
}

/// `Vec3` (`core/math/types.h`):
/// `union ALIGN(16) { struct { f32 x, y, z, _w; }; f32 e[4]; simd_vec_t simd; }`.
///
/// It keeps the C union's SIMD member because that member decides how a
/// `vec3` is passed by value (`combat_create_melee_attack` takes two). On
/// AArch64 it stops the type from being a homogeneous float aggregate, so C
/// passes it in general-purpose registers, not `s0`-`s3`; on x86-64 both
/// shapes use two SSE registers. The lanes are read through [`Deref`] to
/// [`Vec3Lanes`], so `v.x` works as on a struct.
#[repr(C, align(16))]
#[derive(Clone, Copy)]
pub union Vec3 {
    /// `struct { f32 x, y, z, _w; }`.
    lanes: Vec3Lanes,
    #[cfg(any(target_arch = "x86_64", target_arch = "x86", target_arch = "aarch64"))]
    #[allow(
        dead_code,
        reason = "present only so the C calling convention matches; never read"
    )]
    simd: SimdVec,
}

/// The named lanes of a [`Vec3`].
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec3Lanes {
    /// X.
    pub x: f32,
    /// Y.
    pub y: f32,
    /// Z.
    pub z: f32,
    /// Padding lane (`_w` in C). Never read.
    #[allow(dead_code, reason = "padding so the layout matches the C vec3")]
    _w: f32,
}

impl Vec3 {
    /// A vector from its components.
    pub const fn new(x: f32, y: f32, z: f32) -> Self {
        Self {
            lanes: Vec3Lanes { x, y, z, _w: 0.0 },
        }
    }

    /// `vec3_zero()`.
    pub const ZERO: Self = Self::new(0.0, 0.0, 0.0);
}

impl Deref for Vec3 {
    type Target = Vec3Lanes;

    fn deref(&self) -> &Vec3Lanes {
        // SAFETY: every member is plain float lanes covering all 16 bytes,
        // so any bit pattern is a valid `Vec3Lanes`.
        unsafe { &self.lanes }
    }
}

impl PartialEq for Vec3 {
    fn eq(&self, other: &Self) -> bool {
        **self == **other
    }
}

impl fmt::Debug for Vec3 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Vec3")
            .field("x", &self.x)
            .field("y", &self.y)
            .field("z", &self.z)
            .finish()
    }
}

// The C layout: 16 bytes, 16-aligned, x/y/z at 0/4/8.
const _: () = {
    assert!(size_of::<Vec3>() == 16);
    assert!(align_of::<Vec3>() == 16);
    assert!(offset_of!(Vec3Lanes, x) == 0);
    assert!(offset_of!(Vec3Lanes, y) == 4);
    assert!(offset_of!(Vec3Lanes, z) == 8);
};

/// `vec3_sub`.
fn vec3_sub(a: Vec3, b: Vec3) -> Vec3 {
    Vec3::new(a.x - b.x, a.y - b.y, a.z - b.z)
}

/// `vec3_dot`.
fn vec3_dot(a: Vec3, b: Vec3) -> f32 {
    a.x * b.x + a.y * b.y + a.z * b.z
}

/// `vec3_length`: `sqrtf(vec3_length_sq(v))`.
fn vec3_length(v: Vec3) -> f32 {
    vec3_dot(v, v).sqrt()
}

/// `vec3_distance`: `vec3_length(vec3_sub(a, b))`.
fn vec3_distance(a: Vec3, b: Vec3) -> f32 {
    vec3_length(vec3_sub(a, b))
}

/// `vec3_div`: multiplies by the reciprocal, as the C code does.
fn vec3_div(v: Vec3, s: f32) -> Vec3 {
    let inv = 1.0 / s;
    Vec3::new(v.x * inv, v.y * inv, v.z * inv)
}

/// `vec3_normalize`: the zero vector for lengths below 1e-6.
fn vec3_normalize(v: Vec3) -> Vec3 {
    let len = vec3_length(v);
    if len < 1e-6 {
        Vec3::ZERO
    } else {
        vec3_div(v, len)
    }
}

/// `HealthComponent` (`ecs/components/health.h`).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct HealthComponent {
    /// Current health.
    pub health: f32,
    /// Maximum health.
    pub max_health: f32,
    /// Regeneration per second.
    pub regeneration_rate: f32,
    /// Time of the last damage.
    pub last_damage_time: f32,
    /// Whether the entity is alive.
    pub is_alive: bool,
}

impl HealthComponent {
    /// A zeroed component.
    pub const ZERO: Self = Self {
        health: 0.0,
        max_health: 0.0,
        regeneration_rate: 0.0,
        last_damage_time: 0.0,
        is_alive: false,
    };
}

/// `TransformComponent` (`ecs/components/transform.h`). Only `position` is
/// read here; the rest keeps the C size.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct TransformComponent {
    /// World position.
    pub position: Vec3,
    /// Rotation as `x, y, z, w`.
    pub rotation: [f32; 4],
    /// Scale.
    pub scale: Vec3,
}

impl TransformComponent {
    /// A zeroed component.
    pub const ZERO: Self = Self {
        position: Vec3::ZERO,
        rotation: [0.0; 4],
        scale: Vec3::ZERO,
    };
}

/// `DEFAULT_MELEE_RANGE`.
const DEFAULT_MELEE_RANGE: f32 = 2.5;
/// `DEFAULT_MELEE_DAMAGE`.
const DEFAULT_MELEE_DAMAGE: f32 = 10.0;

/// `bool player_attack_entity(World *world, Entity player, Entity target)`.
///
/// # Safety
///
/// `world` must be NULL or a live world from the ECS. Component pointers that
/// the ECS returns are read only while the world is alive.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn player_attack_entity(
    world: *mut World,
    player: Entity,
    target: Entity,
) -> bool {
    if world.is_null() {
        clog_game!(ERROR, c"player_attack_entity: World is NULL");
        return false;
    }

    if player.id() == 0 || target.id() == 0 {
        clog_game!(
            WARN,
            c"player_attack_entity: Invalid player or target entity"
        );
        return false;
    }

    // SAFETY: `world` is live (checked above), per the caller.
    if !unsafe { ecs_has_component(world, player, PLAYER_COMPONENT_ID) } {
        clog_game!(
            WARN,
            c"player_attack_entity: Entity %d is not a player",
            player.id() as c_int
        );
        return false;
    }

    // SAFETY: as above; the ECS returns NULL or a pointer to the component.
    let player_health = unsafe { ecs_get_component(world, player, HEALTH_COMPONENT_ID) }
        .cast::<HealthComponent>()
        .cast_const();
    // SAFETY: as above.
    let target_health = unsafe { ecs_get_component(world, target, HEALTH_COMPONENT_ID) }
        .cast::<HealthComponent>()
        .cast_const();

    // SAFETY: each pointer is NULL or a live component, per the ECS contract.
    if !player_health.is_null() && !unsafe { (*player_health).is_alive } {
        clog_game!(
            DEBUG,
            c"player_attack_entity: Player is dead, cannot attack"
        );
        return false;
    }

    // SAFETY: as above.
    if !target_health.is_null() && !unsafe { (*target_health).is_alive } {
        clog_game!(DEBUG, c"player_attack_entity: Target is already dead");
        return false;
    }

    // SAFETY: as above.
    let player_transform = unsafe { ecs_get_component(world, player, TRANSFORM_COMPONENT_ID) }
        .cast::<TransformComponent>()
        .cast_const();
    // SAFETY: as above.
    let target_transform = unsafe { ecs_get_component(world, target, TRANSFORM_COMPONENT_ID) }
        .cast::<TransformComponent>()
        .cast_const();

    if player_transform.is_null() || target_transform.is_null() {
        clog_game!(WARN, c"player_attack_entity: Missing transform components");
        return false;
    }

    // SAFETY: both transforms are non-NULL live components, per the ECS.
    let (player_position, target_position) =
        unsafe { ((*player_transform).position, (*target_transform).position) };

    let distance = vec3_distance(player_position, target_position);

    if distance > DEFAULT_MELEE_RANGE {
        clog_game!(
            DEBUG,
            c"player_attack_entity: Target out of range (dist: %.2f, range: %.2f)",
            f64::from(distance),
            f64::from(DEFAULT_MELEE_RANGE)
        );
        return false;
    }

    let direction = vec3_normalize(vec3_sub(target_position, player_position));

    // SAFETY: `world` is live, per the caller.
    let attack = unsafe {
        combat_create_melee_attack(
            world,
            player,
            player_position,
            direction,
            DEFAULT_MELEE_DAMAGE,
            DEFAULT_MELEE_RANGE,
        )
    };

    if attack.id() != 0 {
        clog_game!(
            INFO,
            c"Player %d attacked target %d",
            player.id() as c_int,
            target.id() as c_int
        );
        true
    } else {
        clog_game!(ERROR, c"Failed to create melee attack");
        false
    }
}
