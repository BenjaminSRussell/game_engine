//! The solver: walks an element tree, runs the flex or grid layout of every
//! container, then recurses into the children with the sizes that layout gave
//! them. Same statement order as `layout_solver.c`, so the calls into C (the
//! clock, the invalidation system, the logger) happen in the same sequence and
//! the float time sum rounds the same way.

use crate::c::{self, clog};
use crate::types::{
    LAYOUT_TYPE_FLEX, LAYOUT_TYPE_GRID, LayoutInvalidationSystem, LayoutSolver, LayoutSolverStats,
    UIElement,
};
use core::ffi::{c_char, c_double, c_uint};
use core::ptr;

/// `solve_recursive` in C.
///
/// # Safety
/// `solver` is valid; `element` is NULL or a valid element whose children
/// array holds `child_count` pointers.
unsafe fn solve_recursive(
    solver: *mut LayoutSolver,
    element: *mut UIElement,
    available_width: f32,
    available_height: f32,
) {
    // SAFETY: the caller guarantees `solver` and (when non-NULL) `element`
    // are valid. Fields are accessed through the raw pointers, never held as
    // references across the calls into C, which may write the same element.
    unsafe {
        if element.is_null() || !(*element).visible {
            return;
        }

        let inv = (*solver).invalidation_system;
        if !inv.is_null() {
            c::layout_invalidation_register_element(inv, (*element).id);
        }

        (*solver).stats.total_elements_processed =
            (*solver).stats.total_elements_processed.wrapping_add(1);

        let mut layout_computed = false;
        let start_time = c::get_time_nanos();

        match (*element).layout_type {
            LAYOUT_TYPE_FLEX => {
                c::flexbox_layout(element, available_width, available_height);
                layout_computed = true;
            }
            LAYOUT_TYPE_GRID => {
                c::grid_layout(element, available_width, available_height);
                layout_computed = true;
            }
            // LAYOUT_TYPE_CONSTRAINT is not integrated yet (a TODO in C), and
            // leaves (LAYOUT_TYPE_NONE or anything else) keep the size their
            // parent's layout gave them.
            _ => {}
        }

        if layout_computed {
            (*solver).stats.total_layouts_computed =
                (*solver).stats.total_layouts_computed.wrapping_add(1);
        }

        // C reads child_count and children on every iteration; so does this.
        let mut i: u32 = 0;
        while i < (*element).child_count {
            let child = *(*element).children.add(i as usize);
            // Deliberate difference: C reads `child->layout.size` before its
            // own NULL check, so a NULL entry in the children array crashes.
            // The port skips it.
            if !child.is_null() {
                let child_width = (*child).layout.size.width;
                let child_height = (*child).layout.size.height;
                solve_recursive(solver, child, child_width, child_height);
            }
            i += 1;
        }

        // C reads solver->invalidation_system again here.
        let inv = (*solver).invalidation_system;
        if !inv.is_null() {
            c::layout_invalidation_cache_layout(
                inv,
                (*element).id,
                (*element).layout.position.x,
                (*element).layout.position.y,
                (*element).layout.size.width,
                (*element).layout.size.height,
            );
        }

        let end_time = c::get_time_nanos();
        // C: (float)(end_time - start_time) / 1000000.0f, unsigned wraparound
        // included, then a float add.
        (*solver).stats.total_time_ms += end_time.wrapping_sub(start_time) as f32 / 1_000_000.0f32;
    }
}

/// Allocates a zeroed solver with `malloc`, like C, so either side may free
/// it. Returns NULL when allocation fails.
#[unsafe(no_mangle)]
pub extern "C" fn layout_solver_create() -> *mut LayoutSolver {
    // SAFETY: plain allocation; the result is checked before use.
    let solver = unsafe { libc::malloc(size_of::<LayoutSolver>()) }.cast::<LayoutSolver>();
    if solver.is_null() {
        return ptr::null_mut();
    }
    // SAFETY: `solver` points to `size_of::<LayoutSolver>()` writable bytes;
    // all-zero is a valid LayoutSolver (NULL pointer, zero stats, false).
    unsafe { ptr::write_bytes(solver.cast::<u8>(), 0, size_of::<LayoutSolver>()) };
    solver
}

/// Frees a solver from `layout_solver_create`. NULL is ignored. The
/// invalidation system is not owned and is left alone.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn layout_solver_destroy(solver: *mut LayoutSolver) {
    if !solver.is_null() {
        // SAFETY: the caller passes a pointer from layout_solver_create
        // (malloc on both sides).
        unsafe { libc::free(solver.cast()) };
    }
}

/// Sets (or clears, with NULL) the invalidation system. NULL solver is ignored.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn layout_solver_set_invalidation_system(
    solver: *mut LayoutSolver,
    invalidation_system: *mut LayoutInvalidationSystem,
) {
    if !solver.is_null() {
        // SAFETY: non-NULL solver pointers are valid per the C contract.
        unsafe { (*solver).invalidation_system = invalidation_system };
    }
}

/// Turns the start/end log lines of every solve on or off.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn layout_solver_set_debug(solver: *mut LayoutSolver, enabled: bool) {
    if !solver.is_null() {
        // SAFETY: non-NULL solver pointers are valid per the C contract.
        unsafe { (*solver).debug_mode = enabled };
    }
}

/// Lays out the tree under `root` with the given available size. NULL solver
/// or root is ignored. Stats accumulate across calls until reset.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn layout_solver_solve(
    solver: *mut LayoutSolver,
    root: *mut UIElement,
    available_width: f32,
    available_height: f32,
) {
    if solver.is_null() || root.is_null() {
        return;
    }
    // SAFETY: both pointers are non-NULL and valid per the C contract.
    unsafe {
        if (*solver).debug_mode {
            let name: *const c_char = if (*root).name.is_null() {
                c"unnamed".as_ptr()
            } else {
                (*root).name
            };
            clog!(
                INFO,
                c"Starting layout solve for root %s (%.2fx%.2f)",
                name,
                available_width as c_double,
                available_height as c_double
            );
        }

        solve_recursive(solver, root, available_width, available_height);

        if (*solver).debug_mode {
            clog!(
                INFO,
                c"Layout solve completed. Processed %u elements.",
                (*solver).stats.total_elements_processed as c_uint
            );
        }
    }
}

/// Solves again with the root's current layout size as the available size.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn layout_solver_update(solver: *mut LayoutSolver, root: *mut UIElement) {
    if solver.is_null() || root.is_null() {
        return;
    }
    // SAFETY: both pointers are non-NULL and valid per the C contract.
    unsafe {
        let w = (*root).layout.size.width;
        let h = (*root).layout.size.height;
        layout_solver_solve(solver, root, w, h);
    }
}

/// Zeroes the stats. NULL is ignored.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn layout_solver_reset_stats(solver: *mut LayoutSolver) {
    if !solver.is_null() {
        // SAFETY: non-NULL solver pointers are valid per the C contract.
        unsafe { (*solver).stats = LayoutSolverStats::default() };
    }
}

/// Returns a copy of the stats, or all zeros for NULL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn layout_solver_get_stats(solver: *const LayoutSolver) -> LayoutSolverStats {
    if solver.is_null() {
        return LayoutSolverStats::default();
    }
    // SAFETY: non-NULL solver pointers are valid per the C contract.
    unsafe { (*solver).stats }
}
