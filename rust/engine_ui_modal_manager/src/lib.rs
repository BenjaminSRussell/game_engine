//! The modal dialog manager from `src/engine/ui/modal_manager.c`, ported to
//! Rust. Every export keeps its C name and ABI (`modal_manager.h`). The unified
//! allocator and logger stay in C and are called through [`c`]; like C, the
//! manager and its dialog array come from `memory_alloc` and go back through
//! plain `free`.
//!
//! Deliberate difference from the C code (where C crashes):
//! - When growing the dialog array fails (`memory_alloc` returns NULL),
//!   `modal_manager_push` leaves the manager unchanged and returns: no dialog
//!   is added, no Z-index is allocated and nothing is logged. C copied into
//!   or wrote through the NULL pointer.
//!
//! Every other behaviour matches C, including the quirks: `push` allocates a
//! Z-index and throws it away (only `next_z_index` moves); `pop` and `remove`
//! never touch `next_z_index`, only `clear` resets it; `get_global` logs
//! "Created global modal manager" even when the creation failed; the event
//! handler never consumes an event; and the fresh dialog array is not zeroed
//! beyond the copied entries.

#![allow(
    clippy::missing_safety_doc,
    reason = "every export mirrors a C function; the C header is the contract"
)]
#![allow(
    improper_ctypes,
    improper_ctypes_definitions,
    reason = "Vec4 carries a float32x4_t / __m128 member, which rustc calls \
              FFI-unsafe, but it mirrors the C union exactly; that is what fixes \
              the calling convention"
)]

mod c;
#[cfg(test)]
mod tests;
mod types;

pub use types::{ModalBackdrop, ModalManager, UIDialog, UIEvent, Vec4};

use c::clog;
use core::ffi::{c_double, c_uint};
use core::ptr;
use core::sync::atomic::{AtomicPtr, Ordering};

/// `g_global_modal_manager`. C uses a plain static; the atomic only avoids a
/// `static mut` (C is not thread safe here, and neither is this).
static GLOBAL: AtomicPtr<ModalManager> = AtomicPtr::new(ptr::null_mut());

/// C `fmaxf` as glibc and mingw-w64 implement it: `x` when `x >= y` or `y` is
/// NaN, otherwise `y`. Unlike `f32::max`, the order of equal zeros is fixed.
fn fmaxf(x: f32, y: f32) -> f32 {
    if x >= y || y.is_nan() { x } else { y }
}

/// C `fminf`: `x` when `x <= y` or `y` is NaN, otherwise `y`.
fn fminf(x: f32, y: f32) -> f32 {
    if x <= y || y.is_nan() { x } else { y }
}

/// `modal_manager_grow_capacity`. Returns false (and leaves the manager as it
/// was) when the allocation fails; see the crate docs.
unsafe fn grow_capacity(manager: *mut ModalManager) -> bool {
    // SAFETY: the caller passes a live manager whose `dialogs` holds `count`
    // entries (or is NULL).
    unsafe {
        let m = &mut *manager;
        let new_capacity = if m.capacity == 0 {
            4
        } else {
            m.capacity.wrapping_mul(2)
        };
        let new_dialogs = c::memory_alloc(size_of::<*mut UIDialog>() * new_capacity as usize)
            .cast::<*mut UIDialog>();
        if new_dialogs.is_null() {
            return false;
        }
        if !m.dialogs.is_null() {
            ptr::copy_nonoverlapping(m.dialogs, new_dialogs, m.count as usize);
            c::free(m.dialogs.cast());
        }
        m.dialogs = new_dialogs;
        m.capacity = new_capacity;
        true
    }
}

/// Returns the global manager, creating it on first use.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn modal_manager_get_global() -> *mut ModalManager {
    if GLOBAL.load(Ordering::Relaxed).is_null() {
        // SAFETY: plain call.
        GLOBAL.store(unsafe { modal_manager_create() }, Ordering::Relaxed);
        clog!(INFO, c"Created global modal manager");
    }
    GLOBAL.load(Ordering::Relaxed)
}

/// Creates a manager with the C defaults, or NULL when allocation fails.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn modal_manager_create() -> *mut ModalManager {
    // SAFETY: a fresh allocation of the right size, zeroed before use.
    unsafe {
        let manager = c::memory_alloc(size_of::<ModalManager>()).cast::<ModalManager>();
        if manager.is_null() {
            clog!(ERROR, c"Failed to allocate modal manager");
            return ptr::null_mut();
        }
        ptr::write_bytes(manager.cast::<u8>(), 0, size_of::<ModalManager>());
        let m = &mut *manager;

        m.backdrop.color = Vec4::new(0.0, 0.0, 0.0, 0.8);
        m.backdrop.opacity = 0.8;
        m.backdrop.intercept_events = true;
        m.backdrop.fade = 0.0;

        m.base_z_index = 1000;
        m.z_index_step = 10;
        m.next_z_index = m.base_z_index;

        m.intercept_events = true;
        m.backdrop_visible = true;
        m.animation_speed = 2.0;

        m.dialogs = ptr::null_mut();
        m.count = 0;
        m.capacity = 0;

        clog!(INFO, c"Created modal manager instance");
        manager
    }
}

/// Clears the stack (without destroying the dialogs) and frees the manager.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn modal_manager_destroy(manager: *mut ModalManager) {
    if manager.is_null() {
        return;
    }
    // SAFETY: the caller passes a live manager.
    unsafe {
        modal_manager_clear(manager);
        if !(*manager).dialogs.is_null() {
            c::free((*manager).dialogs.cast());
            (*manager).dialogs = ptr::null_mut();
        }
        c::free(manager.cast());
    }
    clog!(INFO, c"Destroyed modal manager");
}

/// Creates the global manager if there is none (no log line, unlike
/// `get_global`).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn modal_manager_init_global() {
    if GLOBAL.load(Ordering::Relaxed).is_null() {
        // SAFETY: plain call.
        GLOBAL.store(unsafe { modal_manager_create() }, Ordering::Relaxed);
    }
}

/// Destroys the global manager, if any.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn modal_manager_shutdown_global() {
    let global = GLOBAL.load(Ordering::Relaxed);
    if !global.is_null() {
        // SAFETY: the global is live until this call.
        unsafe { modal_manager_destroy(global) };
        GLOBAL.store(ptr::null_mut(), Ordering::Relaxed);
    }
}

/// Pushes `dialog` onto the stack, growing it as needed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn modal_manager_push(manager: *mut ModalManager, dialog: *mut UIDialog) {
    if manager.is_null() || dialog.is_null() {
        return;
    }
    // SAFETY: the caller passes a live manager.
    unsafe {
        if (*manager).count >= (*manager).capacity && !grow_capacity(manager) {
            return;
        }
        let m = &mut *manager;
        *m.dialogs.add(m.count as usize) = dialog;
        m.count += 1;

        let z_index = modal_manager_allocate_z_index(manager);
        clog!(
            INFO,
            c"Pushed modal dialog (Z-index: %u), total modals: %u",
            z_index as c_uint,
            (*manager).count as c_uint
        );
    }
}

/// Removes and returns the top dialog, or NULL when the stack is empty.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn modal_manager_pop(manager: *mut ModalManager) -> *mut UIDialog {
    // SAFETY: the caller passes a live manager or NULL.
    unsafe {
        if manager.is_null() || (*manager).count == 0 {
            return ptr::null_mut();
        }
        let m = &mut *manager;
        m.count -= 1;
        let slot = m.dialogs.add(m.count as usize);
        let dialog = *slot;
        *slot = ptr::null_mut();
        clog!(
            INFO,
            c"Popped modal dialog, remaining modals: %u",
            m.count as c_uint
        );
        dialog
    }
}

/// The top dialog, or NULL when the stack is empty.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn modal_manager_get_top(manager: *const ModalManager) -> *mut UIDialog {
    // SAFETY: the caller passes a live manager or NULL.
    unsafe {
        if manager.is_null() || (*manager).count == 0 {
            return ptr::null_mut();
        }
        *(*manager).dialogs.add((*manager).count as usize - 1)
    }
}

/// The number of dialogs on the stack (0 for NULL).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn modal_manager_get_count(manager: *const ModalManager) -> u32 {
    if manager.is_null() {
        return 0;
    }
    // SAFETY: the caller passes a live manager.
    unsafe { (*manager).count }
}

/// Whether the stack is not empty.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn modal_manager_has_active_modal(manager: *const ModalManager) -> bool {
    if manager.is_null() {
        return false;
    }
    // SAFETY: the caller passes a live manager.
    unsafe { (*manager).count > 0 }
}

/// Removes the first occurrence of `dialog`, shifting the rest down.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn modal_manager_remove(
    manager: *mut ModalManager,
    dialog: *mut UIDialog,
) -> bool {
    if manager.is_null() || dialog.is_null() {
        return false;
    }
    // SAFETY: the caller passes a live manager whose `dialogs` holds `count`
    // entries.
    unsafe {
        let m = &mut *manager;
        for i in 0..m.count as usize {
            if *m.dialogs.add(i) == dialog {
                for j in i..m.count as usize - 1 {
                    *m.dialogs.add(j) = *m.dialogs.add(j + 1);
                }
                m.count -= 1;
                *m.dialogs.add(m.count as usize) = ptr::null_mut();
                clog!(
                    INFO,
                    c"Removed modal dialog, remaining modals: %u",
                    m.count as c_uint
                );
                return true;
            }
        }
    }
    false
}

/// Empties the stack and resets the Z-index allocator to the base.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn modal_manager_clear(manager: *mut ModalManager) {
    if manager.is_null() {
        return;
    }
    // SAFETY: the caller passes a live manager whose `dialogs` holds `count`
    // entries.
    unsafe {
        let m = &mut *manager;
        for i in 0..m.count as usize {
            *m.dialogs.add(i) = ptr::null_mut();
        }
        m.count = 0;
        m.next_z_index = m.base_z_index;
    }
    clog!(INFO, c"Cleared all modals from modal manager");
}

/// Sets the backdrop colour (alpha included; `opacity` is left alone).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn modal_manager_set_backdrop_color(manager: *mut ModalManager, color: Vec4) {
    if manager.is_null() {
        return;
    }
    // SAFETY: the caller passes a live manager.
    unsafe { (*manager).backdrop.color = color };
    let [x, y, z, w] = color.lanes();
    clog!(
        DEBUG,
        c"Set backdrop color to (%.2f, %.2f, %.2f, %.2f)",
        x as c_double,
        y as c_double,
        z as c_double,
        w as c_double
    );
}

/// Sets the opacity, clamped to [0, 1] (NaN gives 1), and the colour's alpha.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn modal_manager_set_backdrop_opacity(
    manager: *mut ModalManager,
    opacity: f32,
) {
    if manager.is_null() {
        return;
    }
    // SAFETY: the caller passes a live manager; `e` covers the whole union.
    unsafe {
        let b = &mut (*manager).backdrop;
        b.opacity = fmaxf(0.0, fminf(1.0, opacity));
        b.color.e[3] = b.opacity;
        clog!(
            DEBUG,
            c"Set backdrop opacity to %.2f",
            b.opacity as c_double
        );
    }
}

/// Shows or hides the backdrop.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn modal_manager_set_backdrop_visible(
    manager: *mut ModalManager,
    visible: bool,
) {
    if manager.is_null() {
        return;
    }
    // SAFETY: the caller passes a live manager.
    unsafe { (*manager).backdrop_visible = visible };
}

/// Sets `backdrop.intercept_events` (not the manager's own flag).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn modal_manager_set_backdrop_intercept_events(
    manager: *mut ModalManager,
    intercept: bool,
) {
    if manager.is_null() {
        return;
    }
    // SAFETY: the caller passes a live manager.
    unsafe { (*manager).backdrop.intercept_events = intercept };
}

/// Sets the fade speed, at least 0.1 (NaN gives 0.1).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn modal_manager_set_animation_speed(manager: *mut ModalManager, speed: f32) {
    if manager.is_null() {
        return;
    }
    // SAFETY: the caller passes a live manager.
    unsafe { (*manager).animation_speed = fmaxf(0.1, speed) };
}

/// Logs the event type when a modal is active; never consumes the event.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn modal_manager_handle_event(
    manager: *mut ModalManager,
    event: *mut UIEvent,
) -> bool {
    if manager.is_null() || event.is_null() {
        return false;
    }
    // SAFETY: the caller passes a live manager and event.
    unsafe {
        if (*manager).count == 0 {
            return false;
        }
        if modal_manager_get_top(manager).is_null() {
            return false;
        }
        clog!(
            DEBUG,
            c"Modal manager handling event type: %u",
            (*event).event_type as c_uint
        );
    }
    false
}

/// Moves the backdrop fade towards 1 while a modal is active, towards 0
/// otherwise. `dt <= 0` is ignored (a NaN `dt` is not).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn modal_manager_update(manager: *mut ModalManager, dt: f32) {
    if manager.is_null() || dt <= 0.0 {
        return;
    }
    // SAFETY: the caller passes a live manager.
    unsafe {
        let m = &mut *manager;
        if m.count > 0 {
            m.backdrop.fade = fminf(1.0, m.backdrop.fade + dt * m.animation_speed);
        } else {
            m.backdrop.fade = fmaxf(0.0, m.backdrop.fade - dt * m.animation_speed);
        }
    }
}

/// Returns `next_z_index` and advances it by the step (wrapping like C).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn modal_manager_allocate_z_index(manager: *mut ModalManager) -> u32 {
    if manager.is_null() {
        return 0;
    }
    // SAFETY: the caller passes a live manager.
    unsafe {
        let m = &mut *manager;
        let z_index = m.next_z_index;
        m.next_z_index = m.next_z_index.wrapping_add(m.z_index_step);
        z_index
    }
}

/// Sets the base Z-index and restarts allocation there.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn modal_manager_set_base_z_index(
    manager: *mut ModalManager,
    base_index: u32,
) {
    if manager.is_null() {
        return;
    }
    // SAFETY: the caller passes a live manager.
    unsafe {
        (*manager).base_z_index = base_index;
        (*manager).next_z_index = base_index;
    }
}

/// Sets the Z-index step (0 becomes 1).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn modal_manager_set_z_index_step(manager: *mut ModalManager, step: u32) {
    if manager.is_null() {
        return;
    }
    // SAFETY: the caller passes a live manager.
    unsafe { (*manager).z_index_step = if step > 0 { step } else { 1 } };
}

/// Backdrop rendering is a TODO in C too; it only logs the final opacity.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn modal_manager_render_backdrop(manager: *mut ModalManager, layer: u32) {
    if manager.is_null() {
        return;
    }
    // SAFETY: the caller passes a live manager.
    unsafe {
        let m = &*manager;
        if !m.backdrop_visible || m.count == 0 {
            return;
        }
        let final_opacity = m.backdrop.opacity * m.backdrop.fade;
        clog!(
            DEBUG,
            c"Render backdrop at layer %u with opacity %.2f",
            layer as c_uint,
            final_opacity as c_double
        );
    }
}

/// Dialog rendering is a TODO in C too; it logs each non-NULL entry.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn modal_manager_render_dialogs(manager: *mut ModalManager) {
    if manager.is_null() {
        return;
    }
    // SAFETY: the caller passes a live manager whose `dialogs` holds `count`
    // entries.
    unsafe {
        let m = &*manager;
        for i in 0..m.count {
            if !(*m.dialogs.add(i as usize)).is_null() {
                clog!(DEBUG, c"Render modal dialog %u", i as c_uint);
            }
        }
    }
}

/// Whether a modal is active and the manager intercepts events.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn modal_manager_is_blocking_input(manager: *const ModalManager) -> bool {
    if manager.is_null() {
        return false;
    }
    // SAFETY: the caller passes a live manager.
    unsafe { (*manager).count > 0 && (*manager).intercept_events }
}

/// The current backdrop fade (0 for NULL).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn modal_manager_get_backdrop_fade(manager: *const ModalManager) -> f32 {
    if manager.is_null() {
        return 0.0;
    }
    // SAFETY: the caller passes a live manager.
    unsafe { (*manager).backdrop.fade }
}

/// `base + (count - 1) * step` (wrapping like C), or 0 with no modals.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn modal_manager_get_top_z_index(manager: *const ModalManager) -> u32 {
    // SAFETY: the caller passes a live manager or NULL.
    unsafe {
        if manager.is_null() || (*manager).count == 0 {
            return 0;
        }
        let m = &*manager;
        m.base_z_index
            .wrapping_add((m.count - 1).wrapping_mul(m.z_index_step))
    }
}
