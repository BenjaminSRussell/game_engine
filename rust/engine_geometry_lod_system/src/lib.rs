//! Mesh LOD registry and screen-size LOD selection, ported from
//! `src/engine/geometry/lod/lod_system.c`. The exports keep the C names and
//! ABI of `geometry/lod/lod_system.h`.
//!
//! The system keeps one global table of registered meshes. Each entry holds
//! the caller's mesh pointer and, once generated or installed, a
//! `lod_chain_t*`. Chains are built and destroyed by `lod_generator.c`, which
//! stays in C (see [`c`]).
//!
//! C behaviour kept on purpose:
//! - `lod_system_init` on a live system returns 0 and changes nothing; the
//!   table starts with room for 1024 meshes and doubles through `realloc`.
//! - Mesh ids count up from 0 and restart after `lod_system_shutdown`.
//! - `lod_system_generate_lods*` overwrite the entry's chain without
//!   destroying the old one (it leaks), and a failed generation leaves the
//!   chain NULL.
//! - `lod_system_set_lod_chain` destroys the old chain even when it is the
//!   chain being installed.
//! - `lod_system_select_lod` ignores the hysteresis setting (C computes a
//!   threshold from it and never uses it). With a forced level the index is
//!   `fminf(level, lod_count - 1)` in `float`, converted back to `u32` as the
//!   compiled C does (see [`float_to_u32`]). Chain arrays are indexed without
//!   bounds checks, exactly as C does, so a chain with `lod_count` 0 or
//!   above 8 reads the same memory C reads.
//! - Every message is printed with the C library `printf` and the same
//!   format strings, so the text is byte for byte that of C.
//!
//! Not ported: the file-static `find_mesh_entry_by_name`, which nothing
//! calls, and the unused `dirty` / `average_lod_level` / `last_frame_time`
//! fields (kept in the structs, never read).
//!
//! Deliberate difference: none in behaviour.

#![allow(
    clippy::missing_safety_doc,
    reason = "every export mirrors a C function; the C header is the contract"
)]

mod c;

#[cfg(test)]
mod tests;

pub use c::{LodChain, LodGenerationConfig, MeshHead};

use core::ffi::{c_char, c_double, c_int, c_uint};
use core::ptr;

/// `LOD_SYSTEM_DEFAULT_HYSTERESIS`.
const DEFAULT_HYSTERESIS: f32 = 0.1;
/// Initial table capacity.
const INITIAL_CAPACITY: u32 = 1024;

/// `lod_mesh_entry_t`.
#[repr(C)]
#[derive(Clone, Copy)]
struct Entry {
    original_mesh: *mut MeshHead,
    lod_chain: *mut LodChain,
    mesh_id: u32,
    name: [c_char; 64],
    auto_generated: bool,
    last_switch_distance: f32,
    current_lod: u32,
    dirty: bool,
}

/// `lod_system_state_t`.
#[repr(C)]
struct State {
    initialized: bool,
    mesh_entries: *mut Entry,
    mesh_count: u32,
    mesh_capacity: u32,
    next_mesh_id: u32,
    global_hysteresis: f32,
    global_bias: f32,
    force_lod: bool,
    forced_lod_level: u32,
    total_lod_switches: u32,
    average_lod_level: f32,
    last_frame_time: u64,
}

const ZERO_STATE: State = State {
    initialized: false,
    mesh_entries: ptr::null_mut(),
    mesh_count: 0,
    mesh_capacity: 0,
    next_mesh_id: 0,
    global_hysteresis: 0.0,
    global_bias: 0.0,
    force_lod: false,
    forced_lod_level: 0,
    total_lod_switches: 0,
    average_lod_level: 0.0,
    last_frame_time: 0,
};

/// `g_lod_system`. Like the C global, it is not thread safe: callers use the
/// system from one thread.
static mut G_LOD_SYSTEM: State = ZERO_STATE;

/// The global state.
///
/// # Safety
/// Single-threaded use only, and no other reference to the state may be live.
unsafe fn state() -> &'static mut State {
    // SAFETY: the caller upholds exclusivity, as the C code assumes.
    let p = &raw mut G_LOD_SYSTEM;
    unsafe { &mut *p }
}

/// The C `(u32)f` conversion of a float, including the out-of-range cases
/// that are undefined behaviour in C, reproduced as the compiled C behaves:
/// on aarch64 `fcvtzu` saturates (NaN gives 0); on x86-64 GCC converts
/// through a signed 64-bit `cvttss2si` (out of range gives `i64::MIN`) and
/// keeps the low 32 bits.
#[must_use]
pub fn float_to_u32(x: f32) -> u32 {
    #[cfg(target_arch = "aarch64")]
    {
        x as u32
    }
    #[cfg(not(target_arch = "aarch64"))]
    {
        // 2^63 is exact in f32; NaN fails both comparisons.
        const LIMIT: f32 = 9_223_372_036_854_775_808.0;
        let wide = if (-LIMIT..LIMIT).contains(&x) {
            x as i64
        } else {
            i64::MIN
        };
        wide as u32
    }
}

/// `chain->lods[i]`, unchecked like the C array access.
///
/// # Safety
/// `chain` is a live chain; the read stays wherever C's read would go.
unsafe fn chain_lod(chain: *mut LodChain, i: u32) -> *mut MeshHead {
    // SAFETY: same address C reads; derived from the chain pointer itself.
    unsafe {
        chain
            .cast::<u8>()
            .add(c::LODS_OFFSET)
            .cast::<*mut MeshHead>()
            .add(i as usize)
            .read()
    }
}

/// `chain->switch_distances[i]`, unchecked like the C array access.
///
/// # Safety
/// As [`chain_lod`].
unsafe fn chain_switch(chain: *mut LodChain, i: u32) -> f32 {
    // SAFETY: same address C reads; derived from the chain pointer itself.
    unsafe {
        chain
            .cast::<u8>()
            .add(c::SWITCH_DISTANCES_OFFSET)
            .cast::<f32>()
            .add(i as usize)
            .read()
    }
}

/// `find_mesh_entry_by_id`: the index of the first entry with `mesh_id`.
fn find_mesh_entry_by_id(s: &State, mesh_id: u32) -> Option<usize> {
    (0..s.mesh_count as usize).find(|&i| {
        // SAFETY: i < mesh_count, inside the table.
        unsafe { (*s.mesh_entries.add(i)).mesh_id == mesh_id }
    })
}

/// `add_mesh_entry`.
///
/// # Safety
/// The system is initialised.
unsafe fn add_mesh_entry(
    s: &mut State,
    mesh: *const MeshHead,
    name: *const c_char,
    auto_generate: bool,
) -> bool {
    // SAFETY: C allocator calls on the table C allocated; `name` is NULL or
    // a C string.
    unsafe {
        if s.mesh_count >= s.mesh_capacity {
            let new_capacity = s.mesh_capacity.wrapping_mul(2);
            let new_entries = c::realloc(
                s.mesh_entries.cast(),
                new_capacity as usize * size_of::<Entry>(),
            )
            .cast::<Entry>();
            if new_entries.is_null() {
                return false;
            }
            s.mesh_entries = new_entries;
            s.mesh_capacity = new_capacity;
        }

        let entry = s.mesh_entries.add(s.mesh_count as usize);
        ptr::write_bytes(entry, 0, 1);
        let entry = &mut *entry;

        entry.original_mesh = mesh.cast_mut();
        entry.mesh_id = s.next_mesh_id;
        s.next_mesh_id = s.next_mesh_id.wrapping_add(1);
        entry.auto_generated = auto_generate;
        entry.current_lod = 0;
        entry.last_switch_distance = 1.0;

        if name.is_null() {
            // snprintf(name, 64, "mesh_%u", id): at most 15 bytes, never cut.
            let text = format!("mesh_{}", entry.mesh_id);
            for (dst, &b) in entry.name.iter_mut().zip(text.as_bytes()) {
                *dst = b as c_char;
            }
        } else {
            // strncpy(name, src, 63) then a NUL at [63].
            for (i, dst) in entry.name.iter_mut().take(63).enumerate() {
                let b = *name.add(i);
                if b == 0 {
                    break;
                }
                *dst = b;
            }
            entry.name[63] = 0;
        }

        s.mesh_count += 1;
        true
    }
}

/// `lod_system_init`: sets up the mesh table. Returns 0, or -1 if the table
/// cannot be allocated. A second call while initialised does nothing.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lod_system_init() -> c_int {
    // SAFETY: single-threaded C contract.
    unsafe {
        let s = state();
        if s.initialized {
            return 0;
        }
        *s = ZERO_STATE;

        s.mesh_capacity = INITIAL_CAPACITY;
        s.mesh_entries = c::malloc(s.mesh_capacity as usize * size_of::<Entry>()).cast();
        if s.mesh_entries.is_null() {
            return -1;
        }

        s.global_hysteresis = DEFAULT_HYSTERESIS;
        s.global_bias = 0.0;
        s.force_lod = false;
        s.forced_lod_level = 0;
        s.initialized = true;

        c::printf(
            c"LOD System initialized with capacity %u\n".as_ptr(),
            s.mesh_capacity as c_uint,
        );
        0
    }
}

/// `lod_system_shutdown`: destroys every chain, frees the table and resets
/// the system.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lod_system_shutdown() {
    // SAFETY: single-threaded C contract; entries below mesh_count are live.
    unsafe {
        let s = state();
        if !s.initialized {
            return;
        }
        for i in 0..s.mesh_count as usize {
            let entry = &*s.mesh_entries.add(i);
            if !entry.lod_chain.is_null() {
                c::lod_chain_destroy(entry.lod_chain);
            }
        }
        c::free(s.mesh_entries.cast());
        *s = ZERO_STATE;

        c::printf(c"LOD System shutdown\n".as_ptr());
    }
}

/// `lod_system_register_mesh`: stores `mesh` (not copied) under `name`
/// (truncated to 63 bytes; NULL gives `mesh_<id>`). Returns the new id, or
/// `UINT32_MAX` for a NULL mesh, an uninitialised system or a failed grow.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lod_system_register_mesh(
    mesh: *const MeshHead,
    name: *const c_char,
) -> u32 {
    // SAFETY: single-threaded C contract.
    unsafe {
        let s = state();
        if mesh.is_null() || !s.initialized {
            return u32::MAX;
        }
        if !add_mesh_entry(s, mesh, name, false) {
            return u32::MAX;
        }
        (*s.mesh_entries.add(s.mesh_count as usize - 1)).mesh_id
    }
}

/// `lod_system_unregister_mesh`: destroys the mesh's chain and removes it,
/// keeping the order of the rest.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lod_system_unregister_mesh(mesh_id: u32) -> bool {
    // SAFETY: single-threaded C contract.
    unsafe {
        let s = state();
        if !s.initialized {
            return false;
        }
        let Some(index) = find_mesh_entry_by_id(s, mesh_id) else {
            return false;
        };
        let entry = &mut *s.mesh_entries.add(index);
        if !entry.lod_chain.is_null() {
            c::lod_chain_destroy(entry.lod_chain);
            entry.lod_chain = ptr::null_mut();
        }
        let count = s.mesh_count as usize;
        for i in index..count - 1 {
            *s.mesh_entries.add(i) = *s.mesh_entries.add(i + 1);
        }
        s.mesh_count -= 1;
        true
    }
}

/// Shared tail of the two generate calls.
///
/// # Safety
/// `entry` is a live entry.
unsafe fn finish_generate(entry: &mut Entry, mesh_id: u32, chain: *mut LodChain) -> bool {
    // SAFETY: `chain` is NULL or a chain from lod_generator.
    unsafe {
        entry.lod_chain = chain;
        if chain.is_null() {
            c::printf(
                c"Failed to generate LODs for mesh %u\n".as_ptr(),
                mesh_id as c_uint,
            );
            return false;
        }
        entry.auto_generated = true;
        c::printf(
            c"Generated %u LOD levels for mesh %u (%s)\n".as_ptr(),
            (*chain).lod_count as c_uint,
            mesh_id as c_uint,
            entry.name.as_ptr(),
        );
        true
    }
}

/// `lod_system_generate_lods`: builds a chain with `lod_generate_chain_advanced`.
/// The previous chain is not destroyed (as in C).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lod_system_generate_lods(
    mesh_id: u32,
    config: *const LodGenerationConfig,
) -> bool {
    // SAFETY: single-threaded C contract.
    unsafe {
        let s = state();
        if !s.initialized {
            return false;
        }
        let Some(index) = find_mesh_entry_by_id(s, mesh_id) else {
            return false;
        };
        let entry = &mut *s.mesh_entries.add(index);
        let chain = c::lod_generate_chain_advanced(entry.original_mesh, config);
        finish_generate(entry, mesh_id, chain)
    }
}

/// `lod_system_generate_lods_simple`: builds a chain with `lod_generate_chain`.
/// The previous chain is not destroyed (as in C).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lod_system_generate_lods_simple(
    mesh_id: u32,
    ratios: *const f32,
    count: u32,
) -> bool {
    // SAFETY: single-threaded C contract.
    unsafe {
        let s = state();
        if !s.initialized {
            return false;
        }
        let Some(index) = find_mesh_entry_by_id(s, mesh_id) else {
            return false;
        };
        let entry = &mut *s.mesh_entries.add(index);
        let chain = c::lod_generate_chain(entry.original_mesh, ratios, count);
        finish_generate(entry, mesh_id, chain)
    }
}

/// `lod_system_select_lod`: the mesh to draw for `screen_size` (plus the
/// global bias). Without a chain this is the original mesh. A forced level
/// is clamped to the chain; otherwise the coarsest LOD whose switch distance
/// is above the biased size wins, and a change counts as a switch.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lod_system_select_lod(mesh_id: u32, screen_size: f32) -> *mut MeshHead {
    // SAFETY: single-threaded C contract; chain reads go where C's go.
    unsafe {
        let s = state();
        if !s.initialized {
            return ptr::null_mut();
        }
        let Some(index) = find_mesh_entry_by_id(s, mesh_id) else {
            return ptr::null_mut();
        };
        let entry = &mut *s.mesh_entries.add(index);
        let chain = entry.lod_chain;
        if chain.is_null() {
            return entry.original_mesh;
        }

        let adjusted_screen_size = screen_size + s.global_bias;

        if s.force_lod {
            // fminf(u32 -> float, u32 -> float), then float -> u32.
            let level = (s.forced_lod_level as f32).min((*chain).lod_count.wrapping_sub(1) as f32);
            return chain_lod(chain, float_to_u32(level));
        }

        let mut selected_lod: u32 = 0;
        let mut i = (*chain).lod_count.wrapping_sub(1);
        while i > 0 {
            if adjusted_screen_size < chain_switch(chain, i) {
                selected_lod = i;
                break;
            }
            i -= 1;
        }

        if selected_lod != entry.current_lod {
            entry.current_lod = selected_lod;
            entry.last_switch_distance = chain_switch(chain, selected_lod);
            s.total_lod_switches = s.total_lod_switches.wrapping_add(1);
        }

        chain_lod(chain, selected_lod)
    }
}

/// `lod_system_get_current_lod`: the last selected level, 0 if unknown.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lod_system_get_current_lod(mesh_id: u32) -> u32 {
    // SAFETY: single-threaded C contract.
    unsafe {
        let s = state();
        if !s.initialized {
            return 0;
        }
        match find_mesh_entry_by_id(s, mesh_id) {
            Some(index) => (*s.mesh_entries.add(index)).current_lod,
            None => 0,
        }
    }
}

/// `lod_system_set_lod_chain`: installs a caller-built chain, destroying the
/// previous one (even if it is the same pointer, as in C).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lod_system_set_lod_chain(mesh_id: u32, chain: *mut LodChain) -> bool {
    // SAFETY: single-threaded C contract.
    unsafe {
        let s = state();
        if !s.initialized || chain.is_null() {
            return false;
        }
        let Some(index) = find_mesh_entry_by_id(s, mesh_id) else {
            return false;
        };
        let entry = &mut *s.mesh_entries.add(index);
        if !entry.lod_chain.is_null() {
            c::lod_chain_destroy(entry.lod_chain);
        }
        entry.lod_chain = chain;
        entry.auto_generated = false;
        true
    }
}

/// `lod_system_get_lod_chain`: the mesh's chain, or NULL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lod_system_get_lod_chain(mesh_id: u32) -> *mut LodChain {
    // SAFETY: single-threaded C contract.
    unsafe {
        let s = state();
        if !s.initialized {
            return ptr::null_mut();
        }
        match find_mesh_entry_by_id(s, mesh_id) {
            Some(index) => (*s.mesh_entries.add(index)).lod_chain,
            None => ptr::null_mut(),
        }
    }
}

/// `lod_system_set_global_hysteresis`: kept only if within `[0, 1]` (NaN is
/// ignored). Works before init, as in C.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lod_system_set_global_hysteresis(hysteresis: f32) {
    // SAFETY: single-threaded C contract.
    let s = unsafe { state() };
    if (0.0..=1.0).contains(&hysteresis) {
        s.global_hysteresis = hysteresis;
    }
}

/// `lod_system_set_global_bias`: added to every screen size.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lod_system_set_global_bias(bias: f32) {
    // SAFETY: single-threaded C contract.
    unsafe { state() }.global_bias = bias;
}

/// `lod_system_force_lod_level`: every selection returns this level.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lod_system_force_lod_level(level: u32) {
    // SAFETY: single-threaded C contract.
    let s = unsafe { state() };
    s.force_lod = true;
    s.forced_lod_level = level;
}

/// `lod_system_disable_force_lod`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lod_system_disable_force_lod() {
    // SAFETY: single-threaded C contract.
    unsafe { state() }.force_lod = false;
}

/// Number of entries that have a chain.
fn meshes_with_lods(s: &State) -> u32 {
    let mut count = 0u32;
    for i in 0..s.mesh_count as usize {
        // SAFETY: i < mesh_count.
        if unsafe { !(*s.mesh_entries.add(i)).lod_chain.is_null() } {
            count += 1;
        }
    }
    count
}

/// `lod_system_get_statistics`: writes each non-NULL output; writes nothing
/// before init.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lod_system_get_statistics(
    total_meshes: *mut u32,
    meshes_with_lods_out: *mut u32,
    total_lod_switches: *mut u32,
) {
    // SAFETY: single-threaded C contract; outputs are NULL or writable.
    unsafe {
        let s = state();
        if !s.initialized {
            return;
        }
        if !total_meshes.is_null() {
            *total_meshes = s.mesh_count;
        }
        if !meshes_with_lods_out.is_null() {
            *meshes_with_lods_out = meshes_with_lods(s);
        }
        if !total_lod_switches.is_null() {
            *total_lod_switches = s.total_lod_switches;
        }
    }
}

/// `lod_system_print_statistics`: prints the counters and settings.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lod_system_print_statistics() {
    // SAFETY: single-threaded C contract; printf with matching arguments.
    unsafe {
        let s = state();
        if !s.initialized {
            c::printf(c"LOD System not initialized\n".as_ptr());
            return;
        }
        let with_lods = meshes_with_lods(s);
        c::printf(c"LOD System Statistics:\n".as_ptr());
        c::printf(
            c"  Total registered meshes: %u\n".as_ptr(),
            s.mesh_count as c_uint,
        );
        c::printf(c"  Meshes with LODs: %u\n".as_ptr(), with_lods as c_uint);
        c::printf(
            c"  Total LOD switches: %u\n".as_ptr(),
            s.total_lod_switches as c_uint,
        );
        c::printf(
            c"  Global hysteresis: %.3f\n".as_ptr(),
            c_double::from(s.global_hysteresis),
        );
        c::printf(
            c"  Global bias: %.3f\n".as_ptr(),
            c_double::from(s.global_bias),
        );
        let force: &core::ffi::CStr = if s.force_lod { c"Yes" } else { c"No" };
        c::printf(c"  Force LOD: %s\n".as_ptr(), force.as_ptr());
        if s.force_lod {
            c::printf(
                c"  Forced LOD level: %u\n".as_ptr(),
                s.forced_lod_level as c_uint,
            );
        }
    }
}

/// `lod_system_print_mesh_info`: prints one entry and its chain.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lod_system_print_mesh_info(mesh_id: u32) {
    // SAFETY: single-threaded C contract; chain meshes are live, as C assumes.
    unsafe {
        let s = state();
        if !s.initialized {
            return;
        }
        let Some(index) = find_mesh_entry_by_id(s, mesh_id) else {
            c::printf(c"Mesh %u not found\n".as_ptr(), mesh_id as c_uint);
            return;
        };
        let entry = &*s.mesh_entries.add(index);

        c::printf(
            c"Mesh Info for ID %u (%s):\n".as_ptr(),
            mesh_id as c_uint,
            entry.name.as_ptr(),
        );
        c::printf(c"  Mesh ID: %u\n".as_ptr(), entry.mesh_id as c_uint);
        c::printf(c"  Current LOD: %u\n".as_ptr(), entry.current_lod as c_uint);
        let auto: &core::ffi::CStr = if entry.auto_generated { c"Yes" } else { c"No" };
        c::printf(c"  Auto-generated: %s\n".as_ptr(), auto.as_ptr());

        let chain = entry.lod_chain;
        if chain.is_null() {
            c::printf(c"  No LOD chain generated\n".as_ptr());
            return;
        }
        c::printf(c"  LOD Count: %u\n".as_ptr(), (*chain).lod_count as c_uint);
        c::printf(c"  LOD Levels:\n".as_ptr());
        let mut i: u32 = 0;
        while i < (*chain).lod_count {
            let lod_mesh = chain_lod(chain, i);
            c::printf(
                c"    LOD %u: %u vertices, %u triangles, switch at %.3f\n".as_ptr(),
                i as c_uint,
                (*lod_mesh).vertex_count as c_uint,
                ((*lod_mesh).index_count / 3) as c_uint,
                c_double::from(chain_switch(chain, i)),
            );
            i += 1;
        }
    }
}
