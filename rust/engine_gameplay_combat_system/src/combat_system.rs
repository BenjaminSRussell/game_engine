//! `src/engine/gameplay/combat_system_impl.c`: the combat system's setup,
//! attack constructors, combos, area effects and per-frame update.

use core::ffi::c_void;
use core::ptr;
use std::sync::{Mutex, MutexGuard, PoisonError};

use engine_ecs::{ComponentType, Entity, Query, QueryDesc, World};
use engine_gameplay_combat::hitbox::{
    hitbox_create_temporary, hitbox_system_init, hitbox_system_shutdown, hitbox_system_update,
};
use engine_gameplay_combat::projectile::{
    projectile_spawn, projectile_system_init, projectile_system_shutdown, projectile_system_update,
};
use engine_gameplay_combat::vec::{Vec3, v};
use engine_gameplay_damage::damage::{
    DamageEvent, damage_event_create, damage_system_init, damage_system_process_events,
    damage_system_shutdown,
};
use engine_gameplay_status::status::{
    status_sys_apply_effect_with_source, status_sys_init, status_sys_shutdown, status_sys_update,
};

use crate::c::{
    ABILITY_COMPONENT_ID, AREA_EFFECT_COMPONENT_ID, COMBO_COMPONENT_ID, DAMAGE_COMPONENT_ID,
    DAMAGE_FLAG_AREA_OF_EFFECT, DAMAGE_FLAG_KNOCKBACK, DAMAGE_FLAG_MAGICAL, DAMAGE_TYPE_MAGIC,
    DAMAGE_TYPE_MELEE, DAMAGE_TYPE_PROJECTILE, TRANSFORM_COMPONENT_ID, clog,
};

/// `Quat` (`math/quat.h`): `x, y, z, w`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Quat {
    /// X.
    pub x: f32,
    /// Y.
    pub y: f32,
    /// Z.
    pub z: f32,
    /// W.
    pub w: f32,
}

/// `quat_identity()`.
const QUAT_IDENTITY: Quat = Quat {
    x: 0.0,
    y: 0.0,
    z: 0.0,
    w: 1.0,
};

/// `TransformComponent` (`ecs/components/transform.h`).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct TransformComponent {
    /// World position.
    pub position: Vec3,
    /// Rotation.
    pub rotation: Quat,
    /// Scale.
    pub scale: Vec3,
}

/// `DamageComponent` (`gameplay/combat/damage.h`).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct DamageComponent {
    /// Base damage amount.
    pub base_damage: f32,
    /// `DamageType`.
    pub damage_type: u32,
    /// `DamageFlag` bits.
    pub damage_flags: u32,
    /// The entity that deals the damage.
    pub source_entity: Entity,
    /// Critical chance, 0 to 1.
    pub critical_chance: f32,
    /// Critical multiplier.
    pub critical_multiplier: f32,
    /// Armor penetration, 0 to 1.
    pub armor_penetration: f32,
    /// Knockback force.
    pub knockback_force: f32,
    /// Whether this is damage over time.
    pub is_dot: bool,
    /// DOT duration in seconds.
    pub dot_duration: f32,
    /// DOT tick interval in seconds.
    pub dot_interval: f32,
}

impl DamageComponent {
    /// A zeroed component, as C designated initialisers leave the rest.
    const ZERO: Self = Self {
        base_damage: 0.0,
        damage_type: 0,
        damage_flags: 0,
        source_entity: Entity::new(0, 0),
        critical_chance: 0.0,
        critical_multiplier: 0.0,
        armor_penetration: 0.0,
        knockback_force: 0.0,
        is_dot: false,
        dot_duration: 0.0,
        dot_interval: 0.0,
    };
}

/// `AbilityComponent` (`gameplay/combat/combat_components.h`).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct AbilityComponent {
    /// The ability.
    pub ability_id: u32,
    /// The caster.
    pub caster_entity: Entity,
    /// Remaining cooldown.
    pub current_cooldown: f32,
    /// Whether the ability is channelling.
    pub is_channeling: bool,
    /// Channel time.
    pub channel_time: f32,
}

/// `ComboComponent` (`gameplay/combat/combat_components.h`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct ComboComponent {
    /// The combo id.
    pub current_combo: u32,
    /// Time left in the combo window.
    pub combo_timer: f32,
    /// Hits so far.
    pub combo_count: u32,
    /// Whether the combo is active.
    pub is_active: bool,
}

/// `AreaEffectComponent` (`gameplay/combat/combat_components.h`).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct AreaEffectComponent {
    /// Radius.
    pub radius: f32,
    /// Remaining duration in seconds.
    pub duration: f32,
    /// Damage per second.
    pub damage_per_second: f32,
    /// `DamageType`.
    pub damage_type: u32,
    /// The entity that made the area.
    pub source_entity: Entity,
    /// Whether allies are hit.
    pub affects_allies: bool,
    /// Whether enemies are hit.
    pub affects_enemies: bool,
}

/// The queries and the world set up by `combat_system_init`.
struct State {
    /// `combat_world`, as an address; NULL when not initialised.
    world: usize,
    /// `combo_query`.
    combo_query: usize,
    /// `area_query`.
    area_query: usize,
    /// `target_query`.
    target_query: usize,
}

static STATE: Mutex<State> = Mutex::new(State {
    world: 0,
    combo_query: 0,
    area_query: 0,
    target_query: 0,
});

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `(Entity){0, 0}`.
const INVALID_ENTITY: Entity = Entity::new(0, 0);

/// `vec3_sub`.
fn vec3_sub(a: Vec3, b: Vec3) -> Vec3 {
    v(a.x - b.x, a.y - b.y, a.z - b.z)
}

/// `vec3_length`: `sqrtf(vec3_length_sq(v))`, with `vec3_dot` in the same order.
fn vec3_length(v: Vec3) -> f32 {
    (v.x * v.x + v.y * v.y + v.z * v.z).sqrt()
}

/// `ECS_QUERY_ALL(...)`: a query descriptor that matches all of `components`.
/// The array must stay alive for the `ecs_query_create` call.
fn query_all(components: &mut [ComponentType]) -> QueryDesc {
    // SAFETY: every field of `QueryDesc` is a pointer, an integer or a
    // boolean, and all-zero is a valid value for each of them.
    let mut desc: QueryDesc = unsafe { core::mem::zeroed() };
    desc.all_components = components.as_mut_ptr();
    desc.all_count = components.len() as u32;
    desc
}

/// `bool combat_system_init(World *world)`.
///
/// # Safety
///
/// `world` must be NULL or a live ECS world that outlives the combat system.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn combat_system_init(world: *mut World) -> bool {
    if world.is_null() {
        clog!(ERROR, c"Combat system: NULL world provided");
        return false;
    }

    let mut st = state();
    st.world = world as usize;

    // SAFETY: `world` is live, per the caller.
    if !hitbox_system_init(world) {
        clog!(ERROR, c"Failed to initialize hitbox system");
        return false;
    }

    // SAFETY: `damage_system_init` has no preconditions beyond its argument.
    unsafe { damage_system_init(1024) };

    // SAFETY: as above.
    if !projectile_system_init(world) {
        clog!(ERROR, c"Failed to initialize projectile system");
        hitbox_system_shutdown();
        // SAFETY: the damage system was initialised above.
        unsafe { damage_system_shutdown() };
        return false;
    }

    status_sys_init();

    let mut combo_components = [COMBO_COMPONENT_ID];
    let mut area_components = [AREA_EFFECT_COMPONENT_ID, TRANSFORM_COMPONENT_ID];
    let mut target_components = [TRANSFORM_COMPONENT_ID];
    let combo_desc = query_all(&mut combo_components);
    let area_desc = query_all(&mut area_components);
    let target_desc = query_all(&mut target_components);

    // SAFETY: `world` is live; the descriptors point at arrays that outlive
    // the calls.
    unsafe {
        st.combo_query = engine_ecs::ecs_query_create(world, &combo_desc) as usize;
        st.area_query = engine_ecs::ecs_query_create(world, &area_desc) as usize;
        st.target_query = engine_ecs::ecs_query_create(world, &target_desc) as usize;
    }

    clog!(INFO, c"Combat system initialized successfully");
    true
}

/// `void combat_system_shutdown(void)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn combat_system_shutdown() {
    let mut st = state();
    let world = st.world as *mut World;
    // SAFETY: the queries and the world were created by `combat_system_init`.
    unsafe {
        for q in [st.combo_query, st.area_query, st.target_query] {
            if q != 0 {
                engine_ecs::ecs_query_destroy(world, q as *mut Query);
            }
        }
    }
    st.combo_query = 0;
    st.area_query = 0;
    st.target_query = 0;

    status_sys_shutdown();
    // SAFETY: the subsystems were initialised by `combat_system_init`.
    projectile_system_shutdown();
    hitbox_system_shutdown();
    // SAFETY: the damage system was initialised by `combat_system_init`.
    unsafe { damage_system_shutdown() };
    st.world = 0;
    clog!(INFO, c"Combat system shutdown");
}

/// `void combat_system_update(World *world, f32 delta_time)`.
///
/// # Safety
///
/// `world` must be NULL or a live world.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn combat_system_update(world: *mut World, delta_time: f32) {
    if world.is_null() || state().world == 0 {
        return;
    }

    // SAFETY: `world` is live, per the caller.
    unsafe {
        combat_system_update_hitboxes(world, delta_time);
        projectile_system_update(world, delta_time);
        damage_system_process_events(world, f64::from(delta_time));
    }
    status_sys_update(delta_time);

    // SAFETY: as above.
    unsafe {
        combat_process_combos(world, delta_time);
        combat_process_area_effects(world, delta_time);
    }
}

/// `void combat_system_update_hitboxes(World *world, f32 delta_time)`.
///
/// # Safety
///
/// `world` must be a live world.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn combat_system_update_hitboxes(world: *mut World, delta_time: f32) {
    // SAFETY: `world` is live, per the caller.
    unsafe { hitbox_system_update(world, delta_time) };
}

/// `Entity combat_create_melee_attack(...)`: a short-lived hitbox with a
/// melee damage component.
///
/// # Safety
///
/// `world` must be NULL or a live world.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn combat_create_melee_attack(
    world: *mut World,
    attacker: Entity,
    position: Vec3,
    direction: Vec3,
    damage: f32,
    range: f32,
) -> Entity {
    if world.is_null() {
        return INVALID_ENTITY;
    }

    // SAFETY: `world` is live, per the caller.
    let hitbox_entity = unsafe { hitbox_create_temporary(world, position, direction, range, 0.5) };
    if hitbox_entity.id() == 0 {
        clog!(ERROR, c"Failed to create melee hitbox");
        return INVALID_ENTITY;
    }

    let dmg = DamageComponent {
        base_damage: damage,
        damage_type: DAMAGE_TYPE_MELEE,
        source_entity: attacker,
        damage_flags: DAMAGE_FLAG_KNOCKBACK,
        ..DamageComponent::ZERO
    };
    // SAFETY: the entity and the component were just created for `world`.
    unsafe {
        engine_ecs::ecs_add_component(
            world,
            hitbox_entity,
            DAMAGE_COMPONENT_ID,
            (&dmg as *const DamageComponent).cast::<c_void>(),
        );
    }

    hitbox_entity
}

/// `Entity combat_fire_projectile(...)`.
///
/// # Safety
///
/// `world` must be NULL or a live world.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn combat_fire_projectile(
    world: *mut World,
    source: Entity,
    position: Vec3,
    direction: Vec3,
    speed: f32,
    damage: f32,
) -> Entity {
    if world.is_null() {
        return INVALID_ENTITY;
    }

    // SAFETY: `world` is live, per the caller.
    let projectile = unsafe { projectile_spawn(world, position, direction, speed, source, damage) };
    if projectile.id() == 0 {
        clog!(ERROR, c"Failed to create projectile");
        return INVALID_ENTITY;
    }

    let dmg = DamageComponent {
        base_damage: damage,
        damage_type: DAMAGE_TYPE_PROJECTILE,
        source_entity: source,
        damage_flags: DAMAGE_FLAG_KNOCKBACK,
        ..DamageComponent::ZERO
    };
    // SAFETY: the entity and the component belong to `world`.
    unsafe {
        engine_ecs::ecs_add_component(
            world,
            projectile,
            DAMAGE_COMPONENT_ID,
            (&dmg as *const DamageComponent).cast::<c_void>(),
        );
    }

    projectile
}

/// `Entity combat_create_ability_attack(...)`: an ability entity with a
/// transform, an ability and a magic damage component. `direction` is unused.
///
/// # Safety
///
/// `world` must be NULL or a live world.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn combat_create_ability_attack(
    world: *mut World,
    caster: Entity,
    position: Vec3,
    _direction: Vec3,
    ability_id: u32,
    damage: f32,
) -> Entity {
    if world.is_null() {
        return INVALID_ENTITY;
    }

    // SAFETY: `world` is live, per the caller.
    let ability_entity = unsafe { engine_ecs::ecs_create_entity(world) };
    if ability_entity.id() == 0 {
        clog!(ERROR, c"Failed to create ability entity");
        return INVALID_ENTITY;
    }

    let transform = TransformComponent {
        position,
        rotation: QUAT_IDENTITY,
        scale: v(1.0, 1.0, 1.0),
    };
    let ability = AbilityComponent {
        ability_id,
        caster_entity: caster,
        current_cooldown: 0.0,
        is_channeling: false,
        channel_time: 0.0,
    };
    let dmg = DamageComponent {
        base_damage: damage,
        damage_type: DAMAGE_TYPE_MAGIC,
        source_entity: caster,
        damage_flags: DAMAGE_FLAG_MAGICAL | DAMAGE_FLAG_AREA_OF_EFFECT,
        ..DamageComponent::ZERO
    };

    // SAFETY: the entity was just created for `world`; each component is a
    // valid value of its type.
    unsafe {
        engine_ecs::ecs_add_component(
            world,
            ability_entity,
            TRANSFORM_COMPONENT_ID,
            (&transform as *const TransformComponent).cast::<c_void>(),
        );
        engine_ecs::ecs_add_component(
            world,
            ability_entity,
            ABILITY_COMPONENT_ID,
            (&ability as *const AbilityComponent).cast::<c_void>(),
        );
        engine_ecs::ecs_add_component(
            world,
            ability_entity,
            DAMAGE_COMPONENT_ID,
            (&dmg as *const DamageComponent).cast::<c_void>(),
        );
    }

    ability_entity
}

/// `bool combat_apply_status_effect(...)`.
///
/// # Safety
///
/// `world` must be NULL or a live world.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn combat_apply_status_effect(
    world: *mut World,
    target: Entity,
    source: Entity,
    status_id: u32,
    duration: f32,
) -> bool {
    if world.is_null() {
        return false;
    }

    status_sys_apply_effect_with_source(
        u64::from(target.id()),
        status_id,
        duration,
        1.0,
        u64::from(source.id()),
    );
    true
}

/// `void combat_create_area_effect(...)`: an area effect entity that hits
/// enemies for one frame's worth of its damage.
///
/// # Safety
///
/// `world` must be NULL or a live world.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn combat_create_area_effect(
    world: *mut World,
    center: Vec3,
    radius: f32,
    source: Entity,
    damage: f32,
    damage_type: u32,
) {
    if world.is_null() {
        return;
    }

    // SAFETY: `world` is live, per the caller.
    let area_entity = unsafe { engine_ecs::ecs_create_entity(world) };
    if area_entity.id() == 0 {
        clog!(ERROR, c"Failed to create area effect entity");
        return;
    }

    let transform = TransformComponent {
        position: center,
        rotation: QUAT_IDENTITY,
        scale: v(radius, radius, radius),
    };
    let area = AreaEffectComponent {
        radius,
        duration: 1.0,
        damage_per_second: damage,
        damage_type,
        source_entity: source,
        affects_allies: false,
        affects_enemies: true,
    };
    let dmg = DamageComponent {
        base_damage: damage,
        damage_type,
        source_entity: source,
        damage_flags: DAMAGE_FLAG_AREA_OF_EFFECT,
        ..DamageComponent::ZERO
    };

    // SAFETY: the entity was just created for `world`.
    unsafe {
        engine_ecs::ecs_add_component(
            world,
            area_entity,
            TRANSFORM_COMPONENT_ID,
            (&transform as *const TransformComponent).cast::<c_void>(),
        );
        engine_ecs::ecs_add_component(
            world,
            area_entity,
            AREA_EFFECT_COMPONENT_ID,
            (&area as *const AreaEffectComponent).cast::<c_void>(),
        );
        engine_ecs::ecs_add_component(
            world,
            area_entity,
            DAMAGE_COMPONENT_ID,
            (&dmg as *const DamageComponent).cast::<c_void>(),
        );
    }
}

/// `bool combat_start_combo(World *world, Entity attacker, u32 combo_id)`.
/// Reuses the attacker's combo component, or adds one.
///
/// # Safety
///
/// `world` must be NULL or a live world.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn combat_start_combo(
    world: *mut World,
    attacker: Entity,
    combo_id: u32,
) -> bool {
    if world.is_null() {
        return false;
    }

    let mut storage = ComboComponent::default();
    // SAFETY: `world` is live; the ECS returns NULL or the live component.
    let existing = unsafe { engine_ecs::ecs_get_component(world, attacker, COMBO_COMPONENT_ID) }
        .cast::<ComboComponent>();
    let is_new = existing.is_null();
    let combo: *mut ComboComponent = if is_new { &mut storage } else { existing };

    // SAFETY: `combo` is NULL-free and points at a live component or at `storage`.
    unsafe {
        (*combo).current_combo = combo_id;
        (*combo).combo_timer = 0.0;
        (*combo).combo_count = 0;
        (*combo).is_active = true;
    }

    if is_new {
        // SAFETY: `storage` is a valid component value.
        unsafe {
            engine_ecs::ecs_add_component(
                world,
                attacker,
                COMBO_COMPONENT_ID,
                (&storage as *const ComboComponent).cast::<c_void>(),
            );
        }
    }

    true
}

/// `bool combat_advance_combo(World *world, Entity attacker, u32 attack_id)`.
/// `attack_id` is unused.
///
/// # Safety
///
/// `world` must be NULL or a live world.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn combat_advance_combo(
    world: *mut World,
    attacker: Entity,
    _attack_id: u32,
) -> bool {
    if world.is_null() {
        return false;
    }

    // SAFETY: `world` is live; the ECS returns NULL or the live component.
    let combo = unsafe { engine_ecs::ecs_get_component(world, attacker, COMBO_COMPONENT_ID) }
        .cast::<ComboComponent>();
    if combo.is_null() {
        return false;
    }
    // SAFETY: `combo` is non-NULL and live.
    unsafe {
        if !(*combo).is_active {
            return false;
        }
        (*combo).combo_count = (*combo).combo_count.wrapping_add(1);
        (*combo).combo_timer = 2.0;
    }
    true
}

/// `void combat_process_combos(World *world, f32 delta_time)`.
///
/// # Safety
///
/// `world` must be NULL or a live world.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn combat_process_combos(world: *mut World, delta_time: f32) {
    let query = {
        let st = state();
        if world.is_null() || st.combo_query == 0 {
            return;
        }
        st.combo_query as *mut Query
    };

    // SAFETY: `query` was created by `combat_system_init` for a live world.
    unsafe { engine_ecs::ecs_query_reset(query) };
    let mut entity = INVALID_ENTITY;
    let mut components: [*mut c_void; 1] = [ptr::null_mut()];
    // SAFETY: the query and the out-arrays are valid for each call.
    while unsafe { engine_ecs::ecs_query_next(query, &mut entity, components.as_mut_ptr()) } {
        let combo = components[0].cast::<ComboComponent>();
        // SAFETY: the query yields live components of this type.
        unsafe {
            if combo.is_null() || !(*combo).is_active {
                continue;
            }
            (*combo).combo_timer -= delta_time;
            if (*combo).combo_timer <= 0.0 {
                (*combo).is_active = false;
                (*combo).combo_count = 0;
                (*combo).current_combo = 0;
            }
        }
    }
}

/// `void combat_update_status_effects(World *world, f32 delta_time)`:
/// deprecated, does nothing.
#[unsafe(no_mangle)]
pub extern "C" fn combat_update_status_effects(_world: *mut World, _delta_time: f32) {}

/// `void combat_process_area_effects(World *world, f32 delta_time)`.
///
/// # Safety
///
/// `world` must be NULL or a live world.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn combat_process_area_effects(world: *mut World, delta_time: f32) {
    let (area_query, target_query) = {
        let st = state();
        if world.is_null() || st.area_query == 0 || st.target_query == 0 {
            return;
        }
        (st.area_query as *mut Query, st.target_query as *mut Query)
    };

    // SAFETY: the queries were created by `combat_system_init` for a live world.
    unsafe { engine_ecs::ecs_query_reset(area_query) };
    let mut entity = INVALID_ENTITY;
    let mut area_components: [*mut c_void; 2] = [ptr::null_mut(); 2];
    // SAFETY: the query and the out-arrays are valid for each call.
    while unsafe {
        engine_ecs::ecs_query_next(area_query, &mut entity, area_components.as_mut_ptr())
    } {
        let area = area_components[0].cast::<AreaEffectComponent>();
        let transform = area_components[1].cast::<TransformComponent>();
        if area.is_null() || transform.is_null() {
            continue;
        }

        // SAFETY: `area` and `transform` are live components of the entity.
        unsafe {
            (*area).duration -= delta_time;
            if (*area).duration > 0.0 {
                // SAFETY: as above, for the target query.
                engine_ecs::ecs_query_reset(target_query);
                let mut target = INVALID_ENTITY;
                let mut target_components: [*mut c_void; 1] = [ptr::null_mut()];
                while engine_ecs::ecs_query_next(
                    target_query,
                    &mut target,
                    target_components.as_mut_ptr(),
                ) {
                    if target.id() == entity.id() || target.id() == (*area).source_entity.id() {
                        continue;
                    }

                    let target_transform = target_components[0].cast::<TransformComponent>();
                    let distance = vec3_sub((*target_transform).position, (*transform).position);
                    if vec3_length(distance) <= (*area).radius {
                        let event: *mut DamageEvent = damage_event_create(
                            (*area).source_entity,
                            target,
                            (*area).damage_per_second * delta_time,
                            (*area).damage_type,
                        );
                        if !event.is_null() {
                            (*event).flags = DAMAGE_FLAG_AREA_OF_EFFECT;
                        }
                    }
                }
            } else {
                engine_ecs::ecs_destroy_entity(world, entity);
            }
        }
    }
}
