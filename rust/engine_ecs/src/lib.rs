//! Entity-component-system world. Rust port of `src/engine/ecs/ecs.c`.
//!
//! The C headers (`src/engine/include/ecs/ecs.h`) stay the API: C code
//! allocates `World`, reads `Query`, `System` and `ComponentInfo` fields, and
//! keeps pointers into component storage. So this port keeps the C memory
//! model. `World` and every struct C can see are `#[repr(C)]` copies of the
//! header's definitions, and the world's internal state hangs off the same
//! `void *` fields, as Rust-owned structures. The exported functions have
//! the C names and signatures and keep the C behaviour, including its
//! quirks (destroyed entities stay in their archetype's entity list, the
//! component registry counts a slot even when registration fails), because
//! `tests/parity/ecs_parity_test.c` checks that both versions give the same
//! results on the same operation sequences.
//!
//! Every exported function is `unsafe`: it dereferences the raw pointers it
//! is given, exactly as the C version does, and has the same contract.

#![allow(
    clippy::missing_safety_doc,
    reason = "each export has the contract of the C function of the same name in ecs.h"
)]
#![allow(non_camel_case_types, non_upper_case_globals)]

mod log;
pub mod mass_ecb;
mod save;

use core::ffi::{CStr, c_char, c_void};
use core::ptr;
use std::ffi::CString;

use crate::log::{log_error, log_info};

/// `ComponentType` / `ECSComponentID` from `ecs.h`.
pub type ComponentType = u32;
/// `ECSComponentID` from `ecs.h`.
pub type ECSComponentID = u32;

/// `struct Entity { u32 id : 24; u32 generation : 8; }`.
///
/// GCC and Clang put the first bit-field in the low bits on little-endian
/// targets, so `id` is bits 0..24 and `generation` bits 24..32.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Entity {
    bits: u32,
}

impl Entity {
    /// `(Entity){id, generation}`: both values are truncated to their
    /// bit-field widths, as C does.
    #[must_use]
    pub const fn new(id: u32, generation: u32) -> Self {
        Self {
            bits: (id & 0x00FF_FFFF) | ((generation & 0xFF) << 24),
        }
    }
    /// The 24-bit id.
    #[must_use]
    pub const fn id(self) -> u32 {
        self.bits & 0x00FF_FFFF
    }
    /// The 8-bit generation.
    #[must_use]
    pub const fn generation(self) -> u32 {
        self.bits >> 24
    }
}

/// The anonymous `config` struct inside `World`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct WorldConfigFields {
    /// `max_entities`.
    pub max_entities: u32,
    /// `max_components`.
    pub max_components: u32,
    /// `max_systems`.
    pub max_systems: u32,
}

/// `typedef struct World` from `ecs.h`. The `void *` fields point at the
/// Rust-owned internal state.
#[repr(C)]
#[derive(Debug)]
pub struct World {
    /// `config`.
    pub config: WorldConfigFields,
    /// `ComponentData`.
    pub component_info: *mut c_void,
    /// `ArchetypeData`.
    pub archetypes: *mut c_void,
    /// `EntityData`.
    pub entities: *mut c_void,
    /// `SystemData`, created on first `ecs_system_create`.
    pub systems: *mut c_void,
    /// Live entities.
    pub entity_count: u32,
    /// Registered component types.
    pub component_count: u32,
    /// Live systems.
    pub system_count: u32,
}

/// Component callbacks from `ComponentInfo`.
pub type DataFn = Option<unsafe extern "C" fn(*mut c_void)>;
/// `serialize` callback from `ComponentInfo`.
pub type SerializeFn = Option<unsafe extern "C" fn(*const c_void, *mut c_char, u32)>;
/// `deserialize` callback from `ComponentInfo`.
pub type DeserializeFn = Option<unsafe extern "C" fn(*mut c_void, *const c_char)>;

/// `ComponentInfo` from `ecs.h`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct ComponentInfo {
    /// `type`.
    pub type_: ComponentType,
    /// `name`.
    pub name: *const c_char,
    /// `size`.
    pub size: u32,
    /// `alignment`.
    pub alignment: u32,
    /// `is_tag`.
    pub is_tag: bool,
    /// `default_constructor`.
    pub default_constructor: DataFn,
    /// `destructor`.
    pub destructor: DataFn,
    /// `serialize`.
    pub serialize: SerializeFn,
    /// `deserialize`.
    pub deserialize: DeserializeFn,
}

impl ComponentInfo {
    const ZERO: Self = Self {
        type_: 0,
        name: ptr::null(),
        size: 0,
        alignment: 0,
        is_tag: false,
        default_constructor: None,
        destructor: None,
        serialize: None,
        deserialize: None,
    };
}

/// `QueryDesc` from `ecs.h`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct QueryDesc {
    /// `all_components`.
    pub all_components: *mut ComponentType,
    /// `all_count`.
    pub all_count: u32,
    /// `any_components`.
    pub any_components: *mut ComponentType,
    /// `any_count`.
    pub any_count: u32,
    /// `none_components`.
    pub none_components: *mut ComponentType,
    /// `none_count`.
    pub none_count: u32,
    /// `changed_only`.
    pub changed_only: bool,
}

impl QueryDesc {
    const ZERO: Self = Self {
        all_components: ptr::null_mut(),
        all_count: 0,
        any_components: ptr::null_mut(),
        any_count: 0,
        none_components: ptr::null_mut(),
        none_count: 0,
        changed_only: false,
    };
}

/// `struct ECSQuery` (`Query`) from `ecs.h`. `matching_archetypes` points at
/// internal archetypes, as in C.
#[repr(C)]
#[derive(Debug)]
pub struct Query {
    /// `matching_archetypes`.
    pub matching_archetypes: *mut *mut Archetype,
    /// `archetype_count`.
    pub archetype_count: u32,
    /// `current_archetype`.
    pub current_archetype: u32,
    /// `current_chunk` (unused, as in C).
    pub current_chunk: *mut c_void,
    /// `current_entity`.
    pub current_entity: u32,
    /// `component_types`; NULL when the query has no `all` components.
    pub component_types: *mut ComponentType,
    /// `component_count`.
    pub component_count: u32,
    /// `component_offsets`; NULL when `component_count` is 0.
    pub component_offsets: *mut u32,
}

/// `SystemContext` from `ecs.h`.
#[repr(C)]
#[derive(Debug)]
pub struct SystemContext {
    /// `world`.
    pub world: *mut World,
    /// `query`.
    pub query: *mut Query,
    /// `delta_time`.
    pub delta_time: f32,
    /// `user_data`.
    pub user_data: *mut c_void,
}

/// `SystemFunc` from `ecs.h`.
pub type SystemFunc = Option<unsafe extern "C" fn(*mut SystemContext)>;

/// `struct ECSSystem` (`System`) from `ecs.h`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct System {
    /// `name`, owned by the world (freed by `ecs_system_destroy`).
    pub name: *const c_char,
    /// `execute`; NULL marks a free slot.
    pub execute: SystemFunc,
    /// `query`.
    pub query: QueryDesc,
    /// `priority`.
    pub priority: u32,
    /// `enabled`.
    pub enabled: bool,
    /// `parallel`.
    pub parallel: bool,
    /// `thread_affinity`.
    pub thread_affinity: u32,
    /// `execution_time`.
    pub execution_time: f64,
    /// `execution_count`.
    pub execution_count: u32,
}

impl System {
    const ZERO: Self = Self {
        name: ptr::null(),
        execute: None,
        query: QueryDesc::ZERO,
        priority: 0,
        enabled: false,
        parallel: false,
        thread_affinity: 0,
        execution_time: 0.0,
        execution_count: 0,
    };
}

/// `WorldConfig` from `ecs.h`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct WorldConfig {
    /// `max_entities`.
    pub max_entities: u32,
    /// `max_archetypes`.
    pub max_archetypes: u32,
    /// `max_systems`.
    pub max_systems: u32,
    /// `worker_threads`.
    pub worker_threads: u32,
    /// `chunk_size`.
    pub chunk_size: u32,
    /// `enable_profiling`.
    pub enable_profiling: bool,
    /// `enable_serialization`.
    pub enable_serialization: bool,
}

/// `WorldStats` from `ecs.h`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct WorldStats {
    /// `entity_count`.
    pub entity_count: u32,
    /// `archetype_count`.
    pub archetype_count: u32,
    /// `system_count`.
    pub system_count: u32,
    /// `component_type_count`.
    pub component_type_count: u32,
    /// `total_memory_usage`.
    pub total_memory_usage: u32,
    /// `chunk_count`.
    pub chunk_count: u32,
    /// `average_frame_time`.
    pub average_frame_time: f64,
    /// `peak_frame_time`.
    pub peak_frame_time: f64,
}

// ---------------------------------------------------------------------------
// Internal state (the C file's EntityRecord, EntityData, ComponentDataInternal,
// SimpleArchetype, ArchetypeData and SystemDataInternal)
// ---------------------------------------------------------------------------

/// Most component types one archetype can hold (`SimpleArchetype`'s array).
pub const MAX_ARCHETYPE_COMPONENTS: usize = 32;
/// System slots per world (`SystemDataInternal`'s array).
pub const MAX_SYSTEMS: usize = 128;

#[derive(Clone, Copy)]
struct EntityRecord {
    active: bool,
    archetype: *mut Archetype,
    index_in_chunk: u32,
    generation: u8,
}

impl EntityRecord {
    const ZERO: Self = Self {
        active: false,
        archetype: ptr::null_mut(),
        index_in_chunk: 0,
        generation: 0,
    };
}

struct EntityData {
    records: Vec<EntityRecord>,
    next_entity_id: u32,
    free_entity_ids: Vec<u32>,
    free_count: u32,
    capacity: u32,
}

struct ComponentData {
    infos: Vec<ComponentInfo>,
    count: u32,
    capacity: u32,
}

/// An archetype: the entities that have exactly one set of component types,
/// with one packed array per component type. (`SimpleArchetype` in C.)
#[derive(Debug)]
pub struct Archetype {
    component_types: [ComponentType; MAX_ARCHETYPE_COMPONENTS],
    component_count: u32,
    entity_capacity: u32,
    entity_count: u32,
    entities: Vec<Entity>,
    component_data: Vec<Vec<u8>>,
    next: *mut Archetype,
}

impl Archetype {
    fn empty(capacity: u32) -> Self {
        Self {
            component_types: [0; MAX_ARCHETYPE_COMPONENTS],
            component_count: 0,
            entity_capacity: capacity,
            entity_count: 0,
            entities: vec![Entity::default(); capacity as usize],
            component_data: Vec::new(),
            next: ptr::null_mut(),
        }
    }

    fn types(&self) -> &[ComponentType] {
        &self.component_types[..self.component_count as usize]
    }
}

struct ArchetypeData {
    head: *mut Archetype,
    empty_archetype: *mut Archetype,
    count: u32,
}

struct SystemData {
    systems: [System; MAX_SYSTEMS],
    count: u32,
}

/// `World *g_ecs_world`: the most recently initialized world.
/// `ecs_query_next` reads component sizes from it, as the C version does.
#[unsafe(no_mangle)]
pub static mut g_ecs_world: *mut World = ptr::null_mut();

unsafe extern "C" {
    fn calloc(n: usize, size: usize) -> *mut c_void;
    fn free(p: *mut c_void);
}

// Accessors for the internal state. Each returns a short-lived reference;
// none is held across a call that can re-enter the ECS (system callbacks).

unsafe fn entity_data<'a>(world: *mut World) -> &'a mut EntityData {
    // SAFETY: caller checked `world` and `entities` are non-null and the
    // world was initialized by `ecs_world_init`.
    unsafe { &mut *(*world).entities.cast::<EntityData>() }
}

unsafe fn component_data<'a>(world: *mut World) -> &'a mut ComponentData {
    // SAFETY: as above, for `component_info`.
    unsafe { &mut *(*world).component_info.cast::<ComponentData>() }
}

unsafe fn archetype_data<'a>(world: *mut World) -> &'a mut ArchetypeData {
    // SAFETY: as above, for `archetypes`.
    unsafe { &mut *(*world).archetypes.cast::<ArchetypeData>() }
}

/// Size of component `type_`, read as C reads `cd->infos[type].size`.
fn component_size(cd: &ComponentData, type_: ComponentType) -> usize {
    cd.infos[type_ as usize].size as usize
}

/// `get_component_array`: the start of `type_`'s array in `arch`, or NULL.
unsafe fn component_array(arch: *mut Archetype, type_: ComponentType) -> *mut u8 {
    // SAFETY: `arch` is a live archetype of this world.
    let arch = unsafe { &mut *arch };
    for i in 0..arch.component_count as usize {
        if arch.component_types[i] == type_ {
            return arch.component_data[i].as_mut_ptr();
        }
    }
    ptr::null_mut()
}

// ---------------------------------------------------------------------------
// World management
// ---------------------------------------------------------------------------

/// `void ecs_world_init(World *world, u32 max_entities, u32 max_components, u32 max_systems)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ecs_world_init(
    world: *mut World,
    max_entities: u32,
    max_components: u32,
    max_systems: u32,
) {
    if world.is_null() {
        return;
    }
    // SAFETY: non-null, caller-owned World.
    let w = unsafe { &mut *world };
    w.config = WorldConfigFields {
        max_entities,
        max_components,
        max_systems,
    };

    let ed = EntityData {
        records: vec![EntityRecord::ZERO; max_entities as usize],
        next_entity_id: 1, // 0 is invalid
        free_entity_ids: vec![0; max_entities as usize],
        free_count: 0,
        capacity: max_entities,
    };
    w.entities = Box::into_raw(Box::new(ed)).cast();

    let cd = ComponentData {
        infos: vec![ComponentInfo::ZERO; max_components as usize],
        count: 0,
        capacity: max_components,
    };
    w.component_info = Box::into_raw(Box::new(cd)).cast();

    // Archetype 0: every new entity starts here, with no components.
    let empty = Box::into_raw(Box::new(Archetype::empty(16)));
    let ad = ArchetypeData {
        head: empty,
        empty_archetype: empty,
        count: 1,
    };
    w.archetypes = Box::into_raw(Box::new(ad)).cast();

    w.entity_count = 0;
    w.component_count = 0;
    w.system_count = 0;

    // SAFETY: single-threaded engine global, as in C.
    unsafe { g_ecs_world = world };

    log_info(format_args!(
        "[ECS] World Initialized (Capacity: {} entities)",
        max_entities as i32
    ));
}

/// Frees every archetype in the list starting at `head`.
unsafe fn free_archetypes(mut curr: *mut Archetype) {
    while !curr.is_null() {
        // SAFETY: every archetype was made by Box::into_raw and is freed once.
        let arch = unsafe { Box::from_raw(curr) };
        curr = arch.next;
    }
}

/// `void ecs_world_free(World *world)`. Like the C version it leaves
/// `world->systems` alone.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ecs_world_free(world: *mut World) {
    if world.is_null() {
        return;
    }
    // SAFETY: non-null World; each internal pointer was made by Box::into_raw.
    unsafe {
        let w = &mut *world;
        if !w.entities.is_null() {
            drop(Box::from_raw(w.entities.cast::<EntityData>()));
            w.entities = ptr::null_mut();
        }
        if !w.component_info.is_null() {
            // Registered names stay allocated, as in C (callers may hold them).
            drop(Box::from_raw(w.component_info.cast::<ComponentData>()));
            w.component_info = ptr::null_mut();
        }
        if !w.archetypes.is_null() {
            let ad = Box::from_raw(w.archetypes.cast::<ArchetypeData>());
            free_archetypes(ad.head);
            w.archetypes = ptr::null_mut();
        }
        if g_ecs_world == world {
            g_ecs_world = ptr::null_mut();
        }
    }
}

/// `World *ecs_world_create(const WorldConfig *config)`. The World comes
/// from the C allocator, so C code may also free it with `free()`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ecs_world_create(config: *const WorldConfig) -> *mut World {
    // SAFETY: calloc returns zeroed memory for one World (all fields valid
    // when zero), or NULL, which ecs_world_init ignores.
    unsafe {
        let world = calloc(1, size_of::<World>()).cast::<World>();
        if config.is_null() {
            ecs_world_init(world, 10000, 100, 50);
        } else {
            ecs_world_init(world, (*config).max_entities, 100, (*config).max_systems);
        }
        world
    }
}

/// `void ecs_world_destroy(World *world)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ecs_world_destroy(world: *mut World) {
    // SAFETY: `world` came from ecs_world_create (C allocator) or is NULL.
    unsafe {
        ecs_world_free(world);
        free(world.cast());
    }
}

/// `WorldConfig ecs_world_create_default_config(void)`.
#[unsafe(no_mangle)]
pub extern "C" fn ecs_world_create_default_config() -> WorldConfig {
    WorldConfig {
        max_entities: 10000,
        max_archetypes: 100,
        max_systems: 50,
        ..WorldConfig::default()
    }
}

// ---------------------------------------------------------------------------
// Entities
// ---------------------------------------------------------------------------

/// `Entity ecs_create_entity(World *world)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ecs_create_entity(world: *mut World) -> Entity {
    // SAFETY: pointers checked before use; internal state belongs to `world`.
    unsafe {
        if world.is_null() || (*world).entities.is_null() {
            return Entity::new(0, 0);
        }
        let ed = entity_data(world);
        let id = if ed.free_count > 0 {
            ed.free_count -= 1;
            ed.free_entity_ids[ed.free_count as usize]
        } else {
            if ed.next_entity_id >= ed.capacity {
                log_error(format_args!("[ECS] Error: Max entities reached"));
                return Entity::new(0, 0);
            }
            let id = ed.next_entity_id;
            ed.next_entity_id += 1;
            id
        };

        let rec = &mut ed.records[id as usize];
        rec.active = true;
        rec.generation = rec.generation.wrapping_add(1);

        let empty = archetype_data(world).empty_archetype;
        if !empty.is_null() {
            let arch = &mut *empty;
            if arch.entity_count >= arch.entity_capacity {
                let new_cap = arch.entity_capacity * 2;
                arch.entities.resize(new_cap as usize, Entity::default());
                arch.entity_capacity = new_cap;
            }
            rec.archetype = empty;
            rec.index_in_chunk = arch.entity_count;
            arch.entities[arch.entity_count as usize] = Entity::new(id, u32::from(rec.generation));
            arch.entity_count += 1;
        }

        (*world).entity_count = (*world).entity_count.wrapping_add(1);
        Entity::new(id, u32::from(rec.generation))
    }
}

/// `void ecs_destroy_entity(World *world, Entity entity)`. The entity stays
/// in its archetype's list, as in C.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ecs_destroy_entity(world: *mut World, entity: Entity) {
    // SAFETY: as above.
    unsafe {
        if world.is_null() || (*world).entities.is_null() {
            return;
        }
        let ed = entity_data(world);
        if entity.id() == 0 || entity.id() >= ed.capacity {
            return;
        }
        let rec = &mut ed.records[entity.id() as usize];
        if !rec.active || u32::from(rec.generation) != entity.generation() {
            return;
        }
        rec.active = false;
        ed.free_entity_ids[ed.free_count as usize] = entity.id();
        ed.free_count += 1;
        (*world).entity_count = (*world).entity_count.wrapping_sub(1);
    }
}

/// `Entity ecs_get_entity_by_id(World *world, u32 id)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ecs_get_entity_by_id(world: *mut World, id: u32) -> Entity {
    // SAFETY: as above.
    unsafe {
        if world.is_null() || (*world).entities.is_null() {
            return Entity::new(0, 0);
        }
        let ed = entity_data(world);
        if id == 0 || id >= ed.capacity {
            return Entity::new(0, 0);
        }
        Entity::new(id, u32::from(ed.records[id as usize].generation))
    }
}

/// `u32 ecs_get_max_entity_id(World *world)`: the next never-used id.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ecs_get_max_entity_id(world: *mut World) -> u32 {
    // SAFETY: as above.
    unsafe {
        if world.is_null() || (*world).entities.is_null() {
            return 0;
        }
        entity_data(world).next_entity_id
    }
}

/// `bool ecs_is_valid(World *world, Entity entity)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ecs_is_valid(world: *mut World, entity: Entity) -> bool {
    // SAFETY: as above.
    unsafe {
        if world.is_null() || (*world).entities.is_null() {
            return false;
        }
        let ed = entity_data(world);
        if entity.id() == 0 || entity.id() >= ed.capacity {
            return false;
        }
        let rec = &ed.records[entity.id() as usize];
        rec.active && u32::from(rec.generation) == entity.generation()
    }
}

/// `bool ecs_entity_exists(World *world, Entity entity)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ecs_entity_exists(world: *mut World, entity: Entity) -> bool {
    // SAFETY: same contract.
    unsafe { ecs_is_valid(world, entity) }
}

// ---------------------------------------------------------------------------
// Archetypes and components
// ---------------------------------------------------------------------------

/// `find_or_create_archetype`: the first archetype (from the list head)
/// with exactly these types in any order, or a new one pushed at the head.
unsafe fn find_or_create_archetype(world: *mut World, types: &[ComponentType]) -> *mut Archetype {
    // SAFETY: world initialized; archetype list nodes are live.
    unsafe {
        let ad = archetype_data(world);
        let mut curr = ad.head;
        while !curr.is_null() {
            let arch = &*curr;
            if arch.component_count as usize == types.len()
                && types.iter().all(|t| arch.types().contains(t))
            {
                return curr;
            }
            curr = arch.next;
        }

        // C copies into a 32-slot array; more types would overflow it.
        assert!(
            types.len() <= MAX_ARCHETYPE_COMPONENTS,
            "an entity can have at most {MAX_ARCHETYPE_COMPONENTS} component types"
        );
        let cd = component_data(world);
        let mut arch = Archetype::empty(64);
        arch.component_count = types.len() as u32;
        arch.component_types[..types.len()].copy_from_slice(types);
        arch.component_data = types
            .iter()
            .map(|&t| vec![0u8; arch.entity_capacity as usize * component_size(cd, t)])
            .collect();
        arch.next = ad.head;
        let arch = Box::into_raw(Box::new(arch));
        ad.head = arch;
        ad.count += 1;
        arch
    }
}

/// `move_entity`: appends the entity at `rec` to `new_arch`, copies the
/// components both archetypes share, and swap-removes it from `old_arch`.
unsafe fn move_entity(
    world: *mut World,
    rec: *mut EntityRecord,
    old_arch: *mut Archetype,
    new_arch: *mut Archetype,
) {
    // SAFETY: old_arch != new_arch (their type counts differ); both live.
    unsafe {
        let cd = component_data(world);
        let old_index = (*rec).index_in_chunk as usize;
        let new = &mut *new_arch;
        let new_index = new.entity_count as usize;
        new.entity_count += 1;

        if new_index >= new.entity_capacity as usize {
            let old_cap = new.entity_capacity as usize;
            let new_cap = old_cap * 2;
            new.entities.resize(new_cap, Entity::default());
            for i in 0..new.component_count as usize {
                let size = component_size(cd, new.component_types[i]);
                let mut grown = vec![0u8; new_cap * size];
                grown[..old_cap * size].copy_from_slice(&new.component_data[i][..old_cap * size]);
                new.component_data[i] = grown;
            }
            new.entity_capacity = new_cap as u32;
        }

        new.entities[new_index] = (&(*old_arch).entities)[old_index];

        for i in 0..new.component_count as usize {
            let type_ = new.component_types[i];
            let old_array = component_array(old_arch, type_);
            if !old_array.is_null() {
                let size = component_size(cd, type_);
                ptr::copy_nonoverlapping(
                    old_array.add(old_index * size),
                    new.component_data[i].as_mut_ptr().add(new_index * size),
                    size,
                );
            }
        }

        (*rec).archetype = new_arch;
        (*rec).index_in_chunk = new_index as u32;

        let old = &mut *old_arch;
        if old.entity_count > 0 {
            old.entity_count -= 1;
            let last_index = old.entity_count as usize;
            if old_index != last_index {
                let last_entity = old.entities[last_index];
                old.entities[old_index] = last_entity;
                for i in 0..old.component_count as usize {
                    let size = component_size(cd, old.component_types[i]);
                    let data = &mut old.component_data[i];
                    data.copy_within(
                        last_index * size..last_index * size + size,
                        old_index * size,
                    );
                }
                let ed = entity_data(world);
                ed.records[last_entity.id() as usize].index_in_chunk = old_index as u32;
            }
        }
    }
}

/// `bool ecs_add_component(World *world, Entity entity, ECSComponentID type, const void *data)`.
/// Also overwrites the value when the entity already has the component.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ecs_add_component(
    world: *mut World,
    entity: Entity,
    type_: ECSComponentID,
    data: *const c_void,
) -> bool {
    // SAFETY: entity checked valid; `data` points at `size` bytes or is NULL.
    unsafe {
        if !ecs_is_valid(world, entity) {
            return false;
        }
        let rec: *mut EntityRecord = &raw mut entity_data(world).records[entity.id() as usize];
        let old_arch = (*rec).archetype;
        if old_arch.is_null() {
            return false;
        }
        let cd = component_data(world);
        let old = &mut *old_arch;
        for i in 0..old.component_count as usize {
            if old.component_types[i] == type_ {
                if !data.is_null() {
                    let size = component_size(cd, type_);
                    ptr::copy_nonoverlapping(
                        data.cast::<u8>(),
                        old.component_data[i]
                            .as_mut_ptr()
                            .add((*rec).index_in_chunk as usize * size),
                        size,
                    );
                }
                return true;
            }
        }

        let mut new_types = old.types().to_vec();
        new_types.push(type_);
        let new_arch = find_or_create_archetype(world, &new_types);
        move_entity(world, rec, old_arch, new_arch);

        if !data.is_null() {
            let array = component_array(new_arch, type_);
            let size = component_size(cd, type_);
            if size > 0 {
                ptr::copy_nonoverlapping(
                    data.cast::<u8>(),
                    array.add((*rec).index_in_chunk as usize * size),
                    size,
                );
            }
        }
        true
    }
}

/// `void *ecs_get_component(World *world, Entity entity, ECSComponentID type)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ecs_get_component(
    world: *mut World,
    entity: Entity,
    type_: ECSComponentID,
) -> *mut c_void {
    // SAFETY: entity checked valid.
    unsafe {
        if !ecs_is_valid(world, entity) {
            return ptr::null_mut();
        }
        let rec = &entity_data(world).records[entity.id() as usize];
        if rec.archetype.is_null() {
            return ptr::null_mut();
        }
        let array = component_array(rec.archetype, type_);
        if array.is_null() {
            return ptr::null_mut();
        }
        let size = component_size(component_data(world), type_);
        array.add(rec.index_in_chunk as usize * size).cast()
    }
}

/// `bool ecs_remove_component(World *world, Entity entity, ECSComponentID type)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ecs_remove_component(
    world: *mut World,
    entity: Entity,
    type_: ECSComponentID,
) -> bool {
    // SAFETY: entity checked valid.
    unsafe {
        if !ecs_is_valid(world, entity) {
            return false;
        }
        let rec: *mut EntityRecord = &raw mut entity_data(world).records[entity.id() as usize];
        let old_arch = (*rec).archetype;
        if old_arch.is_null() {
            return false;
        }
        let old_types = (*old_arch).types().to_vec();
        if !old_types.contains(&type_) {
            return false;
        }
        let new_types: Vec<ComponentType> = old_types.into_iter().filter(|&t| t != type_).collect();
        let new_arch = find_or_create_archetype(world, &new_types);
        move_entity(world, rec, old_arch, new_arch);
        true
    }
}

/// `bool ecs_has_component(World *world, Entity entity, ECSComponentID type)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ecs_has_component(
    world: *mut World,
    entity: Entity,
    type_: ECSComponentID,
) -> bool {
    // SAFETY: same contract.
    unsafe { !ecs_get_component(world, entity, type_).is_null() }
}

/// `bool ecs_set_component(World *world, Entity entity, ECSComponentID type, const void *data)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ecs_set_component(
    world: *mut World,
    entity: Entity,
    type_: ECSComponentID,
    data: *const c_void,
) -> bool {
    // SAFETY: same contract.
    unsafe { ecs_add_component(world, entity, type_, data) }
}

// ---------------------------------------------------------------------------
// Component registry
// ---------------------------------------------------------------------------

/// Fixed ids for the engine's core component names (`component_ids.h`).
fn static_id_for_name(name: &[u8]) -> Option<ECSComponentID> {
    Some(match name {
        b"TransformComponent" => 0,
        b"RigidbodyComponent" => 1,
        b"NPCComponent" => 2,
        b"HealthComponent" => 3,
        b"PlayerComponent" => 4,
        b"HitboxComponent" => 10,
        b"DamageComponent" => 11,
        b"ResistanceComponent" => 12,
        b"ProjectileComponent" => 13,
        b"InventoryComponent" => 18,
        b"ItemComponent" => 19,
        _ => return None,
    })
}

unsafe fn c_name<'a>(p: *const c_char) -> Option<&'a [u8]> {
    // SAFETY: non-null pointers are NUL-terminated C strings.
    (!p.is_null()).then(|| unsafe { CStr::from_ptr(p) }.to_bytes())
}

/// `ECSComponentID ecs_register_component(World *world, const ComponentInfo *info)`.
///
/// Returns the existing id for a name already registered. Core component
/// names get their fixed id; others the next slot. As in C, a slot past the
/// capacity returns 0 but still advances the slot counter.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ecs_register_component(
    world: *mut World,
    info: *const ComponentInfo,
) -> ECSComponentID {
    // SAFETY: pointers checked; names are C strings.
    unsafe {
        if world.is_null() || (*world).component_info.is_null() || info.is_null() {
            return 0;
        }
        let cd = component_data(world);
        let info = &*info;
        let name = c_name(info.name);
        for i in 0..cd.count {
            if let (Some(have), Some(want)) = (c_name(cd.infos[i as usize].name), name)
                && have == want
            {
                return i;
            }
        }

        let id = match name.and_then(static_id_for_name) {
            Some(id) => id,
            None => {
                let id = cd.count;
                cd.count += 1;
                id
            }
        };
        if id >= cd.capacity {
            return 0;
        }
        if id >= cd.count {
            cd.count = id + 1;
        }

        let slot = &mut cd.infos[id as usize];
        slot.type_ = id;
        slot.name = match name {
            // strdup: the copy lives as long as the process, as in C.
            Some(bytes) => CString::new(bytes).expect("C string has no NUL").into_raw(),
            None => c"Unnamed".as_ptr(),
        };
        slot.size = info.size;
        slot.alignment = info.alignment;

        (*world).component_count = (*world).component_count.wrapping_add(1);
        id
    }
}

/// `ECSComponentID ecs_get_component_id(World *world, const char *name)`: 0 if unknown.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ecs_get_component_id(
    world: *mut World,
    name: *const c_char,
) -> ECSComponentID {
    // SAFETY: pointers checked; names are C strings.
    unsafe {
        if world.is_null() || (*world).component_info.is_null() {
            return 0;
        }
        let Some(name) = c_name(name) else { return 0 };
        let cd = component_data(world);
        if let Some(id) = static_id_for_name(name)
            && id < cd.count
            && !cd.infos[id as usize].name.is_null()
        {
            return id;
        }
        (0..cd.count)
            .find(|&i| c_name(cd.infos[i as usize].name) == Some(name))
            .unwrap_or(0)
    }
}

/// `const ComponentInfo *ecs_get_component_info(World *world, ECSComponentID id)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ecs_get_component_info(
    world: *mut World,
    id: ECSComponentID,
) -> *const ComponentInfo {
    // SAFETY: pointers checked.
    unsafe {
        if world.is_null() || (*world).component_info.is_null() {
            return ptr::null();
        }
        let cd = component_data(world);
        if id >= cd.count {
            return ptr::null();
        }
        &raw const cd.infos[id as usize]
    }
}

/// `ECSComponentID ecs_register_component_simple(World *world, const char *name, u32 size)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ecs_register_component_simple(
    world: *mut World,
    name: *const c_char,
    size: u32,
) -> ECSComponentID {
    let info = ComponentInfo {
        name,
        size,
        alignment: 4,
        ..ComponentInfo::ZERO
    };
    // SAFETY: same contract.
    unsafe { ecs_register_component(world, &info) }
}

/// `WorldStats ecs_world_get_stats(World *world)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ecs_world_get_stats(world: *mut World) -> WorldStats {
    let mut stats = WorldStats::default();
    // SAFETY: pointers checked.
    unsafe {
        if world.is_null() {
            return stats;
        }
        let w = &*world;
        stats.entity_count = w.entity_count;
        stats.component_type_count = w.component_count;
        stats.system_count = w.system_count;
        if !w.archetypes.is_null() {
            let mut arch = archetype_data(world).head;
            while !arch.is_null() {
                stats.archetype_count += 1;
                arch = (*arch).next;
            }
        }
    }
    stats
}

// ---------------------------------------------------------------------------
// Queries
// ---------------------------------------------------------------------------

unsafe fn desc_list<'a>(p: *const ComponentType, n: u32) -> &'a [ComponentType] {
    if n == 0 {
        return &[];
    }
    // SAFETY: the caller's QueryDesc holds `n` ids at `p`.
    unsafe { core::slice::from_raw_parts(p, n as usize) }
}

fn into_raw_slice<T>(v: Vec<T>) -> *mut T {
    Box::into_raw(v.into_boxed_slice()).cast()
}

unsafe fn free_raw_slice<T>(p: *mut T, len: u32) {
    if !p.is_null() {
        // SAFETY: `p` came from into_raw_slice with this length.
        drop(unsafe { Box::from_raw(ptr::slice_from_raw_parts_mut(p, len as usize)) });
    }
}

/// `Query *ecs_query_create(World *world, const QueryDesc *desc)`.
///
/// Matches the archetypes that exist now, in list order: every `all` type,
/// no `none` type, and at least one `any` type if `any` is non-empty.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ecs_query_create(world: *mut World, desc: *const QueryDesc) -> *mut Query {
    // SAFETY: pointers checked; desc arrays hold their counts.
    unsafe {
        if world.is_null() || desc.is_null() {
            return ptr::null_mut();
        }
        let desc = &*desc;
        let all = desc_list(desc.all_components, desc.all_count);
        let none = desc_list(desc.none_components, desc.none_count);
        let any = desc_list(desc.any_components, desc.any_count);

        let mut matching = Vec::new();
        let mut curr = archetype_data(world).head;
        while !curr.is_null() {
            let types = (*curr).types();
            let matches = all.iter().all(|t| types.contains(t))
                && !none.iter().any(|t| types.contains(t))
                && (any.is_empty() || any.iter().any(|t| types.contains(t)));
            if matches {
                matching.push(curr);
            }
            curr = (*curr).next;
        }

        let count = all.len() as u32;
        let query = Query {
            archetype_count: matching.len() as u32,
            matching_archetypes: into_raw_slice(matching),
            current_archetype: 0,
            current_chunk: ptr::null_mut(),
            current_entity: 0,
            component_types: if count > 0 {
                into_raw_slice(all.to_vec())
            } else {
                ptr::null_mut()
            },
            component_count: count,
            component_offsets: if count > 0 {
                into_raw_slice(vec![0u32; count as usize])
            } else {
                ptr::null_mut()
            },
        };
        Box::into_raw(Box::new(query))
    }
}

/// `void ecs_query_destroy(World *world, Query *query)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ecs_query_destroy(_world: *mut World, query: *mut Query) {
    if query.is_null() {
        return;
    }
    // SAFETY: `query` came from ecs_query_create.
    unsafe {
        let q = Box::from_raw(query);
        free_raw_slice(q.matching_archetypes, q.archetype_count);
        free_raw_slice(q.component_types, q.component_count);
        free_raw_slice(q.component_offsets, q.component_count);
    }
}

/// `void ecs_query_reset(Query *query)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ecs_query_reset(query: *mut Query) {
    if query.is_null() {
        return;
    }
    // SAFETY: non-null query.
    unsafe {
        (*query).current_archetype = 0;
        (*query).current_entity = 0;
        (*query).current_chunk = ptr::null_mut();
    }
}

/// `bool ecs_query_next(Query *query, Entity *entity, void **components)`.
///
/// Writes the next entity and, for each `all` component, a pointer to its
/// value. Component sizes come from `g_ecs_world`, as in C. At the end it
/// rewinds the query and returns false.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ecs_query_next(
    query: *mut Query,
    entity: *mut Entity,
    components: *mut *mut c_void,
) -> bool {
    // SAFETY: `query` from ecs_query_create; its archetypes are live;
    // `components` has room for component_count pointers.
    unsafe {
        if query.is_null() {
            return false;
        }
        let q = &mut *query;
        if q.archetype_count == 0 {
            return false;
        }
        let mut arch = *q.matching_archetypes.add(q.current_archetype as usize);
        while q.current_entity >= (*arch).entity_count {
            q.current_archetype += 1;
            if q.current_archetype >= q.archetype_count {
                q.current_archetype = 0;
                q.current_entity = 0;
                return false;
            }
            arch = *q.matching_archetypes.add(q.current_archetype as usize);
            q.current_entity = 0;
        }

        if !entity.is_null() {
            *entity = (&(*arch).entities)[q.current_entity as usize];
        }

        if !components.is_null() {
            for i in 0..q.component_count as usize {
                let type_ = *q.component_types.add(i);
                let array = component_array(arch, type_);
                if !array.is_null() {
                    let global = g_ecs_world;
                    if !global.is_null() {
                        let size = component_size(component_data(global), type_);
                        *components.add(i) = array.add(q.current_entity as usize * size).cast();
                    }
                }
            }
        }

        q.current_entity += 1;
        true
    }
}

// ---------------------------------------------------------------------------
// Systems
// ---------------------------------------------------------------------------

/// `System *ecs_system_create(World *world, const char *name, SystemFunc execute, const QueryDesc *query_desc)`.
///
/// Reuses the first slot freed by `ecs_system_destroy`, else appends; at
/// most 128 slots. System pointers stay valid for the world's lifetime.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ecs_system_create(
    world: *mut World,
    name: *const c_char,
    execute: SystemFunc,
    query_desc: *const QueryDesc,
) -> *mut System {
    // SAFETY: pointers checked; SystemData is owned by the world.
    unsafe {
        if world.is_null() || execute.is_none() {
            return ptr::null_mut();
        }
        if (*world).systems.is_null() {
            let sd = SystemData {
                systems: [System::ZERO; MAX_SYSTEMS],
                count: 0,
            };
            (*world).systems = Box::into_raw(Box::new(sd)).cast();
        }
        let sd = &mut *(*world).systems.cast::<SystemData>();
        let mut slot = 0usize;
        while slot < sd.count as usize && sd.systems[slot].execute.is_some() {
            slot += 1;
        }
        if slot >= MAX_SYSTEMS {
            return ptr::null_mut();
        }
        if slot == sd.count as usize {
            sd.count += 1;
        }

        let name = c_name(name).unwrap_or(b"Unnamed System");
        let sys = &mut sd.systems[slot];
        *sys = System {
            name: CString::new(name).expect("C string has no NUL").into_raw(),
            execute,
            enabled: true,
            ..System::ZERO
        };
        if !query_desc.is_null() {
            sys.query = *query_desc;
        }
        (*world).system_count = (*world).system_count.wrapping_add(1);
        sys
    }
}

/// `void ecs_world_update(World *world, f32 delta_time)`.
///
/// Runs every enabled system in slot order. A system with a query gets a
/// fresh `Query` for this call. Systems may create or destroy systems and
/// entities while running.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ecs_world_update(world: *mut World, delta_time: f32) {
    // SAFETY: SystemData is never moved or freed while the world lives, so
    // the raw slot pointers stay valid across the re-entrant callbacks. No
    // Rust reference into it is held while `execute` runs.
    unsafe {
        if world.is_null() || (*world).systems.is_null() {
            return;
        }
        let sd = (*world).systems.cast::<SystemData>();
        let mut i = 0usize;
        while i < (*sd).count as usize {
            let sys: *mut System = (&raw mut (*sd).systems).cast::<System>().add(i);
            i += 1;
            let Some(execute) = (*sys).execute else {
                continue;
            };
            if !(*sys).enabled {
                continue;
            }
            let desc = (*sys).query;
            let query = if desc.all_count > 0 || desc.any_count > 0 || desc.none_count > 0 {
                ecs_query_create(world, &desc)
            } else {
                ptr::null_mut()
            };
            let mut ctx = SystemContext {
                world,
                query,
                delta_time,
                user_data: ptr::null_mut(),
            };
            execute(&mut ctx);
            if !query.is_null() {
                ecs_query_destroy(world, query);
            }
        }
    }
}

/// `void ecs_system_destroy(World *world, System *system)`. Accepts only a
/// live slot of this world; the slot stays in place for reuse.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ecs_system_destroy(world: *mut World, system: *mut System) {
    // SAFETY: the address is checked against this world's slot table first.
    unsafe {
        if world.is_null() || (*world).systems.is_null() || system.is_null() {
            return;
        }
        let sd = (*world).systems.cast::<SystemData>();
        let base = (&raw const (*sd).systems).cast::<System>() as usize;
        let addr = system as usize;
        let stride = size_of::<System>();
        if addr < base
            || addr >= base + (*sd).count as usize * stride
            || (addr - base) % stride != 0
        {
            return;
        }
        if (*system).execute.is_none() {
            return;
        }
        if !(*system).name.is_null() {
            drop(CString::from_raw((*system).name.cast_mut()));
        }
        *system = System::ZERO;
        (*world).system_count = (*world).system_count.wrapping_sub(1);
    }
}

/// `void ecs_system_set_priority(World *world, System *system, u32 priority)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ecs_system_set_priority(
    _world: *mut World,
    system: *mut System,
    priority: u32,
) {
    if !system.is_null() {
        // SAFETY: non-null system slot.
        unsafe { (*system).priority = priority };
    }
}

/// `void ecs_system_set_enabled(World *world, System *system, bool enabled)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ecs_system_set_enabled(
    _world: *mut World,
    system: *mut System,
    enabled: bool,
) {
    if !system.is_null() {
        // SAFETY: non-null system slot.
        unsafe { (*system).enabled = enabled };
    }
}

pub use save::{ecs_world_load, ecs_world_save};

// Layout checks against ecs.h (LP64: x86-64 Linux, arm64 macOS).
#[cfg(target_pointer_width = "64")]
const _: () = {
    assert!(size_of::<Entity>() == 4);
    assert!(size_of::<World>() == 64);
    assert!(size_of::<ComponentInfo>() == 64);
    assert!(size_of::<QueryDesc>() == 48);
    assert!(size_of::<Query>() == 56);
    assert!(size_of::<SystemContext>() == 32);
    assert!(size_of::<System>() == 96);
    assert!(size_of::<WorldConfig>() == 24);
    assert!(size_of::<WorldStats>() == 40);
};

#[cfg(test)]
mod tests;
