//! `src/engine/gameplay/combat/projectile.c`, ported to Rust: projectile
//! components (gravity, drag, homing, penetration, bounce, explosions and
//! sticking), the per-frame physics with swept raycasts against hitboxes and
//! the ground, and the damage and status effects a hit applies.
//!
//! Projectile state lives in one process-wide `Mutex`, as the C file-scope
//! globals did. The hitbox and damage calls go through the hitbox module and
//! the C damage system; the status effects come from `engine_gameplay_status`.

use core::ffi::{c_char, c_int, c_void};
use std::sync::{Mutex, MutexGuard, PoisonError};

use engine_ecs::{
    Entity, World, ecs_add_component, ecs_create_entity, ecs_destroy_entity, ecs_get_component,
};
use engine_gameplay_status::status::{
    EFFECT_BURNING, EFFECT_FREEZING, EFFECT_POISON, status_sys_apply_effect_with_source,
};

use crate::c::{
    DAMAGE_TYPE_FIRE, DAMAGE_TYPE_ICE, DAMAGE_TYPE_MAGIC, DAMAGE_TYPE_PHYSICAL, DAMAGE_TYPE_POISON,
    DAMAGE_TYPE_PROJECTILE, PROJECTILE_COMPONENT_ID, TRANSFORM_COMPONENT_ID, clog,
    damage_event_create,
};
use crate::hitbox;
use crate::vec::{self, Vec3, ZERO, v};

/// `MAX_PROJECTILES`.
pub const MAX_PROJECTILES: usize = 2048;
/// Previous positions kept per projectile (`PROJECTILE_RAYCAST_STEPS`).
const RAYCAST_STEPS: usize = 8;
/// `PROJECTILE_MIN_LIFETIME`.
const MIN_LIFETIME: f32 = 0.1;
/// `PROJECTILE_DEFAULT_GRAVITY`.
const DEFAULT_GRAVITY: f32 = -9.81;
/// Hitboxes one explosion can reach (`hit_entities[64]`).
const EXPLOSION_TARGETS: usize = 64;

/// `ProjectileBehavior`: what a projectile does when it hits something.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProjectileBehavior {
    /// `PROJECTILE_BEHAVIOR_DESTROY`: destroyed on the first hit.
    Destroy = 0,
    /// `PROJECTILE_BEHAVIOR_PIERCE`: passes through up to `penetration_count`.
    Pierce = 1,
    /// `PROJECTILE_BEHAVIOR_BOUNCE`: reflects off surfaces.
    Bounce = 2,
    /// `PROJECTILE_BEHAVIOR_EXPLODE`: explodes on impact.
    Explode = 3,
    /// `PROJECTILE_BEHAVIOR_STICK`: stops dead on impact.
    Stick = 4,
}

/// `ProjectileComponent`. Field order and layout match the C struct, because
/// the ECS stores a copy of it.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProjectileComponent {
    /// `velocity`.
    pub velocity: Vec3,
    /// `speed`.
    pub speed: f32,
    /// `max_speed`.
    pub max_speed: f32,
    /// `gravity_scale`.
    pub gravity_scale: f32,
    /// `drag`.
    pub drag: f32,
    /// `is_homing`.
    pub is_homing: bool,
    /// `homing_target`.
    pub homing_target: Entity,
    /// `homing_strength`.
    pub homing_strength: f32,
    /// `homing_delay`.
    pub homing_delay: f32,
    /// `lifetime`.
    pub lifetime: f32,
    /// `age`.
    pub age: f32,
    /// `behavior`.
    pub behavior: ProjectileBehavior,
    /// `penetration_count`.
    pub penetration_count: u32,
    /// `current_penetrations`.
    pub current_penetrations: u32,
    /// `collision_radius`.
    pub collision_radius: f32,
    /// `check_terrain`.
    pub check_terrain: bool,
    /// `source`: the entity that fired it.
    pub source: Entity,
    /// `damage`.
    pub damage: f32,
    /// `damage_type` (`DamageType`).
    pub damage_type: u32,
    /// `knockback`.
    pub knockback: f32,
    /// `trail_length`.
    pub trail_length: f32,
    /// `emit_light`.
    pub emit_light: bool,
    /// `light_color`.
    pub light_color: Vec3,
    /// `explosion_radius`.
    pub explosion_radius: f32,
    /// `explosion_damage`.
    pub explosion_damage: f32,
    /// `explosion_falloff`.
    pub explosion_falloff: bool,
    /// `last_position`.
    pub last_position: Vec3,
    /// `has_collided`.
    pub has_collided: bool,
    /// `last_hit_entity`.
    pub last_hit_entity: Entity,
}

/// One live projectile, as the system tracks it.
#[derive(Clone, Copy)]
struct ProjectileInstance {
    entity: Entity,
    projectile: ProjectileComponent,
    previous_positions: [Vec3; RAYCAST_STEPS],
    position_index: u32,
    is_active: bool,
}

impl ProjectileComponent {
    /// The `{0}` initialiser.
    const ZERO: ProjectileComponent = ProjectileComponent {
        velocity: ZERO,
        speed: 0.0,
        max_speed: 0.0,
        gravity_scale: 0.0,
        drag: 0.0,
        is_homing: false,
        homing_target: Entity::new(0, 0),
        homing_strength: 0.0,
        homing_delay: 0.0,
        lifetime: 0.0,
        age: 0.0,
        behavior: ProjectileBehavior::Destroy,
        penetration_count: 0,
        current_penetrations: 0,
        collision_radius: 0.0,
        check_terrain: false,
        source: Entity::new(0, 0),
        damage: 0.0,
        damage_type: 0,
        knockback: 0.0,
        trail_length: 0.0,
        emit_light: false,
        light_color: ZERO,
        explosion_radius: 0.0,
        explosion_damage: 0.0,
        explosion_falloff: false,
        last_position: ZERO,
        has_collided: false,
        last_hit_entity: Entity::new(0, 0),
    };
}

impl ProjectileInstance {
    const EMPTY: ProjectileInstance = ProjectileInstance {
        entity: Entity::new(0, 0),
        projectile: ProjectileComponent::ZERO,
        previous_positions: [ZERO; RAYCAST_STEPS],
        position_index: 0,
        is_active: false,
    };
}

/// The file-scope state of projectile.c.
struct State {
    instances: [ProjectileInstance; MAX_PROJECTILES],
    instance_count: u32,
    is_initialized: bool,
    current_time: f64,
    gravity: Vec3,
}

static STATE: Mutex<State> = Mutex::new(State {
    instances: [ProjectileInstance::EMPTY; MAX_PROJECTILES],
    instance_count: 0,
    is_initialized: false,
    current_time: 0.0,
    gravity: ZERO,
});

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Resets the system fields, as `memset` did in C.
fn reset(st: &mut State) {
    st.instances = [ProjectileInstance::EMPTY; MAX_PROJECTILES];
    st.instance_count = 0;
    st.is_initialized = false;
    st.current_time = 0.0;
    st.gravity = ZERO;
}

/// `fmaxf(0, fminf(1, x))`: clamps to 0..1, NaN becomes 0.
fn clamp01(x: f32) -> f32 {
    0.0_f32.max(1.0_f32.min(x))
}

/// `calculate_homing_direction`: steers the current direction towards the
/// target, by `strength`.
fn calculate_homing_direction(
    current_pos: &Vec3,
    target_pos: &Vec3,
    current_vel: &Vec3,
    homing_strength: f32,
) -> Vec3 {
    let to_target = vec::sub(*target_pos, *current_pos);
    let desired_direction = vec::normalize(to_target);
    let current_direction = vec::normalize(*current_vel);
    let homing_direction = vec::lerp(current_direction, desired_direction, homing_strength);
    vec::normalize(homing_direction)
}

/// `projectile_resolve_target_position`: the target's transform position.
/// None when there is no world, no target, or no transform component.
///
/// # Safety
/// `world` is NULL or points at a live ECS world.
unsafe fn resolve_target_position(world: *mut World, target: Entity) -> Option<Vec3> {
    if world.is_null() || target.id() == 0 {
        return None;
    }
    // SAFETY: `world` is live, and the transform's first field is `position`
    // (`TransformComponent`), so a non-NULL result points at a `Vec3`.
    let transform =
        unsafe { ecs_get_component(world, target, TRANSFORM_COMPONENT_ID) }.cast::<Vec3>();
    // SAFETY: as above.
    unsafe { transform.as_ref() }.copied()
}

/// `projectile_raycast`: the nearer of the closest hitbox and the ground
/// plane (y = 0) along `[start, end]`. Returns (point, normal, entity).
fn raycast(start: &Vec3, end: &Vec3, source: Entity) -> Option<(Vec3, Vec3, Entity)> {
    let mut ground = None;
    if start.y > 0.0 && end.y <= 0.0 {
        let t = start.y / (start.y - end.y);
        ground = Some(v(
            start.x + t * (end.x - start.x),
            0.0,
            start.z + t * (end.z - start.z),
        ));
    }
    if let Some((ep, en, ee)) = hitbox::raycast(start, end, source) {
        let entity_dist_sq = vec::distance_sq(*start, ep);
        let ground_dist_sq = match ground {
            Some(g) => vec::distance_sq(*start, g),
            None => 1.0e30,
        };
        if entity_dist_sq < ground_dist_sq {
            return Some((ep, en, ee));
        }
    }
    ground.map(|g| (g, v(0.0, 1.0, 0.0), Entity::new(0, 0)))
}

/// `projectile_apply_explosion`: damages every hitbox within `radius`.
fn apply_explosion(position: &Vec3, radius: f32, damage: f32, source: Entity) {
    clog!(
        DEBUG,
        c"Explosion at (%.2f, %.2f, %.2f) radius %.2f damage %.1f",
        f64::from(position.x),
        f64::from(position.y),
        f64::from(position.z),
        f64::from(radius),
        f64::from(damage)
    );
    for target in hitbox::query_sphere(position, radius, source, EXPLOSION_TARGETS) {
        emit_damage(source, target, damage, DAMAGE_TYPE_FIRE);
    }
}

/// `damage_event_create` from the C damage system.
fn emit_damage(source: Entity, target: Entity, amount: f32, damage_type: u32) {
    // SAFETY: the C damage system; the event it returns belongs to it.
    let _ = unsafe { damage_event_create(source, target, amount, damage_type) };
}

/// `projectile_handle_collision`. Applies the behaviour, then the hit damage
/// and any type-specific status effect.
fn handle_collision(
    proj: &mut ProjectileComponent,
    is_active: &mut bool,
    entity: Entity,
    hit_point: &Vec3,
    hit_normal: &Vec3,
    hit_entity: Entity,
) {
    proj.has_collided = true;
    proj.last_hit_entity = hit_entity;
    clog!(
        DEBUG,
        c"Projectile collision: entity %u hit entity %u at (%.2f, %.2f, %.2f)",
        entity.id(),
        hit_entity.id(),
        f64::from(hit_point.x),
        f64::from(hit_point.y),
        f64::from(hit_point.z)
    );

    match proj.behavior {
        ProjectileBehavior::Destroy => *is_active = false,
        ProjectileBehavior::Pierce => {
            proj.current_penetrations = proj.current_penetrations.wrapping_add(1);
            if proj.current_penetrations >= proj.penetration_count {
                *is_active = false;
            }
        }
        ProjectileBehavior::Bounce => {
            let reflected = vec::reflect(proj.velocity, *hit_normal);
            // Energy lost on each bounce.
            proj.velocity = vec::cmul(reflected, v(0.8, 0.8, 0.8));
        }
        ProjectileBehavior::Explode => {
            apply_explosion(
                hit_point,
                proj.explosion_radius,
                proj.explosion_damage,
                proj.source,
            );
            *is_active = false;
        }
        ProjectileBehavior::Stick => proj.velocity = ZERO,
    }

    if hit_entity.id() != 0 {
        emit_damage(proj.source, hit_entity, proj.damage, proj.damage_type);
        clog!(
            DEBUG,
            c"Applied %.1f damage (type: %d) to entity %u",
            f64::from(proj.damage),
            proj.damage_type as c_int,
            hit_entity.id()
        );
        // Fire, ice and poison projectiles also apply their status effect.
        let target = u64::from(hit_entity.id());
        let source = u64::from(proj.source.id());
        match proj.damage_type {
            DAMAGE_TYPE_FIRE => {
                status_sys_apply_effect_with_source(target, EFFECT_BURNING, 5.0, 1.0, source);
                clog!(
                    DEBUG,
                    c"Applied BURNING effect to entity %u from fire projectile",
                    hit_entity.id()
                );
            }
            DAMAGE_TYPE_ICE => {
                status_sys_apply_effect_with_source(target, EFFECT_FREEZING, 3.0, 0.5, source);
                clog!(
                    DEBUG,
                    c"Applied FREEZING effect to entity %u from ice projectile",
                    hit_entity.id()
                );
            }
            DAMAGE_TYPE_POISON => {
                status_sys_apply_effect_with_source(target, EFFECT_POISON, 10.0, 0.5, source);
                clog!(
                    DEBUG,
                    c"Applied POISON effect to entity %u from poison projectile",
                    hit_entity.id()
                );
            }
            _ => {}
        }
    }
}

/// `projectile_update_physics`: one step of gravity, drag, speed clamp,
/// homing, and the swept collision from the last position to the new one.
///
/// # Safety
/// `world` is NULL or points at a live ECS world.
unsafe fn update_physics(world: *mut World, inst: &mut ProjectileInstance, gravity: Vec3, dt: f32) {
    // Remember where the projectile was, for the ring of previous positions.
    let last = inst.projectile.last_position;
    inst.previous_positions[inst.position_index as usize] = last;
    inst.position_index = (inst.position_index + 1) % RAYCAST_STEPS as u32;

    let mut p = inst.projectile;

    if p.gravity_scale > 0.0 {
        let gs = p.gravity_scale;
        let gravity_force = vec::cmul(gravity, v(gs, gs, gs));
        p.velocity = vec::add(p.velocity, vec::cmul(gravity_force, v(dt, dt, dt)));
    }

    if p.drag > 0.0 {
        let drag_factor = (1.0 - p.drag * dt).max(0.0);
        p.velocity = vec::cmul(p.velocity, v(drag_factor, drag_factor, drag_factor));
    }

    let current_speed = vec::length(p.velocity);
    if current_speed > p.max_speed {
        let ms = p.max_speed;
        p.velocity = vec::cmul(vec::normalize(p.velocity), v(ms, ms, ms));
    }

    // Integrate from the previous position.
    let mut new_position = vec::add(p.last_position, vec::cmul(p.velocity, v(dt, dt, dt)));

    if p.is_homing && p.homing_target.id() != 0 && p.age >= p.homing_delay {
        // SAFETY: `world` is NULL or live (the caller's contract).
        if let Some(target_position) = unsafe { resolve_target_position(world, p.homing_target) } {
            let homing_dir = calculate_homing_direction(
                &p.last_position,
                &target_position,
                &p.velocity,
                p.homing_strength,
            );
            p.velocity = vec::cmul(homing_dir, v(current_speed, current_speed, current_speed));
        }
    }

    if p.check_terrain || p.collision_radius > 0.0 {
        if let Some((hit_point, hit_normal, hit_entity)) =
            raycast(&p.last_position, &new_position, p.source)
        {
            handle_collision(
                &mut p,
                &mut inst.is_active,
                inst.entity,
                &hit_point,
                &hit_normal,
                hit_entity,
            );
            if p.behavior == ProjectileBehavior::Bounce {
                // Leave the surface, so the next step does not hit it again.
                new_position = vec::add(hit_point, vec::mul(hit_normal, 0.01));
            } else if p.behavior != ProjectileBehavior::Pierce {
                new_position = hit_point;
            }
        }
    }

    p.last_position = new_position;
    p.age += dt;
    inst.projectile = p;

    if p.age >= p.lifetime {
        inst.is_active = false;
        clog!(
            DEBUG,
            c"Projectile %u expired after %.2f seconds",
            inst.entity.id(),
            f64::from(p.age)
        );
    }
}

/// `projectile_find_instance`: the first live instance for this entity id.
fn find_instance(st: &State, entity: Entity) -> Option<&ProjectileInstance> {
    st.instances[..st.instance_count as usize]
        .iter()
        .find(|i| i.entity.id() == entity.id())
}

/// The `DamageType` a fresh projectile starts with.
const DEFAULT_DAMAGE_TYPE: u32 = DAMAGE_TYPE_PROJECTILE;

// ---------------------------------------------------------------------------
// Public C API
// ---------------------------------------------------------------------------

/// `projectile_create`: a projectile with the default settings.
#[unsafe(no_mangle)]
pub extern "C" fn projectile_create(velocity: Vec3, lifetime: f32) -> ProjectileComponent {
    let speed = vec::length(velocity);
    ProjectileComponent {
        velocity,
        speed,
        max_speed: speed * 2.0,
        lifetime: MIN_LIFETIME.max(lifetime),
        age: 0.0,
        behavior: ProjectileBehavior::Destroy,
        penetration_count: 1,
        current_penetrations: 0,
        collision_radius: 0.1,
        check_terrain: true,
        gravity_scale: 1.0,
        drag: 0.0,
        damage: 10.0,
        damage_type: DEFAULT_DAMAGE_TYPE,
        knockback: 0.0,
        trail_length: 1.0,
        emit_light: false,
        light_color: v(1.0, 1.0, 1.0),
        explosion_radius: 0.0,
        explosion_damage: 0.0,
        explosion_falloff: true,
        last_position: ZERO,
        has_collided: false,
        last_hit_entity: Entity::new(0, 0),
        ..ProjectileComponent::ZERO
    }
}

/// `projectile_create_arrow`: sticks where it lands, 3 seconds.
#[unsafe(no_mangle)]
pub extern "C" fn projectile_create_arrow(velocity: Vec3, damage: f32) -> ProjectileComponent {
    let mut proj = projectile_create(velocity, 3.0);
    proj.damage = damage;
    proj.damage_type = DAMAGE_TYPE_PHYSICAL;
    proj.behavior = ProjectileBehavior::Stick;
    proj.gravity_scale = 0.5;
    proj.drag = 0.02;
    proj.collision_radius = 0.05;
    proj.trail_length = 0.5;
    proj
}

/// `projectile_create_fireball`: explodes on impact, no gravity, 2 seconds.
#[unsafe(no_mangle)]
pub extern "C" fn projectile_create_fireball(
    velocity: Vec3,
    damage: f32,
    explosion_radius: f32,
) -> ProjectileComponent {
    let mut proj = projectile_create(velocity, 2.0);
    proj.damage = damage;
    proj.damage_type = DAMAGE_TYPE_FIRE;
    proj.behavior = ProjectileBehavior::Explode;
    proj.gravity_scale = 0.0;
    proj.drag = 0.005;
    proj.collision_radius = 0.3;
    proj.explosion_radius = explosion_radius;
    proj.explosion_damage = damage * 0.5;
    proj.explosion_falloff = true;
    proj.emit_light = true;
    proj.light_color = v(1.0, 0.5, 0.0);
    proj.trail_length = 2.0;
    proj
}

/// `projectile_create_homing`: steers towards `target`, 5 seconds.
#[unsafe(no_mangle)]
pub extern "C" fn projectile_create_homing(
    velocity: Vec3,
    target: Entity,
    damage: f32,
) -> ProjectileComponent {
    let mut proj = projectile_create(velocity, 5.0);
    proj.damage = damage;
    proj.damage_type = DAMAGE_TYPE_MAGIC;
    proj.behavior = ProjectileBehavior::Destroy;
    proj.gravity_scale = 0.0;
    proj.drag = 0.01;
    proj.is_homing = true;
    proj.homing_target = target;
    proj.homing_strength = 0.5;
    proj.homing_delay = 0.5;
    proj.emit_light = true;
    proj.light_color = v(0.5, 0.0, 1.0);
    proj.trail_length = 1.5;
    proj
}

/// `projectile_set_homing`: clamps the strength to 0..1.
///
/// # Safety
/// `proj` is NULL or points at a live `ProjectileComponent`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn projectile_set_homing(
    proj: *mut ProjectileComponent,
    target: Entity,
    strength: f32,
) {
    // SAFETY: per the contract above.
    if let Some(p) = unsafe { proj.as_mut() } {
        p.is_homing = true;
        p.homing_target = target;
        p.homing_strength = clamp01(strength);
        clog!(
            DEBUG,
            c"Set projectile homing to entity %u with strength %.2f",
            target.id(),
            f64::from(strength)
        );
    }
}

/// `projectile_set_gravity`.
///
/// # Safety
/// `proj` is NULL or points at a live `ProjectileComponent`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn projectile_set_gravity(
    proj: *mut ProjectileComponent,
    gravity_scale: f32,
) {
    // SAFETY: per the contract above.
    if let Some(p) = unsafe { proj.as_mut() } {
        p.gravity_scale = 0.0_f32.max(gravity_scale);
        clog!(
            DEBUG,
            c"Set projectile gravity scale to %.2f",
            f64::from(gravity_scale)
        );
    }
}

/// `projectile_set_drag`: clamps the drag to 0..1.
///
/// # Safety
/// `proj` is NULL or points at a live `ProjectileComponent`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn projectile_set_drag(proj: *mut ProjectileComponent, drag: f32) {
    // SAFETY: per the contract above.
    if let Some(p) = unsafe { proj.as_mut() } {
        p.drag = clamp01(drag);
        clog!(DEBUG, c"Set projectile drag to %.3f", f64::from(drag));
    }
}

/// `projectile_set_behavior`.
///
/// # Safety
/// `proj` is NULL or points at a live `ProjectileComponent`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn projectile_set_behavior(
    proj: *mut ProjectileComponent,
    behavior: ProjectileBehavior,
) {
    // SAFETY: per the contract above.
    if let Some(p) = unsafe { proj.as_mut() } {
        p.behavior = behavior;
        clog!(DEBUG, c"Set projectile behavior to %d", behavior as c_int);
    }
}

/// `projectile_set_penetration`: resets the penetration count.
///
/// # Safety
/// `proj` is NULL or points at a live `ProjectileComponent`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn projectile_set_penetration(proj: *mut ProjectileComponent, count: u32) {
    // SAFETY: per the contract above.
    if let Some(p) = unsafe { proj.as_mut() } {
        p.penetration_count = count;
        p.current_penetrations = 0;
        clog!(DEBUG, c"Set projectile penetration count to %u", count);
    }
}

/// `projectile_set_explosion`.
///
/// # Safety
/// `proj` is NULL or points at a live `ProjectileComponent`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn projectile_set_explosion(
    proj: *mut ProjectileComponent,
    radius: f32,
    damage: f32,
) {
    // SAFETY: per the contract above.
    if let Some(p) = unsafe { proj.as_mut() } {
        p.explosion_radius = 0.0_f32.max(radius);
        p.explosion_damage = 0.0_f32.max(damage);
        p.explosion_falloff = true;
        clog!(
            DEBUG,
            c"Set projectile explosion: radius %.2f, damage %.1f",
            f64::from(radius),
            f64::from(damage)
        );
    }
}

/// `projectile_set_light`.
///
/// # Safety
/// `proj` is NULL or points at a live `ProjectileComponent`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn projectile_set_light(
    proj: *mut ProjectileComponent,
    emit_light: bool,
    color: Vec3,
) {
    // SAFETY: per the contract above.
    if let Some(p) = unsafe { proj.as_mut() } {
        p.emit_light = emit_light;
        p.light_color = color;
        let state_text: *const c_char = if emit_light {
            c"enabled".as_ptr()
        } else {
            c"disabled".as_ptr()
        };
        clog!(
            DEBUG,
            c"Set projectile light: %s, color (%.2f, %.2f, %.2f)",
            state_text,
            f64::from(color.x),
            f64::from(color.y),
            f64::from(color.z)
        );
    }
}

/// `projectile_system_init`. Repeated calls only warn.
#[unsafe(no_mangle)]
pub extern "C" fn projectile_system_init(_world: *mut World) -> bool {
    let mut st = state();
    if st.is_initialized {
        clog!(WARN, c"Projectile system already initialized");
        return true;
    }
    reset(&mut st);
    st.is_initialized = true;
    st.current_time = 0.0;
    st.gravity = v(0.0, DEFAULT_GRAVITY, 0.0);
    clog!(INFO, c"Projectile system initialized");
    true
}

/// `projectile_system_shutdown`.
#[unsafe(no_mangle)]
pub extern "C" fn projectile_system_shutdown() {
    let mut st = state();
    if !st.is_initialized {
        return;
    }
    reset(&mut st);
    clog!(INFO, c"Projectile system shutdown");
}

/// `projectile_system_update`: steps every projectile. An inactive one is
/// destroyed, with its entity, and removed.
///
/// # Safety
/// `world` is NULL or points at a live ECS world.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn projectile_system_update(world: *mut World, delta_time: f32) {
    let mut guard = state();
    let st = &mut *guard;
    if !st.is_initialized {
        return;
    }
    st.current_time += f64::from(delta_time);
    let gravity = st.gravity;

    let mut i = 0usize;
    while i < st.instance_count as usize {
        if !st.instances[i].is_active {
            let entity = st.instances[i].entity;
            // SAFETY: `world` is NULL or live (the caller's contract).
            unsafe { ecs_destroy_entity(world, entity) };
            remove_instance(st, i);
            continue;
        }
        if !world.is_null() {
            // Homing edits land on the ECS copy; pick them up before stepping.
            // SAFETY: `world` is live.
            let authored = unsafe {
                ecs_get_component(world, st.instances[i].entity, PROJECTILE_COMPONENT_ID)
            }
            .cast::<ProjectileComponent>();
            // SAFETY: a non-NULL result is the entity's ProjectileComponent.
            if let Some(a) = unsafe { authored.as_ref() } {
                let p = &mut st.instances[i].projectile;
                p.is_homing = a.is_homing;
                p.homing_target = a.homing_target;
                p.homing_strength = a.homing_strength;
                p.homing_delay = a.homing_delay;
            }
        }
        // SAFETY: `world` is NULL or live (the caller's contract).
        unsafe { update_physics(world, &mut st.instances[i], gravity, delta_time) };
        i += 1;
    }
}

/// `remove_instance` (projectile.c): the last instance moves into the freed slot.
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

/// `projectile_spawn`: a projectile entity fired from `position` along
/// `direction` at `speed`. Returns the entity, or `Entity(0)` on failure.
///
/// # Safety
/// `world` is NULL or points at a live ECS world.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn projectile_spawn(
    world: *mut World,
    position: Vec3,
    direction: Vec3,
    speed: f32,
    source: Entity,
    damage: f32,
) -> Entity {
    let mut guard = state();
    let st = &mut *guard;
    if world.is_null() || st.instance_count as usize >= MAX_PROJECTILES {
        return Entity::new(0, 0);
    }
    // SAFETY: `world` is non-null and live (the caller's contract).
    let entity = unsafe { ecs_create_entity(world) };
    if entity.id() == 0 {
        return Entity::new(0, 0);
    }
    let dir = vec::normalize(direction);
    let velocity = vec::cmul(dir, v(speed, speed, speed));
    let mut proj = projectile_create(velocity, 5.0);
    proj.speed = speed;
    proj.max_speed = speed * 2.0;
    proj.source = source;
    proj.damage = damage;
    proj.damage_type = DAMAGE_TYPE_PROJECTILE;
    proj.behavior = ProjectileBehavior::Destroy;
    proj.check_terrain = true;
    proj.collision_radius = 0.1;
    proj.last_position = position;
    proj.gravity_scale = 0.1;
    proj.drag = 0.01;

    // SAFETY: the ECS copies a `ProjectileComponent` from this pointer.
    unsafe {
        ecs_add_component(
            world,
            entity,
            PROJECTILE_COMPONENT_ID,
            (&raw const proj).cast::<c_void>(),
        );
    }

    let slot = st.instance_count as usize;
    st.instances[slot] = ProjectileInstance {
        entity,
        projectile: proj,
        previous_positions: [position; RAYCAST_STEPS],
        position_index: 0,
        is_active: true,
    };
    st.instance_count += 1;

    clog!(
        DEBUG,
        c"Spawned projectile entity %u (speed: %.1f, damage: %.1f)",
        entity.id(),
        f64::from(speed),
        f64::from(damage)
    );
    entity
}

/// `projectile_get_active`.
#[unsafe(no_mangle)]
pub extern "C" fn projectile_get_active(entity: Entity) -> bool {
    find_instance(&state(), entity).is_some_and(|i| i.is_active)
}

/// `projectile_get_position`: the last position, or the origin.
#[unsafe(no_mangle)]
pub extern "C" fn projectile_get_position(entity: Entity) -> Vec3 {
    find_instance(&state(), entity).map_or(ZERO, |i| i.projectile.last_position)
}

/// `projectile_get_velocity`.
#[unsafe(no_mangle)]
pub extern "C" fn projectile_get_velocity(entity: Entity) -> Vec3 {
    find_instance(&state(), entity).map_or(ZERO, |i| i.projectile.velocity)
}

/// `projectile_get_age`.
#[unsafe(no_mangle)]
pub extern "C" fn projectile_get_age(entity: Entity) -> f32 {
    find_instance(&state(), entity).map_or(0.0, |i| i.projectile.age)
}

/// `projectile_get_statistics`: active count, total spawned (every instance
/// in the table) and the mean speed of the active ones.
///
/// # Safety
/// Each pointer is NULL or valid for a write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn projectile_get_statistics(
    out_active_projectiles: *mut u32,
    out_total_spawned: *mut u32,
    out_average_speed: *mut f32,
) {
    let (Some(active), Some(total), Some(average)) = (
        // SAFETY: per the contract above.
        unsafe { out_active_projectiles.as_mut() },
        unsafe { out_total_spawned.as_mut() },
        unsafe { out_average_speed.as_mut() },
    ) else {
        return;
    };
    *active = 0;
    *total = 0;
    *average = 0.0;
    let st = state();
    let mut total_speed = 0.0f32;
    for instance in &st.instances[..st.instance_count as usize] {
        if instance.is_active {
            *active += 1;
            total_speed += vec::length(instance.projectile.velocity);
        }
        *total += 1;
    }
    if *active > 0 {
        *average = total_speed / (*active as f32);
    }
}

/// `projectile_debug_render`: logs each active projectile (no drawing yet).
///
/// # Safety
/// `world` is NULL or points at a live ECS world (unused, as in C).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn projectile_debug_render(world: *mut World) {
    if world.is_null() {
        return;
    }
    clog!(DEBUG, c"=== Projectile Debug Render ===");
    let st = state();
    for instance in &st.instances[..st.instance_count as usize] {
        if !instance.is_active {
            continue;
        }
        let name = match instance.projectile.behavior {
            ProjectileBehavior::Destroy => c"Destroy",
            ProjectileBehavior::Pierce => c"Pierce",
            ProjectileBehavior::Bounce => c"Bounce",
            ProjectileBehavior::Explode => c"Explode",
            ProjectileBehavior::Stick => c"Stick",
        };
        let p = &instance.projectile;
        clog!(
            DEBUG,
            c"Projectile %u: pos (%.2f, %.2f, %.2f) vel (%.2f, %.2f, %.2f) age %.2f [%s]",
            instance.entity.id(),
            f64::from(p.last_position.x),
            f64::from(p.last_position.y),
            f64::from(p.last_position.z),
            f64::from(p.velocity.x),
            f64::from(p.velocity.y),
            f64::from(p.velocity.z),
            f64::from(p.age),
            name.as_ptr()
        );
    }
    clog!(DEBUG, c"==============================");
}

/// `projectile_is_initialized`.
#[unsafe(no_mangle)]
pub extern "C" fn projectile_is_initialized() -> bool {
    state().is_initialized
}
