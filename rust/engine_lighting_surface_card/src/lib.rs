//! The Lumen surface card pool from
//! `src/engine/lighting/lumen/surface_cache/surface_card.c`, ported to Rust.
//! Every export keeps its C name and ABI (`surface_card.h`).
//!
//! The pool is a heap table of [`MAX_SURFACE_CARDS`] slots, zeroed at init
//! (C `calloc`) and freed at shutdown. A handle is the slot index.
//! `lumen_surface_card_create` takes the first inactive slot;
//! `lumen_surface_card_generate_for_mesh` makes six placeholder cards (one per
//! axis face, position 0, extent 1) and rolls them all back if the pool fills
//! part way. The pool makes no GPU or renderer calls; its one outside call is
//! libc `printf` in `lumen_surface_card_debug_print`.
//!
//! Behaviour matches C exactly, quirks included:
//! - `generate_for_mesh` writes 6 to `*out_count` before it creates anything
//!   and 0 after a rollback; handles past the failing face are not written.
//! - Destroy only clears the slot's active flag; the card's data stays and is
//!   overwritten field by field (not zeroed) when the slot is reused.
//! - `get_info` copies only id, position (all four lanes) and active, and
//!   sets `initialized`; the info struct's padding is untouched.
//! - `get_memory_usage` returns the full table size whether or not the pool
//!   is initialised.
//! - `update`, `mark_dirty` and `process_pending` do nothing (`update`
//!   returns 0 even when the pool is not initialised).
//!
//! Like C, the pool is not thread-safe: callers must not use it from two
//! threads at once.

#![allow(
    clippy::missing_safety_doc,
    reason = "every export mirrors a C function; the C header is the contract"
)]

mod c;
#[cfg(test)]
mod tests;
mod types;

pub use types::{
    AtlasRegion, SurfaceCard, SurfaceCardDesc, SurfaceCardHandle, SurfaceCardInfo, Vec3,
};

use core::cell::UnsafeCell;
use core::ffi::{c_int, c_uint, c_void};
use core::ptr;
use std::alloc::{Layout, alloc_zeroed, dealloc};

/// `MAX_SURFACE_CARDS`: the number of slots.
pub const MAX_SURFACE_CARDS: u32 = 1024;

/// The C file statics `g_surface_cards`, `g_card_count`, `g_initialized`.
struct State {
    cards: *mut SurfaceCard,
    count: u32,
    initialized: bool,
}

/// A static the C code mutates freely. Like C, nothing serialises access;
/// see the crate documentation.
struct Global<T>(UnsafeCell<T>);

// SAFETY: the C API is single-threaded by contract; this only lets the static
// exist. Every access goes through the exports, which callers must not run
// concurrently (as in C).
unsafe impl<T> Sync for Global<T> {}

static STATE: Global<State> = Global(UnsafeCell::new(State {
    cards: ptr::null_mut(),
    count: 0,
    initialized: false,
}));

/// The pool state.
///
/// # Safety
/// No other reference to the state may be live; see [`Global`].
unsafe fn state() -> &'static mut State {
    // SAFETY: the caller guarantees exclusive access.
    unsafe { &mut *STATE.0.get() }
}

/// The layout of the slot table (`calloc(MAX_SURFACE_CARDS, sizeof card)`).
fn table_layout() -> Layout {
    Layout::new::<[SurfaceCard; MAX_SURFACE_CARDS as usize]>()
}

/// Allocates the zeroed slot table; does nothing if the pool is already
/// initialised. Returns 0, or -1 if the allocation fails.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lumen_surface_card_init() -> c_int {
    // SAFETY: single-threaded by contract.
    let s = unsafe { state() };
    if s.initialized {
        return 0;
    }

    // SAFETY: the layout has a non-zero size. All-zero bytes are a valid
    // `SurfaceCard` (floats 0, integers 0, `active` false), as after calloc.
    let cards = unsafe { alloc_zeroed(table_layout()) }.cast::<SurfaceCard>();
    if cards.is_null() {
        return -1;
    }
    s.cards = cards;

    s.count = 0;
    s.initialized = true;
    0
}

/// Frees the slot table and marks the pool uninitialised.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lumen_surface_card_shutdown() {
    // SAFETY: single-threaded by contract.
    let s = unsafe { state() };
    if !s.initialized {
        return;
    }
    // SAFETY: `cards` came from `alloc_zeroed` with this layout in init.
    unsafe { dealloc(s.cards.cast(), table_layout()) };
    s.cards = ptr::null_mut();
    s.count = 0;
    s.initialized = false;
}

/// Puts `*desc` in the first inactive slot and writes its index to
/// `*out_handle`. Returns 0; -1 if the pool is not initialised or a pointer is
/// NULL; -2 if every slot is active (`*out_handle` is then left alone).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lumen_surface_card_create(
    out_handle: *mut SurfaceCardHandle,
    desc: *const SurfaceCardDesc,
) -> c_int {
    // SAFETY: single-threaded by contract.
    let s = unsafe { state() };
    if !s.initialized || out_handle.is_null() || desc.is_null() {
        return -1;
    }

    for i in 0..MAX_SURFACE_CARDS {
        // SAFETY: `i` is below the table length; the table is live while
        // initialised.
        let card = unsafe { s.cards.add(i as usize) };
        // SAFETY: as above; `desc` and `out_handle` are valid per the C
        // contract. Fields are read and written in C's order.
        unsafe {
            if !(*card).active {
                (*card).position = (*desc).position;
                (*card).normal = (*desc).normal;
                (*card).extent = (*desc).extent;
                (*card).mesh_id = (*desc).mesh_id;
                (*card).active = true;

                (*out_handle).id = i;
                s.count = s.count.wrapping_add(1);
                return 0;
            }
        }
    }

    -2 // Full
}

/// Marks the handle's slot inactive. Ignores out-of-range and inactive
/// handles and calls before init.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lumen_surface_card_destroy(handle: SurfaceCardHandle) {
    // SAFETY: single-threaded by contract.
    let s = unsafe { state() };
    if !s.initialized || handle.id >= MAX_SURFACE_CARDS {
        return;
    }
    // SAFETY: the index is in range and the table is live.
    let card = unsafe { &mut *s.cards.add(handle.id as usize) };
    if card.active {
        card.active = false;
        s.count = s.count.wrapping_sub(1);
    }
}

/// Face normals `+X, -X, +Y, -Y, +Z, -Z`, as in C.
const NORMALS: [[f32; 3]; 6] = [
    [1.0, 0.0, 0.0],
    [-1.0, 0.0, 0.0],
    [0.0, 1.0, 0.0],
    [0.0, -1.0, 0.0],
    [0.0, 0.0, 1.0],
    [0.0, 0.0, -1.0],
];

/// Creates six placeholder cards for `mesh_id`, one per axis face, writing
/// their handles to `out_handles[0..6]` and 6 to `*out_count`. If a create
/// fails, destroys the cards this call made, sets `*out_count` to 0 and
/// returns the create's error. -1 if the pool is not initialised or a pointer
/// is NULL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lumen_surface_card_generate_for_mesh(
    mesh_id: u32,
    out_handles: *mut SurfaceCardHandle,
    out_count: *mut u32,
) -> c_int {
    {
        // SAFETY: single-threaded by contract; the borrow ends before the
        // nested export calls below take their own.
        let s = unsafe { state() };
        if !s.initialized || out_handles.is_null() || out_count.is_null() {
            return -1;
        }
    }

    // Writes go through the raw pointers in C's order, so aliasing between
    // `out_count` and `out_handles` behaves as in C.
    // SAFETY: valid per the C contract.
    unsafe { *out_count = 6 };
    for (i, n) in NORMALS.iter().enumerate() {
        let desc = SurfaceCardDesc {
            position: Vec3::new(0.0, 0.0, 0.0), // Placeholder
            normal: Vec3::new(n[0], n[1], n[2]),
            extent: Vec3::new(1.0, 1.0, 1.0), // Placeholder
            mesh_id,
            flags: 0,
        };

        // SAFETY: `out_handles` holds at least six handles per the C contract.
        let rc = unsafe { lumen_surface_card_create(out_handles.add(i), &desc) };
        if rc != 0 {
            // All or nothing, as in C: release the cards this call made.
            for j in 0..i {
                // SAFETY: as above; handle `j` was written by its create.
                unsafe { lumen_surface_card_destroy(*out_handles.add(j)) };
            }
            // SAFETY: valid per the C contract.
            unsafe { *out_count = 0 };
            return rc;
        }
    }

    0
}

/// True if the pool is initialised and the handle's slot is active.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lumen_surface_card_is_valid(handle: SurfaceCardHandle) -> bool {
    // SAFETY: single-threaded by contract.
    let s = unsafe { state() };
    // SAFETY: the index is checked before the read and the table is live
    // while initialised (C short-circuits the same way).
    s.initialized
        && handle.id < MAX_SURFACE_CARDS
        && unsafe { (*s.cards.add(handle.id as usize)).active }
}

/// Copies the id, position and active flag of a valid card into `*out_info`
/// and sets its `initialized`. Returns 0, or -1 for an invalid handle or a
/// NULL `out_info`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lumen_surface_card_get_info(
    handle: SurfaceCardHandle,
    out_info: *mut SurfaceCardInfo,
) -> c_int {
    // SAFETY: plain call; single-threaded by contract.
    if !unsafe { lumen_surface_card_is_valid(handle) } || out_info.is_null() {
        return -1;
    }

    // SAFETY: the handle is valid, so the slot is in range and the table is
    // live; `out_info` is non-NULL and valid per the C contract. Only the four
    // members C writes are written.
    unsafe {
        let card = state().cards.add(handle.id as usize);
        (*out_info).id = handle.id;
        (*out_info).position = (*card).position;
        (*out_info).active = (*card).active;
        (*out_info).initialized = true;
    }
    0
}

/// The number of active cards.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lumen_surface_card_get_count() -> u32 {
    // SAFETY: single-threaded by contract.
    unsafe { state() }.count
}

/// `MAX_SURFACE_CARDS * sizeof(lumen_surface_card_t)`, initialised or not.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lumen_surface_card_get_memory_usage() -> usize {
    MAX_SURFACE_CARDS as usize * size_of::<SurfaceCard>()
}

/// Does nothing and returns 0 (a stub in C).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lumen_surface_card_update(
    handle: SurfaceCardHandle,
    data: *const c_void,
    size: usize,
) -> c_int {
    let _ = (handle, data, size);
    0
}

/// Does nothing (a stub in C).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lumen_surface_card_mark_dirty(handle: SurfaceCardHandle) {
    let _ = handle;
}

/// Does nothing and returns 0 (a stub in C).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lumen_surface_card_process_pending() -> c_int {
    0
}

/// Prints `Lumen Surface Cards: <count> active` to stdout.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lumen_surface_card_debug_print() {
    // SAFETY: single-threaded by contract; the format takes one unsigned int.
    unsafe {
        c::printf(
            c"Lumen Surface Cards: %u active\n".as_ptr(),
            state().count as c_uint,
        );
    }
}
