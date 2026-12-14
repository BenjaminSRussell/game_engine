//! `src/engine/gameplay/combat/hitbox.c`, ported to Rust: sphere, box and
//! capsule hitboxes, temporary attack volumes with a lifetime timer, pairwise
//! collision with team filtering, one-hit-per-target damage tracking,
//! closest-hit raycasts and sphere queries. The timer API (`hitbox_timer_*`,
//! `timer_*`) is exported under the C names as well.
//!
//! State lives in one process-wide `Mutex`, which stands in for the C
//! file-scope globals. The hit trackers sit beside the system state because
//! `hitbox_system_shutdown` never cleared them in C.

use core::ffi::c_void;
use core::mem::size_of;
use std::sync::{Mutex, MutexGuard, PoisonError};

use engine_ecs::{
    Entity, World, ecs_add_component, ecs_create_entity, ecs_destroy_entity, ecs_get_component,
};

use crate::c::{
    DAMAGE_COMPONENT_ID, DAMAGE_TYPE_PHYSICAL, HITBOX_COMPONENT_ID, clog, damage_event_create,
    free, malloc,
};
use crate::vec::{self, Vec3, ZERO, v};

/// `MAX_HITBOXES`.
pub const MAX_HITBOXES: usize = 1024;
/// Targets remembered per hitbox (`hit_entities[64]`).
const MAX_HIT_ENTITIES: usize = 64;
/// `HITBOX_COLLISION_THRESHOLD`.
const COLLISION_THRESHOLD: f32 = 0.001;
/// `EPSILON` (`common.h`), used by `ray_intersects_aabb`.
const EPSILON: f32 = 0.000_001;

/// `HitboxShape`. Same values as the C enum (its `COUNT` is not a shape).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HitboxShape {
    /// `HITBOX_SHAPE_SPHERE`.
    Sphere = 0,
    /// `HITBOX_SHAPE_BOX`.
    Box = 1,
    /// `HITBOX_SHAPE_CAPSULE`.
    Capsule = 2,
}

/// The sphere arm of `HitboxComponent.data`. The padding keeps every arm 12
/// bytes, so the union is always fully initialised.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SphereShape {
    /// `radius`.
    pub radius: f32,
    _pad: [f32; 2],
}

/// The box arm of `HitboxComponent.data`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BoxShape {
    /// `half_extents`.
    pub half_extents: Vec3,
}

/// The capsule arm of `HitboxComponent.data`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CapsuleShape {
    /// `radius`.
    pub radius: f32,
    /// `height`.
    pub height: f32,
    _pad: f32,
}

/// `HitboxComponent.data`: a union over the three shapes.
#[repr(C)]
#[derive(Clone, Copy)]
pub union HitboxData {
    /// Sphere shape.
    pub sphere: SphereShape,
    /// Box shape.
    pub boxed: BoxShape,
    /// Capsule shape.
    pub capsule: CapsuleShape,
}

/// `HitboxComponent`. Field order and layout match the C struct.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct HitboxComponent {
    /// `shape`.
    pub shape: HitboxShape,
    /// `offset`: from the entity position.
    pub offset: Vec3,
    /// Shape data. Read the arm that `shape` selects.
    pub data: HitboxData,
    /// `team_id`: a non-zero team never hits itself.
    pub team_id: u32,
    /// `active`.
    pub active: bool,
    /// `is_trigger`: deals damage on contact.
    pub is_trigger: bool,
    /// `damage_multiplier`.
    pub damage_multiplier: f32,
    /// `world_position`: cached.
    pub world_position: Vec3,
    /// `last_update_time`.
    pub last_update_time: f64,
}

impl HitboxComponent {
    /// `data.sphere.radius`. Read only when `shape` is `Sphere`.
    fn sphere_radius(&self) -> f32 {
        // SAFETY: every arm is fully initialised (see `SphereShape`), so any
        // arm may be read as plain `f32`s.
        unsafe { self.data.sphere.radius }
    }

    /// `data.box.half_extents`. Read only when `shape` is `Box`.
    fn box_half_extents(&self) -> Vec3 {
        // SAFETY: see `sphere_radius`.
        unsafe { self.data.boxed.half_extents }
    }

    /// `data.capsule.radius`. Read only when `shape` is `Capsule`.
    fn capsule_radius(&self) -> f32 {
        // SAFETY: see `sphere_radius`.
        unsafe { self.data.capsule.radius }
    }

    /// `data.capsule.height`. Read only when `shape` is `Capsule`.
    fn capsule_height(&self) -> f32 {
        // SAFETY: see `sphere_radius`.
        unsafe { self.data.capsule.height }
    }

    /// The `{0}` initialiser.
    const EMPTY: HitboxComponent = HitboxComponent {
        shape: HitboxShape::Sphere,
        offset: ZERO,
        data: HitboxData {
            boxed: BoxShape { half_extents: ZERO },
        },
        team_id: 0,
        active: false,
        is_trigger: false,
        damage_multiplier: 0.0,
        world_position: ZERO,
        last_update_time: 0.0,
    };
}

/// `HitboxCollision`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HitboxCollision {
    /// `hit`.
    pub hit: bool,
    /// `contact_point`.
    pub contact_point: Vec3,
    /// `contact_normal`.
    pub contact_normal: Vec3,
    /// `penetration_depth`.
    pub penetration_depth: f32,
    /// `hit_entity`.
    pub hit_entity: Entity,
}

/// `TimerComponent` (hitbox.c). Also the lifetime of a temporary hitbox.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TimerComponent {
    /// `duration`.
    pub duration: f32,
    /// `time_remaining`.
    pub time_remaining: f32,
    /// `is_active`.
    pub is_active: bool,
    /// `loops`.
    pub loops: bool,
    /// `elapsed_time`.
    pub elapsed_time: f32,
}

/// One temporary hitbox entity, as the system tracks it.
#[derive(Clone, Copy)]
struct HitboxInstance {
    entity: Entity,
    hitbox: HitboxComponent,
    last_position: Vec3,
    is_active: bool,
    lifetime: TimerComponent,
}

impl HitboxInstance {
    const EMPTY: HitboxInstance = HitboxInstance {
        entity: Entity::new(0, 0),
        hitbox: HitboxComponent::EMPTY,
        last_position: ZERO,
        is_active: false,
        lifetime: TimerComponent {
            duration: 0.0,
            time_remaining: 0.0,
            is_active: false,
            loops: false,
            elapsed_time: 0.0,
        },
    };
}

/// `HitboxHitTracker`: the targets one hitbox has already hit.
#[derive(Clone, Copy)]
struct HitTracker {
    hitbox_entity: Entity,
    hit_entities: [Entity; MAX_HIT_ENTITIES],
    hit_count: u32,
}

impl HitTracker {
    const EMPTY: HitTracker = HitTracker {
        hitbox_entity: Entity::new(0, 0),
        hit_entities: [Entity::new(0, 0); MAX_HIT_ENTITIES],
        hit_count: 0,
    };
}

/// The file-scope state of hitbox.c.
struct State {
    instances: [HitboxInstance; MAX_HITBOXES],
    instance_count: u32,
    is_initialized: bool,
    current_time: f64,
    trackers: [HitTracker; MAX_HITBOXES],
}

static STATE: Mutex<State> = Mutex::new(State {
    instances: [HitboxInstance::EMPTY; MAX_HITBOXES],
    instance_count: 0,
    is_initialized: false,
    current_time: 0.0,
    trackers: [HitTracker::EMPTY; MAX_HITBOXES],
});

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(PoisonError::into_inner)
}

// ---------------------------------------------------------------------------
// Timer (hitbox.c's TimerComponent API)
// ---------------------------------------------------------------------------

/// `timer_update`.
fn timer_tick(timer: &mut TimerComponent, delta_time: f32) {
    if !timer.is_active {
        return;
    }
    timer.elapsed_time += delta_time;
    timer.time_remaining -= delta_time;
    if timer.time_remaining <= 0.0 {
        if timer.loops {
            timer.time_remaining = timer.duration - timer.time_remaining;
        } else {
            timer.time_remaining = 0.0;
            timer.is_active = false;
        }
    }
}

/// `timer_is_expired` for a non-NULL timer.
fn timer_expired(timer: &TimerComponent) -> bool {
    !timer.is_active && timer.time_remaining <= 0.0
}

/// `hitbox_timer_create`. Returns memory from the C allocator, or NULL.
///
/// # Safety
/// Calls the C allocator; the result is freed with `timer_destroy`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn hitbox_timer_create(duration: f32, loops: bool) -> *mut TimerComponent {
    // SAFETY: malloc returns NULL or room for one TimerComponent.
    let timer = unsafe { malloc(size_of::<TimerComponent>()) }.cast::<TimerComponent>();
    if !timer.is_null() {
        // SAFETY: `timer` is non-null and sized for one TimerComponent.
        unsafe {
            timer.write(TimerComponent {
                duration,
                time_remaining: duration,
                is_active: true,
                loops,
                elapsed_time: 0.0,
            });
        }
    }
    timer
}

/// `timer_update`.
///
/// # Safety
/// `timer` is NULL or points at a live `TimerComponent`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn timer_update(timer: *mut TimerComponent, delta_time: f32) {
    // SAFETY: per the contract above.
    if let Some(t) = unsafe { timer.as_mut() } {
        timer_tick(t, delta_time);
    }
}

/// `timer_reset`.
///
/// # Safety
/// `timer` is NULL or points at a live `TimerComponent`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn timer_reset(timer: *mut TimerComponent) {
    // SAFETY: per the contract above.
    if let Some(t) = unsafe { timer.as_mut() } {
        t.time_remaining = t.duration;
        t.elapsed_time = 0.0;
        t.is_active = true;
    }
}

/// `timer_set_duration`.
///
/// # Safety
/// `timer` is NULL or points at a live `TimerComponent`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn timer_set_duration(timer: *mut TimerComponent, duration: f32) {
    // SAFETY: per the contract above.
    if let Some(t) = unsafe { timer.as_mut() } {
        t.duration = duration;
        if t.time_remaining > duration {
            t.time_remaining = duration;
        }
    }
}

/// `timer_get_progress`. NULL or a non-positive duration gives 0.
///
/// # Safety
/// `timer` is NULL or points at a live `TimerComponent`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn timer_get_progress(timer: *const TimerComponent) -> f32 {
    // SAFETY: per the contract above.
    match unsafe { timer.as_ref() } {
        Some(t) if t.duration > 0.0 => 1.0 - (t.time_remaining / t.duration),
        _ => 0.0,
    }
}

/// `timer_is_expired`. A NULL timer counts as expired.
///
/// # Safety
/// `timer` is NULL or points at a live `TimerComponent`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn timer_is_expired(timer: *const TimerComponent) -> bool {
    // SAFETY: per the contract above.
    match unsafe { timer.as_ref() } {
        Some(t) => timer_expired(t),
        None => true,
    }
}

/// `timer_destroy`: frees memory from `hitbox_timer_create`.
///
/// # Safety
/// `timer` is NULL or came from `hitbox_timer_create` and is not freed yet.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn timer_destroy(timer: *mut TimerComponent) {
    if !timer.is_null() {
        // SAFETY: per the contract above, `timer` came from malloc.
        unsafe { free(timer.cast::<c_void>()) };
    }
}

// ---------------------------------------------------------------------------
// Shape tests (hitbox.c's static helpers)
// ---------------------------------------------------------------------------

fn sphere_vs_sphere(center1: &Vec3, radius1: f32, center2: &Vec3, radius2: f32) -> bool {
    let diff = vec::sub(*center1, *center2);
    let distance_sq = vec::dot(diff, diff);
    let combined_radius = radius1 + radius2;
    distance_sq <= combined_radius * combined_radius
}

fn sphere_vs_box(
    sphere_center: &Vec3,
    sphere_radius: f32,
    box_center: &Vec3,
    box_half_extents: &Vec3,
) -> bool {
    let closest_point = v(
        (box_center.x - box_half_extents.x)
            .max(sphere_center.x.min(box_center.x + box_half_extents.x)),
        (box_center.y - box_half_extents.y)
            .max(sphere_center.y.min(box_center.y + box_half_extents.y)),
        (box_center.z - box_half_extents.z)
            .max(sphere_center.z.min(box_center.z + box_half_extents.z)),
    );
    let diff = vec::sub(*sphere_center, closest_point);
    let distance_sq = vec::dot(diff, diff);
    distance_sq <= sphere_radius * sphere_radius
}

fn box_vs_box(center1: &Vec3, half_extents1: &Vec3, center2: &Vec3, half_extents2: &Vec3) -> bool {
    let diff = vec::sub(*center1, *center2);
    diff.x.abs() <= (half_extents1.x + half_extents2.x)
        && diff.y.abs() <= (half_extents1.y + half_extents2.y)
        && diff.z.abs() <= (half_extents1.z + half_extents2.z)
}

fn capsule_vs_sphere(
    capsule_center: &Vec3,
    capsule_radius: f32,
    capsule_height: f32,
    sphere_center: &Vec3,
    sphere_radius: f32,
) -> bool {
    // Simplified: the capsule is a vertical segment of length `height`.
    let capsule_top = v(
        capsule_center.x,
        capsule_center.y + capsule_height * 0.5,
        capsule_center.z,
    );
    let capsule_bottom = v(
        capsule_center.x,
        capsule_center.y - capsule_height * 0.5,
        capsule_center.z,
    );
    let ab = vec::sub(capsule_top, capsule_bottom);
    let ap = vec::sub(*sphere_center, capsule_bottom);
    // fmaxf(0, fminf(1, t)), written so NaN behaves as it does in C.
    // Not `clamp`: C's fmaxf(0, fminf(1, t)) maps NaN to 0, `clamp` keeps NaN.
    #[allow(
        clippy::manual_clamp,
        reason = "must match fmaxf(0, fminf(1, t)) for NaN"
    )]
    let t = (vec::dot(ap, ab) / vec::dot(ab, ab)).min(1.0).max(0.0);
    let closest_point = vec::add(capsule_bottom, vec::cmul(ab, v(t, t, t)));
    let diff = vec::sub(*sphere_center, closest_point);
    let distance_sq = vec::dot(diff, diff);
    let combined_radius = capsule_radius + sphere_radius;
    distance_sq <= combined_radius * combined_radius
}

/// `hitbox_check_collision`: the pair test. Returns the collision when the
/// pair is not filtered out and the penetration exceeds the threshold.
fn check_collision(a: &HitboxInstance, b: &HitboxInstance) -> Option<HitboxCollision> {
    let (ha, hb) = (&a.hitbox, &b.hitbox);
    // A non-zero team never hits itself.
    if ha.team_id == hb.team_id && ha.team_id != 0 {
        return None;
    }
    if !ha.active || !hb.active {
        return None;
    }
    let pa = ha.world_position;
    let pb = hb.world_position;
    let half = v(0.5, 0.5, 0.5);
    // Each arm: (collided, contact point, contact normal, penetration depth),
    // with the same operands and order as the C branches.
    let (hit, contact_point, contact_normal, penetration_depth) = match (ha.shape, hb.shape) {
        (HitboxShape::Sphere, HitboxShape::Sphere) => (
            sphere_vs_sphere(&pa, ha.sphere_radius(), &pb, hb.sphere_radius()),
            vec::cmul(vec::add(pa, pb), half),
            vec::normalize(vec::sub(pb, pa)),
            ha.sphere_radius() + hb.sphere_radius() - vec::distance(pa, pb),
        ),
        (HitboxShape::Sphere, HitboxShape::Box) => (
            sphere_vs_box(&pa, ha.sphere_radius(), &pb, &hb.box_half_extents()),
            pb,
            vec::normalize(vec::sub(pa, pb)),
            ha.sphere_radius(),
        ),
        (HitboxShape::Sphere, HitboxShape::Capsule) => (
            capsule_vs_sphere(
                &pb,
                hb.capsule_radius(),
                hb.capsule_height(),
                &pa,
                ha.sphere_radius(),
            ),
            pa,
            vec::normalize(vec::sub(pb, pa)),
            ha.sphere_radius(),
        ),
        (HitboxShape::Box, HitboxShape::Sphere) => (
            sphere_vs_box(&pb, hb.sphere_radius(), &pa, &ha.box_half_extents()),
            pa,
            vec::normalize(vec::sub(pb, pa)),
            hb.sphere_radius(),
        ),
        (HitboxShape::Box, HitboxShape::Box) => (
            box_vs_box(&pa, &ha.box_half_extents(), &pb, &hb.box_half_extents()),
            vec::cmul(vec::add(pa, pb), half),
            vec::normalize(vec::sub(pb, pa)),
            1.0,
        ),
        (HitboxShape::Box, HitboxShape::Capsule) => (
            // Simplified: the capsule counts as a sphere of its radius.
            sphere_vs_box(&pb, hb.capsule_radius(), &pa, &ha.box_half_extents()),
            pa,
            vec::normalize(vec::sub(pb, pa)),
            hb.capsule_radius(),
        ),
        (HitboxShape::Capsule, HitboxShape::Sphere) => (
            capsule_vs_sphere(
                &pa,
                ha.capsule_radius(),
                ha.capsule_height(),
                &pb,
                hb.sphere_radius(),
            ),
            pb,
            vec::normalize(vec::sub(pa, pb)),
            hb.sphere_radius(),
        ),
        (HitboxShape::Capsule, HitboxShape::Box) => (
            // Simplified: the capsule counts as a sphere of its radius.
            sphere_vs_box(&pa, ha.capsule_radius(), &pb, &hb.box_half_extents()),
            pb,
            vec::normalize(vec::sub(pa, pb)),
            ha.capsule_radius(),
        ),
        (HitboxShape::Capsule, HitboxShape::Capsule) => (
            sphere_vs_sphere(&pa, ha.capsule_radius(), &pb, hb.capsule_radius()),
            vec::cmul(vec::add(pa, pb), half),
            vec::normalize(vec::sub(pb, pa)),
            ha.capsule_radius() + hb.capsule_radius() - vec::distance(pa, pb),
        ),
    };
    if hit && penetration_depth > COLLISION_THRESHOLD {
        return Some(HitboxCollision {
            hit: true,
            contact_point,
            contact_normal,
            penetration_depth,
            hit_entity: b.entity,
        });
    }
    None
}

// ---------------------------------------------------------------------------
// Hit tracking and instances
// ---------------------------------------------------------------------------

/// `hitbox_has_hit_entity`: only the first tracker for this hitbox counts.
fn has_hit(st: &State, hitbox: Entity, target: Entity) -> bool {
    match st
        .trackers
        .iter()
        .find(|t| t.hitbox_entity.id() == hitbox.id())
    {
        Some(tracker) => tracker.hit_entities[..tracker.hit_count as usize]
            .iter()
            .any(|e| e.id() == target.id()),
        None => false,
    }
}

/// `hitbox_mark_hit_entity`.
fn mark_hit(st: &mut State, hitbox: Entity, target: Entity) {
    if let Some(tracker) = st
        .trackers
        .iter_mut()
        .find(|t| t.hitbox_entity.id() == hitbox.id())
    {
        if (tracker.hit_count as usize) < MAX_HIT_ENTITIES {
            tracker.hit_entities[tracker.hit_count as usize] = target;
            tracker.hit_count += 1;
        }
        return;
    }
    // No tracker yet: take the first free slot (entity id 0 is free).
    if let Some(tracker) = st.trackers.iter_mut().find(|t| t.hitbox_entity.id() == 0) {
        tracker.hitbox_entity = hitbox;
        tracker.hit_entities[0] = target;
        tracker.hit_count = 1;
    }
}

/// `hitbox_clear_hits`.
fn clear_hits(st: &mut State, hitbox: Entity) {
    if let Some(tracker) = st
        .trackers
        .iter_mut()
        .find(|t| t.hitbox_entity.id() == hitbox.id())
    {
        *tracker = HitTracker::EMPTY;
    }
}

/// `hitbox_remove_instance`: the last instance moves into the freed slot.
fn remove_instance(st: &mut State, index: usize) {
    let count = st.instance_count as usize;
    if index >= count {
        return;
    }
    if index < count - 1 {
        st.instances[index] = st.instances[count - 1];
    }
    st.instance_count -= 1;
}

/// `hitbox_update_world_position_instance`: the cached last position plus
/// the offset (there is no transform lookup here, as in C).
fn update_world_position(instance: &mut HitboxInstance) {
    let entity_position = instance.last_position;
    instance.hitbox.world_position = vec::add(entity_position, instance.hitbox.offset);
    instance.last_position = entity_position;
}

/// The fields of `DamageComponent` (`damage.h`) that the hitbox code reads.
#[repr(C)]
struct DamageComponentView {
    base_damage: f32,
    damage_type: u32,
    damage_flags: u32,
    source_entity: Entity,
    critical_chance: f32,
    critical_multiplier: f32,
    armor_penetration: f32,
    knockback_force: f32,
    is_dot: bool,
    dot_duration: f32,
    dot_interval: f32,
}

/// `hitbox_handle_collision`: a trigger hitbox damages the other side, once
/// per target. The damage comes from the owner's `DamageComponent`, if any.
///
/// # Safety
/// `world` is NULL or points at a live ECS world.
unsafe fn handle_collision(
    world: *mut World,
    st: &mut State,
    a: &HitboxInstance,
    b: &HitboxInstance,
) {
    if world.is_null() {
        return;
    }
    clog!(
        DEBUG,
        c"Hitbox collision: entity %u hit entity %u",
        a.entity.id(),
        b.entity.id()
    );

    // `a` damages `b`.
    if a.hitbox.is_trigger && !has_hit(st, a.entity, b.entity) {
        // SAFETY: `world` is live (the caller's contract).
        unsafe { apply_hit(world, st, a, b) };
    }
    // Two-way: `b` damages `a`.
    if b.hitbox.is_trigger && !has_hit(st, b.entity, a.entity) {
        // SAFETY: as above.
        unsafe { apply_hit(world, st, b, a) };
    }
}

/// One trigger hit: `owner` damages `target`.
///
/// # Safety
/// `world` is a live ECS world.
unsafe fn apply_hit(
    world: *mut World,
    st: &mut State,
    owner: &HitboxInstance,
    target: &HitboxInstance,
) {
    // SAFETY: `world` is live.
    let dmg = unsafe { ecs_get_component(world, owner.entity, DAMAGE_COMPONENT_ID) }
        .cast::<DamageComponentView>();
    // SAFETY: a non-NULL result is the owner's DamageComponent.
    let (base_damage, damage_type, source) = match unsafe { dmg.as_ref() } {
        Some(d) => (d.base_damage, d.damage_type, d.source_entity),
        None => (10.0, DAMAGE_TYPE_PHYSICAL, owner.entity),
    };
    let final_damage = base_damage * owner.hitbox.damage_multiplier;
    // SAFETY: the C damage system. The event it returns belongs to it.
    let _ = unsafe { damage_event_create(source, target.entity, final_damage, damage_type) };
    mark_hit(st, owner.entity, target.entity);
    clog!(
        DEBUG,
        c"Hitbox %u dealt %.1f damage to entity %u (multiplier: %.1f)",
        owner.entity.id(),
        f64::from(final_damage),
        target.entity.id(),
        f64::from(owner.hitbox.damage_multiplier)
    );
}

/// `hitbox_skip_source`.
fn skip_source(entity: Entity, source: Entity) -> bool {
    source.id() != 0 && entity.id() == source.id()
}

/// A ray and the intersection helpers of `math/ray.h`, with the same
/// operations in the same order.
struct Ray {
    origin: Vec3,
    direction: Vec3,
}

impl Ray {
    /// `ray_from_points`.
    fn from_points(start: Vec3, end: Vec3) -> Self {
        Self {
            origin: start,
            direction: vec::normalize(vec::sub(end, start)),
        }
    }

    /// `ray_at`.
    fn at(&self, t: f32) -> Vec3 {
        vec::add(self.origin, vec::mul(self.direction, t))
    }

    /// `ray_intersects_sphere`: the first hit beyond 0.001, if any.
    fn intersects_sphere(&self, center: Vec3, radius: f32) -> Option<f32> {
        let oc = vec::sub(self.origin, center);
        let b = vec::dot(oc, self.direction);
        let c = vec::dot(oc, oc) - radius * radius;
        let h = b * b - c;
        if h < 0.0 {
            return None;
        }
        let h = h.sqrt();
        let t0 = -b - h;
        let t1 = -b + h;
        if t0 > 0.001 {
            return Some(t0);
        }
        if t1 > 0.001 {
            return Some(t1);
        }
        None
    }

    /// `ray_intersects_aabb`. The C `MAX`/`MIN` macros choose by comparison,
    /// which is not `f32::max`/`min` when a NaN is involved, so they are
    /// spelled out here.
    fn intersects_aabb(&self, min: Vec3, max: Vec3) -> Option<f32> {
        let mut tmin = -f32::MAX;
        let mut tmax = f32::MAX;
        for axis in 0..3 {
            let (o, d, lo, hi) = match axis {
                0 => (self.origin.x, self.direction.x, min.x, max.x),
                1 => (self.origin.y, self.direction.y, min.y, max.y),
                _ => (self.origin.z, self.direction.z, min.z, max.z),
            };
            if d.abs() < EPSILON {
                if o < lo || o > hi {
                    return None;
                }
            } else {
                let inv_d = 1.0 / d;
                let mut t0 = (lo - o) * inv_d;
                let mut t1 = (hi - o) * inv_d;
                if inv_d < 0.0 {
                    core::mem::swap(&mut t0, &mut t1);
                }
                tmin = if tmin > t0 { tmin } else { t0 };
                tmax = if tmax < t1 { tmax } else { t1 };
                if tmax <= tmin {
                    return None;
                }
            }
        }
        Some(if tmin > 0.0 { tmin } else { tmax })
    }
}

/// The closest active hitbox along `[start, end]`, skipping `source`:
/// (hit point, hit normal, hit entity). `hitbox_system_raycast`.
pub(crate) fn raycast(start: &Vec3, end: &Vec3, source: Entity) -> Option<(Vec3, Vec3, Entity)> {
    let st = state();
    if !st.is_initialized {
        return None;
    }
    let max_dist = vec::distance(*start, *end);
    if max_dist < 1e-4 {
        return None;
    }
    let ray = Ray::from_points(*start, *end);
    let mut closest_t = max_dist;
    let mut best: Option<(Vec3, Vec3, Entity)> = None;

    for instance in &st.instances[..st.instance_count as usize] {
        let hitbox = &instance.hitbox;
        if !instance.is_active || !hitbox.active || skip_source(instance.entity, source) {
            continue;
        }
        let origin = *start;
        let wp = hitbox.world_position;
        // `None` when the ray misses; `Some(t)` for an inside test or a hit.
        let t: Option<f32> = match hitbox.shape {
            HitboxShape::Sphere => {
                let radius = hitbox.sphere_radius();
                if vec::distance_sq(origin, wp) <= radius * radius {
                    Some(0.0)
                } else {
                    ray.intersects_sphere(wp, radius)
                }
            }
            HitboxShape::Box => {
                let he = hitbox.box_half_extents();
                let min = vec::sub(wp, he);
                let max = vec::add(wp, he);
                let inside = origin.x >= min.x
                    && origin.x <= max.x
                    && origin.y >= min.y
                    && origin.y <= max.y
                    && origin.z >= min.z
                    && origin.z <= max.z;
                if inside {
                    Some(0.0)
                } else {
                    ray.intersects_aabb(min, max)
                }
            }
            HitboxShape::Capsule => {
                let bound = hitbox.capsule_radius() + hitbox.capsule_height() * 0.5;
                if vec::distance_sq(origin, wp) <= bound * bound {
                    Some(0.0)
                } else {
                    ray.intersects_sphere(wp, bound)
                }
            }
        };
        let Some(t) = t else { continue };
        if t < 0.0 || t > closest_t {
            continue;
        }
        closest_t = t;
        let best_point = ray.at(t);
        let mut best_normal = vec::normalize(vec::sub(best_point, wp));
        if vec::length_sq(best_normal) < 1e-8 {
            best_normal = v(0.0, 1.0, 0.0);
        }
        best = Some((best_point, best_normal, instance.entity));
    }
    best
}

/// The active hitboxes overlapping a sphere, in instance order and at most
/// `max` of them, skipping `source`. `hitbox_system_query_sphere`.
pub(crate) fn query_sphere(center: &Vec3, radius: f32, source: Entity, max: usize) -> Vec<Entity> {
    let st = state();
    let mut out = Vec::new();
    if !st.is_initialized || max == 0 || radius < 0.0 {
        return out;
    }
    for instance in &st.instances[..st.instance_count as usize] {
        let hitbox = &instance.hitbox;
        if !instance.is_active || !hitbox.active || skip_source(instance.entity, source) {
            continue;
        }
        let wp = hitbox.world_position;
        let collision = match hitbox.shape {
            HitboxShape::Sphere => sphere_vs_sphere(center, radius, &wp, hitbox.sphere_radius()),
            HitboxShape::Box => sphere_vs_box(center, radius, &wp, &hitbox.box_half_extents()),
            HitboxShape::Capsule => capsule_vs_sphere(
                &wp,
                hitbox.capsule_radius(),
                hitbox.capsule_height(),
                center,
                radius,
            ),
        };
        if !collision {
            continue;
        }
        out.push(instance.entity);
        if out.len() >= max {
            break;
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Public C API
// ---------------------------------------------------------------------------

/// `hitbox_system_init`. Repeated calls only warn.
#[unsafe(no_mangle)]
pub extern "C" fn hitbox_system_init(_world: *mut World) -> bool {
    let mut st = state();
    if st.is_initialized {
        clog!(WARN, c"Hitbox system already initialized");
        return true;
    }
    st.instances = [HitboxInstance::EMPTY; MAX_HITBOXES];
    st.instance_count = 0;
    st.is_initialized = true;
    st.current_time = 0.0;
    clog!(INFO, c"Hitbox system initialized");
    true
}

/// `hitbox_system_shutdown`. The hit trackers survive it, as in C.
#[unsafe(no_mangle)]
pub extern "C" fn hitbox_system_shutdown() {
    let mut st = state();
    if !st.is_initialized {
        return;
    }
    st.instances = [HitboxInstance::EMPTY; MAX_HITBOXES];
    st.instance_count = 0;
    st.is_initialized = false;
    st.current_time = 0.0;
    clog!(INFO, c"Hitbox system shutdown");
}

/// Test-only: empties the hit trackers, which `hitbox_system_shutdown` keeps
/// (as C's file-scope tracker array does). A golden scenario that must start
/// from a fresh process calls this after the shutdowns. Not part of the C API.
#[cfg(test)]
pub(crate) fn reset_hit_trackers_for_tests() {
    state().trackers = [HitTracker::EMPTY; MAX_HITBOXES];
}

/// `hitbox_system_update`: moves the hitboxes, expires the temporary ones
/// (destroying their entities), then tests every pair of active hitboxes.
///
/// # Safety
/// `world` is NULL or points at a live ECS world.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn hitbox_system_update(world: *mut World, delta_time: f32) {
    let mut guard = state();
    let st = &mut *guard;
    if !st.is_initialized {
        return;
    }
    st.current_time += f64::from(delta_time);

    let mut i = 0usize;
    while i < st.instance_count as usize {
        update_world_position(&mut st.instances[i]);
        timer_tick(&mut st.instances[i].lifetime, delta_time);
        if timer_expired(&st.instances[i].lifetime) {
            let entity = st.instances[i].entity;
            clear_hits(st, entity);
            // SAFETY: `world` is NULL or live (the caller's contract).
            unsafe { ecs_destroy_entity(world, entity) };
            remove_instance(st, i);
            continue;
        }
        i += 1;
    }

    let count = st.instance_count as usize;
    for i in 0..count {
        let a = st.instances[i];
        if !a.hitbox.active {
            continue;
        }
        for j in (i + 1)..count {
            let b = st.instances[j];
            if !b.hitbox.active {
                continue;
            }
            if check_collision(&a, &b).is_some() {
                // SAFETY: `world` is NULL or live (the caller's contract).
                unsafe { handle_collision(world, st, &a, &b) };
            }
        }
    }
}

/// `hitbox_create_temporary`: a trigger sphere at `position` that the ECS
/// entity owns, destroyed once `duration` seconds of updates have passed.
///
/// # Safety
/// `world` is NULL or points at a live ECS world.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn hitbox_create_temporary(
    world: *mut World,
    position: Vec3,
    _direction: Vec3,
    range: f32,
    duration: f32,
) -> Entity {
    let mut guard = state();
    let st = &mut *guard;
    if world.is_null() || st.instance_count as usize >= MAX_HITBOXES {
        return Entity::new(0, 0);
    }
    // SAFETY: `world` is non-null and live (the caller's contract).
    let entity = unsafe { ecs_create_entity(world) };
    if entity.id() == 0 {
        return Entity::new(0, 0);
    }
    let mut hitbox = sphere_hitbox(range, 0, st.current_time);
    hitbox.active = true;
    hitbox.is_trigger = true;
    hitbox.world_position = position;
    hitbox.last_update_time = st.current_time;

    // SAFETY: the ECS copies a `HitboxComponent` from this pointer.
    unsafe {
        ecs_add_component(
            world,
            entity,
            HITBOX_COMPONENT_ID,
            (&raw const hitbox).cast::<c_void>(),
        );
    }

    let slot = st.instance_count as usize;
    st.instances[slot] = HitboxInstance {
        entity,
        hitbox,
        last_position: position,
        is_active: true,
        lifetime: TimerComponent {
            duration,
            time_remaining: duration,
            is_active: true,
            loops: false,
            elapsed_time: 0.0,
        },
    };
    st.instance_count += 1;

    clog!(
        DEBUG,
        c"Created temporary hitbox entity %u (range: %.2f, duration: %.2f)",
        entity.id(),
        f64::from(range),
        f64::from(duration)
    );
    entity
}

/// A sphere hitbox as `hitbox_create_sphere` builds it.
fn sphere_hitbox(radius: f32, team_id: u32, now: f64) -> HitboxComponent {
    HitboxComponent {
        shape: HitboxShape::Sphere,
        offset: ZERO,
        data: HitboxData {
            sphere: SphereShape {
                radius: 0.001_f32.max(radius),
                _pad: [0.0; 2],
            },
        },
        team_id,
        active: true,
        is_trigger: false,
        damage_multiplier: 1.0,
        world_position: ZERO,
        last_update_time: now,
    }
}

/// `hitbox_create_sphere`.
#[unsafe(no_mangle)]
pub extern "C" fn hitbox_create_sphere(radius: f32, team_id: u32) -> HitboxComponent {
    sphere_hitbox(radius, team_id, state().current_time)
}

/// `hitbox_create_box`.
#[unsafe(no_mangle)]
pub extern "C" fn hitbox_create_box(half_extents: Vec3, team_id: u32) -> HitboxComponent {
    HitboxComponent {
        shape: HitboxShape::Box,
        offset: ZERO,
        data: HitboxData {
            boxed: BoxShape { half_extents },
        },
        team_id,
        active: true,
        is_trigger: false,
        damage_multiplier: 1.0,
        world_position: ZERO,
        last_update_time: state().current_time,
    }
}

/// `hitbox_create_capsule`.
#[unsafe(no_mangle)]
pub extern "C" fn hitbox_create_capsule(radius: f32, height: f32, team_id: u32) -> HitboxComponent {
    HitboxComponent {
        shape: HitboxShape::Capsule,
        offset: ZERO,
        data: HitboxData {
            capsule: CapsuleShape {
                radius: 0.001_f32.max(radius),
                height: 0.001_f32.max(height),
                _pad: 0.0,
            },
        },
        team_id,
        active: true,
        is_trigger: false,
        damage_multiplier: 1.0,
        world_position: ZERO,
        last_update_time: state().current_time,
    }
}

/// `hitbox_activate`.
///
/// # Safety
/// `hitbox` is NULL or points at a live `HitboxComponent`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn hitbox_activate(hitbox: *mut HitboxComponent) {
    // SAFETY: per the contract above.
    if let Some(h) = unsafe { hitbox.as_mut() } {
        h.active = true;
        h.last_update_time = state().current_time;
        clog!(DEBUG, c"Activated hitbox");
    }
}

/// `hitbox_deactivate`.
///
/// # Safety
/// `hitbox` is NULL or points at a live `HitboxComponent`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn hitbox_deactivate(hitbox: *mut HitboxComponent) {
    // SAFETY: per the contract above.
    if let Some(h) = unsafe { hitbox.as_mut() } {
        h.active = false;
    }
}

/// `hitbox_set_active`.
///
/// # Safety
/// `hitbox` is NULL or points at a live `HitboxComponent`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn hitbox_set_active(hitbox: *mut HitboxComponent, active: bool) {
    // SAFETY: per the contract above.
    if let Some(h) = unsafe { hitbox.as_mut() } {
        h.active = active;
    }
}

/// `hitbox_system_raycast`: the closest hit along `[start, end]`, skipping
/// `source_entity`. The out pointers may be NULL.
///
/// # Safety
/// Each pointer is NULL or valid for its type.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn hitbox_system_raycast(
    start: *const Vec3,
    end: *const Vec3,
    source_entity: Entity,
    out_hit_point: *mut Vec3,
    out_hit_normal: *mut Vec3,
    out_hit_entity: *mut Entity,
) -> bool {
    // SAFETY: per the contract above.
    let (Some(start), Some(end)) = (unsafe { start.as_ref() }, unsafe { end.as_ref() }) else {
        return false;
    };
    let Some((point, normal, entity)) = raycast(start, end, source_entity) else {
        return false;
    };
    // SAFETY: non-NULL out pointers are valid per the contract.
    unsafe {
        if let Some(p) = out_hit_point.as_mut() {
            *p = point;
        }
        if let Some(n) = out_hit_normal.as_mut() {
            *n = normal;
        }
        if let Some(e) = out_hit_entity.as_mut() {
            *e = entity;
        }
    }
    true
}

/// `hitbox_system_query_sphere`: writes up to `max_entities` active hitboxes
/// that overlap the sphere, skipping `source_entity`, and returns the count.
///
/// # Safety
/// `center` is NULL or valid; `out_entities` is NULL or valid for
/// `max_entities` entries.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn hitbox_system_query_sphere(
    center: *const Vec3,
    radius: f32,
    source_entity: Entity,
    out_entities: *mut Entity,
    max_entities: u32,
) -> u32 {
    // SAFETY: per the contract above.
    let Some(center) = (unsafe { center.as_ref() }) else {
        return 0;
    };
    if out_entities.is_null() {
        return 0;
    }
    let found = query_sphere(center, radius, source_entity, max_entities as usize);
    for (i, e) in found.iter().enumerate() {
        // SAFETY: `i < max_entities`, and the caller sized the buffer for it.
        unsafe { out_entities.add(i).write(*e) };
    }
    found.len() as u32
}
