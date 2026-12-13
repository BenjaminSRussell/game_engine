//! The deferred command buffer from `src/engine/ecs/mass_ecb.c`
//! (`ecs/mass_ecb.h`): mass systems record entity and component changes and
//! play them back against the world later, in recording order.
//!
//! `MassCommandBuffer` is opaque to C, so the buffer is a Rust structure
//! behind the pointer. Component data is copied when recorded (the
//! component's registered size, as C does) and handed to the world on
//! playback. C leaves the slots a `realloc` adds uninitialised, so a buffer
//! past 1024 commands could free garbage; here every command starts empty.
//! Null buffers are ignored where C would crash.

use core::ffi::c_void;
use core::ptr;

use crate::{
    ECSComponentID, Entity, World, ecs_add_component, ecs_create_entity, ecs_destroy_entity,
    ecs_get_component_info, ecs_remove_component, ecs_set_component,
};

/// `CommandType` from `mass_ecb.c`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    CreateEntity,
    DestroyEntity,
    AddComponent,
    RemoveComponent,
    SetComponent,
}

/// One recorded command (`MassCommand`).
#[derive(Debug)]
pub(crate) struct Command {
    kind: Kind,
    entity: Entity,
    component_id: ECSComponentID,
    /// The copied component value; `None` is C's NULL `data`.
    pub(crate) data: Option<Box<[u8]>>,
}

impl Command {
    fn data_ptr(&self) -> *const c_void {
        self.data
            .as_ref()
            .map_or(ptr::null(), |d| d.as_ptr().cast())
    }
}

/// `struct MassCommandBuffer`: the world the commands apply to and the
/// commands in recording order.
#[derive(Debug)]
pub struct MassCommandBuffer {
    world: *mut World,
    pub(crate) commands: Vec<Command>,
}

/// The initial command capacity C allocates.
const INITIAL_CAPACITY: usize = 1024;

/// `MassCommandBuffer *mass_ecb_create(World *world)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mass_ecb_create(world: *mut World) -> *mut MassCommandBuffer {
    Box::into_raw(Box::new(MassCommandBuffer {
        world,
        commands: Vec::with_capacity(INITIAL_CAPACITY),
    }))
}

/// `void mass_ecb_destroy(MassCommandBuffer *buffer)`: frees the buffer and
/// every recorded command without playing them back.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mass_ecb_destroy(buffer: *mut MassCommandBuffer) {
    if !buffer.is_null() {
        // SAFETY: made by `mass_ecb_create` and not yet destroyed.
        drop(unsafe { Box::from_raw(buffer) });
    }
}

/// The buffer behind a C pointer, or `None` for NULL.
unsafe fn buffer_mut<'a>(buffer: *mut MassCommandBuffer) -> Option<&'a mut MassCommandBuffer> {
    // SAFETY: a live buffer or NULL, per the C contract.
    unsafe { buffer.as_mut() }
}

/// `Entity mass_ecb_create_entity(MassCommandBuffer *buffer)`: records a
/// create and returns the placeholder `(Entity){0, 0}`, as C does.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mass_ecb_create_entity(buffer: *mut MassCommandBuffer) -> Entity {
    // SAFETY: per the C contract.
    if let Some(b) = unsafe { buffer_mut(buffer) } {
        b.commands.push(Command {
            kind: Kind::CreateEntity,
            entity: Entity::default(),
            component_id: 0,
            data: None,
        });
    }
    Entity::new(0, 0)
}

/// `void mass_ecb_destroy_entity(MassCommandBuffer *buffer, Entity entity)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mass_ecb_destroy_entity(buffer: *mut MassCommandBuffer, entity: Entity) {
    // SAFETY: per the C contract.
    if let Some(b) = unsafe { buffer_mut(buffer) } {
        b.commands.push(Command {
            kind: Kind::DestroyEntity,
            entity,
            component_id: 0,
            data: None,
        });
    }
}

/// Records an add (or set) with a copy of `data`: the component's
/// registered size, when the component is registered with a nonzero size
/// and `data` is not NULL; otherwise no data.
unsafe fn record_with_data(
    buffer: *mut MassCommandBuffer,
    kind: Kind,
    entity: Entity,
    component_id: ECSComponentID,
    data: *const c_void,
) {
    // SAFETY: per the C contract.
    let Some(b) = (unsafe { buffer_mut(buffer) }) else {
        return;
    };
    let mut copy = None;
    if !data.is_null() {
        // SAFETY: the buffer's world, as C passes it.
        let info = unsafe { ecs_get_component_info(b.world, component_id) };
        // SAFETY: NULL or the world's live registration.
        if let Some(info) = unsafe { info.as_ref() }
            && info.size > 0
        {
            // SAFETY: the caller's `data` holds the component's `size` bytes.
            let bytes =
                unsafe { core::slice::from_raw_parts(data.cast::<u8>(), info.size as usize) };
            copy = Some(bytes.into());
        }
    }
    b.commands.push(Command {
        kind,
        entity,
        component_id,
        data: copy,
    });
}

/// `void mass_ecb_add_component(MassCommandBuffer *, Entity, ECSComponentID, const void *)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mass_ecb_add_component(
    buffer: *mut MassCommandBuffer,
    entity: Entity,
    component_id: ECSComponentID,
    data: *const c_void,
) {
    // SAFETY: per the C contract.
    unsafe { record_with_data(buffer, Kind::AddComponent, entity, component_id, data) };
}

/// `void mass_ecb_remove_component(MassCommandBuffer *, Entity, ECSComponentID)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mass_ecb_remove_component(
    buffer: *mut MassCommandBuffer,
    entity: Entity,
    component_id: ECSComponentID,
) {
    // SAFETY: per the C contract.
    if let Some(b) = unsafe { buffer_mut(buffer) } {
        b.commands.push(Command {
            kind: Kind::RemoveComponent,
            entity,
            component_id,
            data: None,
        });
    }
}

/// `void mass_ecb_set_component(MassCommandBuffer *, Entity, ECSComponentID, const void *)`:
/// recorded like an add, played back with `ecs_set_component`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mass_ecb_set_component(
    buffer: *mut MassCommandBuffer,
    entity: Entity,
    component_id: ECSComponentID,
    data: *const c_void,
) {
    // SAFETY: per the C contract.
    unsafe { record_with_data(buffer, Kind::SetComponent, entity, component_id, data) };
}

/// `void mass_ecb_playback(MassCommandBuffer *buffer)`: applies every
/// command in recording order, ignoring their results, then clears.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mass_ecb_playback(buffer: *mut MassCommandBuffer) {
    // SAFETY: per the C contract.
    let Some(b) = (unsafe { buffer_mut(buffer) }) else {
        return;
    };
    let world = b.world;
    for cmd in &b.commands {
        // SAFETY: the world the buffer was made for; each data pointer is
        // NULL or the copy this command owns.
        unsafe {
            match cmd.kind {
                Kind::CreateEntity => {
                    ecs_create_entity(world);
                }
                Kind::DestroyEntity => ecs_destroy_entity(world, cmd.entity),
                Kind::AddComponent => {
                    ecs_add_component(world, cmd.entity, cmd.component_id, cmd.data_ptr());
                }
                Kind::RemoveComponent => {
                    ecs_remove_component(world, cmd.entity, cmd.component_id);
                }
                Kind::SetComponent => {
                    ecs_set_component(world, cmd.entity, cmd.component_id, cmd.data_ptr());
                }
            }
        }
    }
    b.commands.clear();
}

/// `void mass_ecb_clear(MassCommandBuffer *buffer)`: drops every recorded
/// command and its data without applying it.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mass_ecb_clear(buffer: *mut MassCommandBuffer) {
    // SAFETY: per the C contract.
    if let Some(b) = unsafe { buffer_mut(buffer) } {
        b.commands.clear();
    }
}
