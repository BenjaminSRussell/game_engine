//! The Lumen surface-cache card placement registry from
//! `src/engine/lighting/lumen/surface_cache/card_placement.c`, ported to
//! Rust. Every export keeps its C name and ABI (`card_placement.h`).
//!
//! The C file is a fixed table of 256 placement slots behind a global
//! "initialized" flag. Behaviour matches C exactly, quirks included:
//! - `lumen_card_placement_init` on an initialized registry returns 0 and
//!   keeps every live slot; only a first (or post-shutdown) init clears the
//!   table.
//! - `lumen_card_placement_shutdown` clears the flag and the count but not
//!   the slots; the next init wipes them.
//! - `lumen_card_placement_create` takes the lowest free slot, stores only
//!   `desc->flags` (`user_data` is ignored), returns -1 when uninitialized
//!   or given a NULL pointer and -2 when all 256 slots are live.
//! - `lumen_card_placement_destroy` of an out-of-range or free slot does
//!   nothing.
//! - `lumen_card_placement_get_memory_usage` is `sizeof` the table
//!   (256 * 12 bytes), whatever the state.
//! - `lumen_card_placement_update`, `_mark_dirty` and `_process_pending`
//!   are stubs in C and stay no-ops returning 0, even before init.
//!
//! Deliberate difference: `lumen_card_placement_debug_print` formats its
//! line in Rust and writes it with the C library `puts` instead of `printf`
//! (the same bytes, through the same C `stdout` buffer). `printf` is not a
//! linkable symbol in the MSVC C runtime, so `puts` keeps the crate linkable
//! on every target.

#![allow(
    clippy::missing_safety_doc,
    reason = "every export mirrors a C function; the C header is the contract"
)]

use core::cell::UnsafeCell;
use core::ffi::{c_char, c_int, c_void};

#[cfg(test)]
mod tests;

unsafe extern "C" {
    /// The C library `puts`, so the debug line shares C's `stdout` buffer.
    fn puts(s: *const c_char) -> c_int;
}

/// `MAX_PLACEMENTS`: the size of the slot table.
pub const MAX_PLACEMENTS: u32 = 256;

/// `lumen_card_placement_handle_t`: the slot index of a placement.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LumenCardPlacementHandle {
    /// Slot index.
    pub id: u32,
}

/// `lumen_card_placement_desc_t`: creation parameters.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct LumenCardPlacementDesc {
    /// Flags stored in the slot.
    pub flags: u32,
    /// Caller data; C ignores it.
    pub user_data: *mut c_void,
}

/// `lumen_card_placement_info_t`: one slot of the table.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LumenCardPlacementInfo {
    /// Slot index.
    pub id: u32,
    /// Flags from the descriptor.
    pub flags: u32,
    /// Whether the slot is in use.
    pub initialized: bool,
}

const EMPTY: LumenCardPlacementInfo = LumenCardPlacementInfo {
    id: 0,
    flags: 0,
    initialized: false,
};

/// The C file's statics.
struct State {
    placements: [LumenCardPlacementInfo; MAX_PLACEMENTS as usize],
    count: u32,
    initialized: bool,
}

struct Global(UnsafeCell<State>);
// SAFETY: the C API is single-threaded; callers serialise access, as they
// had to with the C statics.
unsafe impl Sync for Global {}

static STATE: Global = Global(UnsafeCell::new(State {
    placements: [EMPTY; MAX_PLACEMENTS as usize],
    count: 0,
    initialized: false,
}));

#[allow(
    clippy::mut_from_ref,
    reason = "the C statics are one global, accessed single-threaded"
)]
fn state() -> &'static mut State {
    // SAFETY: single-threaded C contract; no reference outlives the export
    // that took it, and no export calls another while holding one.
    unsafe { &mut *STATE.0.get() }
}

/// `lumen_card_placement_init`: clear the table unless already initialized.
#[unsafe(no_mangle)]
pub extern "C" fn lumen_card_placement_init() -> c_int {
    let s = state();
    if s.initialized {
        return 0;
    }
    s.placements = [EMPTY; MAX_PLACEMENTS as usize];
    s.count = 0;
    s.initialized = true;
    0
}

/// `lumen_card_placement_shutdown`: clear the flag and count, keep the slots.
#[unsafe(no_mangle)]
pub extern "C" fn lumen_card_placement_shutdown() {
    let s = state();
    s.initialized = false;
    s.count = 0;
}

/// `lumen_card_placement_create`: take the lowest free slot.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lumen_card_placement_create(
    out_handle: *mut LumenCardPlacementHandle,
    desc: *const LumenCardPlacementDesc,
) -> c_int {
    let s = state();
    if !s.initialized || out_handle.is_null() || desc.is_null() {
        return -1;
    }
    for i in 0..MAX_PLACEMENTS {
        let slot = &mut s.placements[i as usize];
        if !slot.initialized {
            slot.id = i;
            // SAFETY: desc is non-null and the caller passes a valid desc.
            slot.flags = unsafe { (*desc).flags };
            slot.initialized = true;
            // SAFETY: out_handle is non-null and points to a handle.
            unsafe { (*out_handle).id = i };
            s.count = s.count.wrapping_add(1);
            return 0;
        }
    }
    -2
}

/// `lumen_card_placement_destroy`: free a live slot.
#[unsafe(no_mangle)]
pub extern "C" fn lumen_card_placement_destroy(handle: LumenCardPlacementHandle) {
    let s = state();
    if !s.initialized || handle.id >= MAX_PLACEMENTS {
        return;
    }
    let slot = &mut s.placements[handle.id as usize];
    if slot.initialized {
        slot.initialized = false;
        s.count = s.count.wrapping_sub(1);
    }
}

fn is_valid(s: &State, handle: LumenCardPlacementHandle) -> bool {
    s.initialized && handle.id < MAX_PLACEMENTS && s.placements[handle.id as usize].initialized
}

/// `lumen_card_placement_is_valid`: initialized, in range and live.
#[unsafe(no_mangle)]
pub extern "C" fn lumen_card_placement_is_valid(handle: LumenCardPlacementHandle) -> bool {
    is_valid(state(), handle)
}

/// `lumen_card_placement_get_info`: copy a live slot out.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lumen_card_placement_get_info(
    handle: LumenCardPlacementHandle,
    out_info: *mut LumenCardPlacementInfo,
) -> c_int {
    let s = state();
    if !is_valid(s, handle) || out_info.is_null() {
        return -1;
    }
    // SAFETY: out_info is non-null and points to an info struct.
    unsafe { *out_info = s.placements[handle.id as usize] };
    0
}

/// `lumen_card_placement_get_count`: live slots (0 after shutdown).
#[unsafe(no_mangle)]
pub extern "C" fn lumen_card_placement_get_count() -> u32 {
    state().count
}

/// `lumen_card_placement_get_memory_usage`: `sizeof` the slot table.
#[unsafe(no_mangle)]
pub extern "C" fn lumen_card_placement_get_memory_usage() -> usize {
    core::mem::size_of::<[LumenCardPlacementInfo; MAX_PLACEMENTS as usize]>()
}

/// `lumen_card_placement_update`: a stub in C; returns 0.
#[unsafe(no_mangle)]
pub extern "C" fn lumen_card_placement_update(
    _handle: LumenCardPlacementHandle,
    _data: *const c_void,
    _size: usize,
) -> c_int {
    0
}

/// `lumen_card_placement_mark_dirty`: a stub in C; does nothing.
#[unsafe(no_mangle)]
pub extern "C" fn lumen_card_placement_mark_dirty(_handle: LumenCardPlacementHandle) {}

/// `lumen_card_placement_process_pending`: a stub in C; returns 0.
#[unsafe(no_mangle)]
pub extern "C" fn lumen_card_placement_process_pending() -> c_int {
    0
}

/// The line `lumen_card_placement_debug_print` writes, without its newline,
/// NUL-terminated.
fn debug_line(count: u32) -> Vec<u8> {
    let mut line = format!("Lumen Card Placements: {count} active").into_bytes();
    line.push(0);
    line
}

/// `lumen_card_placement_debug_print`: `"Lumen Card Placements: %u active\n"`
/// on `stdout`.
#[unsafe(no_mangle)]
pub extern "C" fn lumen_card_placement_debug_print() {
    let line = debug_line(state().count);
    // SAFETY: line is NUL-terminated; puts appends the newline.
    unsafe { puts(line.as_ptr().cast()) };
}
