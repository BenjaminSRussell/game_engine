//! World save/load, byte-compatible with `ecs.c` (format version 1, native
//! byte order). Systems hold code, so they are not saved.
//!
//! Layout:
//! - `"ECSW"` magic, `u32` version
//! - `u32` slot_count, then per component slot `0..slot_count`:
//!   `u32` has_name; if has_name: `u32` size, `u32` alignment,
//!   `u32` name_length, then the name bytes (no terminator)
//! - `u32` id_count (next entity id), then per entity id `1..id_count`:
//!   `u32` generation, `u32` active; if active: `u32` component_count, then
//!   per component: `u32` component id and `size` bytes of component data
//!
//! Loading requires the target world to register every saved component at
//! the same id with the same name, size and alignment. A mismatch or a
//! corrupt file returns false and leaves the world unchanged.

use core::ffi::{CStr, c_char, c_void};
use std::fs;
use std::io::{Read, Write};
use std::path::PathBuf;

use crate::log::{log_error, log_info};
use crate::{
    Archetype, ArchetypeData, ComponentData, EntityRecord, MAX_ARCHETYPE_COMPONENTS, World,
    archetype_data, component_data, ecs_add_component, entity_data, free_archetypes,
};
use crate::{Entity, c_name};

const MAGIC: &[u8; 4] = b"ECSW";
const VERSION: u32 = 1;

#[cfg(unix)]
fn to_path(bytes: &[u8]) -> PathBuf {
    use std::os::unix::ffi::OsStrExt;
    PathBuf::from(std::ffi::OsStr::from_bytes(bytes))
}

#[cfg(not(unix))]
fn to_path(bytes: &[u8]) -> PathBuf {
    PathBuf::from(String::from_utf8_lossy(bytes).into_owned())
}

fn put_u32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_ne_bytes());
}

/// Appends one live entity's component list; false if its record does not
/// match its archetype slot (`save_entity`).
unsafe fn save_entity(out: &mut Vec<u8>, cd: &ComponentData, id: u32, rec: &EntityRecord) -> bool {
    let arch = rec.archetype;
    // SAFETY: a live record's archetype is a live archetype of this world.
    unsafe {
        if arch.is_null()
            || rec.index_in_chunk >= (*arch).entity_count
            || (&(*arch).entities)[rec.index_in_chunk as usize].id() != id
        {
            return false;
        }
        let arch: &Archetype = &*arch;
        put_u32(out, arch.component_count);
        for j in 0..arch.component_count as usize {
            let type_ = arch.component_types[j];
            if type_ >= cd.count {
                return false;
            }
            let size = cd.infos[type_ as usize].size as usize;
            put_u32(out, type_);
            let start = rec.index_in_chunk as usize * size;
            out.extend_from_slice(&arch.component_data[j][start..start + size]);
        }
    }
    true
}

/// `bool ecs_world_save(World *world, const char *path)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ecs_world_save(world: *mut World, path: *const c_char) -> bool {
    // SAFETY: pointers checked; internal state belongs to `world`.
    unsafe {
        if world.is_null()
            || path.is_null()
            || (*world).entities.is_null()
            || (*world).component_info.is_null()
            || (*world).archetypes.is_null()
        {
            return false;
        }
        let path_bytes = CStr::from_ptr(path).to_bytes();
        let shown = String::from_utf8_lossy(path_bytes);
        let file_path = to_path(path_bytes);

        // Opened (and truncated) first, as fopen("wb") does.
        let Ok(mut file) = fs::File::create(&file_path) else {
            log_error(format_args!("[ECS] Cannot open {shown} for writing"));
            return false;
        };

        let ed = entity_data(world);
        let cd = component_data(world);
        let mut out = Vec::new();
        out.extend_from_slice(MAGIC);
        put_u32(&mut out, VERSION);
        put_u32(&mut out, cd.count);
        for info in &cd.infos[..cd.count as usize] {
            put_u32(&mut out, u32::from(!info.name.is_null()));
            if let Some(name) = c_name(info.name) {
                put_u32(&mut out, info.size);
                put_u32(&mut out, info.alignment);
                put_u32(&mut out, name.len() as u32);
                out.extend_from_slice(name);
            }
        }

        let mut ok = true;
        put_u32(&mut out, ed.next_entity_id);
        for id in 1..ed.next_entity_id {
            let rec = &ed.records[id as usize];
            put_u32(&mut out, u32::from(rec.generation));
            put_u32(&mut out, u32::from(rec.active));
            if rec.active && !save_entity(&mut out, cd, id, rec) {
                ok = false;
                break;
            }
        }

        ok = ok && file.write_all(&out).is_ok() && file.flush().is_ok();
        drop(file);
        if !ok {
            log_error(format_args!("[ECS] Failed to save world to {shown}"));
            let _ = fs::remove_file(&file_path);
            return false;
        }
        log_info(format_args!(
            "[ECS] Saved world to {shown} ({} entities)",
            (*world).entity_count
        ));
        true
    }
}

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        if n > self.data.len() - self.pos {
            return None;
        }
        let bytes = &self.data[self.pos..self.pos + n];
        self.pos += n;
        Some(bytes)
    }

    fn u32(&mut self) -> Option<u32> {
        self.take(4)
            .map(|b| u32::from_ne_bytes([b[0], b[1], b[2], b[3]]))
    }
}

/// Places a loaded entity in the empty archetype with its saved id and
/// generation (`place_loaded_entity`).
unsafe fn place_loaded_entity(world: *mut World, id: u32, generation: u32) {
    // SAFETY: world initialized; `id` < capacity was checked by the parser.
    unsafe {
        let ed = entity_data(world);
        let empty = &mut *archetype_data(world).empty_archetype;
        if empty.entity_count >= empty.entity_capacity {
            let new_cap = empty.entity_capacity * 2;
            empty.entities.resize(new_cap as usize, Entity::default());
            empty.entity_capacity = new_cap;
        }
        let rec = &mut ed.records[id as usize];
        rec.active = true;
        rec.generation = generation as u8;
        rec.archetype = empty;
        rec.index_in_chunk = empty.entity_count;
        empty.entities[empty.entity_count as usize] = Entity::new(id, generation);
        empty.entity_count += 1;
        (*world).entity_count = (*world).entity_count.wrapping_add(1);
    }
}

/// Drops every entity and archetype; the registry and systems stay
/// (`reset_entity_state`).
unsafe fn reset_entity_state(world: *mut World) {
    // SAFETY: world initialized.
    unsafe {
        let ad: &mut ArchetypeData = archetype_data(world);
        free_archetypes(ad.head);
        let empty = Box::into_raw(Box::new(Archetype::empty(16)));
        ad.head = empty;
        ad.empty_archetype = empty;
        ad.count = 1;

        let ed = entity_data(world);
        ed.records.fill(EntityRecord::ZERO);
        ed.next_entity_id = 1;
        ed.free_count = 0;
        (*world).entity_count = 0;
    }
}

/// Walks a save image. With `apply` false it only validates; with `apply`
/// true it rebuilds the entities after `reset_entity_state`
/// (`parse_world_image`).
unsafe fn parse_world_image(world: *mut World, image: &[u8], apply: bool) -> bool {
    // SAFETY: world initialized.
    unsafe {
        let cd = component_data(world);
        let mut r = Reader {
            data: image,
            pos: 0,
        };
        if r.take(4) != Some(MAGIC.as_slice()) || r.u32() != Some(VERSION) {
            return false;
        }
        let Some(slot_count) = r.u32() else {
            return false;
        };

        for slot in 0..slot_count {
            let Some(has_name) = r.u32() else {
                return false;
            };
            if has_name > 1 {
                return false;
            }
            if has_name == 0 {
                continue;
            }
            let (Some(size), Some(alignment), Some(name_len)) = (r.u32(), r.u32(), r.u32()) else {
                return false;
            };
            let Some(name) = r.take(name_len as usize) else {
                return false;
            };
            let want = (slot < cd.count).then(|| &cd.infos[slot as usize]);
            let matches = want.is_some_and(|w| {
                c_name(w.name) == Some(name) && w.size == size && w.alignment == alignment
            });
            if !matches {
                log_error(format_args!(
                    "[ECS] Load: component slot {slot} does not match this world"
                ));
                return false;
            }
        }

        let ed = entity_data(world);
        let Some(id_count) = r.u32() else {
            return false;
        };
        if id_count < 1 || id_count > ed.capacity {
            return false;
        }
        if apply {
            ed.next_entity_id = id_count;
        }

        for id in 1..id_count {
            let (Some(generation), Some(active)) = (r.u32(), r.u32()) else {
                return false;
            };
            if generation > 0xFF || active > 1 {
                return false;
            }
            if active == 0 {
                if apply {
                    entity_data(world).records[id as usize].generation = generation as u8;
                }
                continue;
            }

            let Some(component_count) = r.u32() else {
                return false;
            };
            if component_count as usize > MAX_ARCHETYPE_COMPONENTS {
                return false;
            }
            if apply {
                place_loaded_entity(world, id, generation);
            }
            let entity = Entity::new(id, generation);
            let mut seen = [0u32; MAX_ARCHETYPE_COMPONENTS];
            for c in 0..component_count as usize {
                let Some(type_) = r.u32() else { return false };
                if type_ >= cd.count || cd.infos[type_ as usize].name.is_null() {
                    return false;
                }
                if seen[..c].contains(&type_) {
                    return false;
                }
                seen[c] = type_;
                let Some(value) = r.take(cd.infos[type_ as usize].size as usize) else {
                    return false;
                };
                if apply
                    && !ecs_add_component(world, entity, type_, value.as_ptr().cast::<c_void>())
                {
                    return false;
                }
            }
        }

        if r.pos != image.len() {
            return false;
        }
        if apply {
            let ed = entity_data(world);
            for id in 1..id_count {
                if !ed.records[id as usize].active {
                    ed.free_entity_ids[ed.free_count as usize] = id;
                    ed.free_count += 1;
                }
            }
        }
        true
    }
}

/// `bool ecs_world_load(World *world, const char *path)`. Validates the
/// whole file before touching the world.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ecs_world_load(world: *mut World, path: *const c_char) -> bool {
    // SAFETY: pointers checked.
    unsafe {
        if world.is_null()
            || path.is_null()
            || (*world).entities.is_null()
            || (*world).component_info.is_null()
            || (*world).archetypes.is_null()
        {
            return false;
        }
        let path_bytes = CStr::from_ptr(path).to_bytes();
        let shown = String::from_utf8_lossy(path_bytes);
        let Ok(mut file) = fs::File::open(to_path(path_bytes)) else {
            log_error(format_args!("[ECS] Cannot open {shown} for reading"));
            return false;
        };
        let mut image = Vec::new();
        let read_ok = file.read_to_end(&mut image).is_ok() && !image.is_empty();
        drop(file);

        let ok = read_ok && parse_world_image(world, &image, false) && {
            reset_entity_state(world);
            parse_world_image(world, &image, true)
        };
        if !ok {
            log_error(format_args!("[ECS] Failed to load world from {shown}"));
            return false;
        }
        log_info(format_args!(
            "[ECS] Loaded world from {shown} ({} entities)",
            (*world).entity_count
        ));
        true
    }
}
