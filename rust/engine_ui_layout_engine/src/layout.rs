//! The exported functions of `ui_layout_engine.c`, plus its private helpers.
//!
//! Memory comes from the C allocator (`malloc`/`realloc`/`free`), so objects
//! stay interchangeable with C code that frees them. Capacities and growth
//! steps match C exactly, because they are visible in the public structs.
//! Floating-point expressions keep the C evaluation order (no fused
//! multiply-add, as with `-ffp-contract=off`).

use core::ffi::{c_char, c_int, c_void};
use core::ptr;
use core::sync::atomic::{AtomicU32, Ordering};

use crate::types::*;

static NEXT_ENGINE_ID: AtomicU32 = AtomicU32::new(1);
static NEXT_ELEMENT_ID: AtomicU32 = AtomicU32::new(1);

unsafe extern "C" {
    /// C `clock()`. Declared here (the `libc` crate only has it on some
    /// targets) and left as a plain symbol reference, so profiling reads the
    /// same clock the C code does.
    fn clock() -> libc::clock_t;
}

/// C `CLOCKS_PER_SEC`.
#[cfg(windows)]
const CLOCKS_PER_SEC: f64 = 1000.0;
/// C `CLOCKS_PER_SEC`.
#[cfg(not(windows))]
const CLOCKS_PER_SEC: f64 = 1_000_000.0;

/// `get_time_ms`: `((double)clock() / CLOCKS_PER_SEC) * 1000.0`.
fn get_time_ms() -> f64 {
    // SAFETY: `clock` takes no arguments and has no preconditions.
    let c = unsafe { clock() };
    (c as f64 / CLOCKS_PER_SEC) * 1000.0
}

/// `clampf`: NaN passes through unchanged, as in C.
fn clampf(value: f32, min_val: f32, max_val: f32) -> f32 {
    if value < min_val {
        return min_val;
    }
    if value > max_val {
        return max_val;
    }
    value
}

unsafe extern "C" {
    /// C `fmaxf`, from the same C math library the C code uses.
    fn fmaxf(x: f32, y: f32) -> f32;
}

/// `fmaxf(0.0f, v)` through the C library. The call goes through an opaque
/// function pointer so LLVM cannot replace it with its own `maxnum`, whose
/// choice between `+0` and `-0` may differ from the C library's.
///
/// The arguments are passed as `(v, 0.0)`, not in source order: GCC treats
/// `fmaxf` as commutative and emits `fmaxf(v, 0.0f)` for the C source's
/// `fmaxf(0.0f, v)`. Implementations such as glibc's x86-64 `fmaxf` return
/// the second argument when both are zeros, so `v = -0.0` gives `+0` in C and
/// would give `-0` here with the source order.
fn fmax0(v: f32) -> f32 {
    let f: unsafe extern "C" fn(f32, f32) -> f32 = core::hint::black_box(fmaxf);
    // SAFETY: `fmaxf` is a pure C math function.
    unsafe { f(v, 0.0) }
}

/// `malloc(sizeof(T) * count)`, aborting where C would write through NULL.
unsafe fn alloc<T>(count: usize) -> *mut T {
    // SAFETY: plain C allocation.
    let p = unsafe { libc::malloc(size_of::<T>() * count) }.cast::<T>();
    if p.is_null() {
        std::process::abort();
    }
    p
}

/// `realloc(p, sizeof(T) * count)`, aborting like `alloc`.
unsafe fn grow<T>(p: *mut T, count: usize) -> *mut T {
    // SAFETY: `p` is NULL or came from the C allocator.
    let q = unsafe { libc::realloc(p.cast::<c_void>(), size_of::<T>() * count) }.cast::<T>();
    if q.is_null() {
        std::process::abort();
    }
    q
}

/// `strdup` through `malloc` (MSVC has no `strdup` symbol), so `free`
/// releases it as in C.
unsafe fn strdup(s: *const c_char) -> *mut c_char {
    // SAFETY: `s` is a NUL-terminated C string.
    unsafe {
        let n = libc::strlen(s) + 1;
        let p = alloc::<c_char>(n);
        ptr::copy_nonoverlapping(s, p, n);
        p
    }
}

/// Child `i` of `e`.
///
/// # Safety
/// `e` is valid and `i < child_count`.
unsafe fn child(e: *const UILayoutElement, i: u32) -> *mut UILayoutElement {
    // SAFETY: per the contract above.
    unsafe { *(*e).children.add(i as usize) }
}

/* ------------------------------------------------------ engine management */

/// `ui_layout_engine_create`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_layout_engine_create(
    viewport_width: f32,
    viewport_height: f32,
) -> *mut UILayoutEngine {
    // SAFETY: plain C allocation, zeroed like the C `memset`.
    unsafe {
        let engine = libc::malloc(size_of::<UILayoutEngine>()).cast::<UILayoutEngine>();
        if engine.is_null() {
            return ptr::null_mut();
        }
        ptr::write_bytes(engine.cast::<u8>(), 0, size_of::<UILayoutEngine>());
        let e = &mut *engine;
        e.id = NEXT_ENGINE_ID.fetch_add(1, Ordering::Relaxed);
        e.initialized = true;
        e.viewport_width = viewport_width;
        e.viewport_height = viewport_height;
        e.viewport_dpi_scale = 1.0;
        e.breakpoint_capacity = 8;
        // C does not check this allocation; a NULL array stays NULL.
        e.breakpoints = libc::malloc(size_of::<UIBreakpoint>() * e.breakpoint_capacity as usize)
            .cast::<UIBreakpoint>();
        e.breakpoint_count = 0;
        e.enable_caching = true;
        e.enable_profiling = false;
        e.enable_debug = false;
        engine
    }
}

/// `ui_layout_engine_destroy`: destroys the root tree, if any, too.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_layout_engine_destroy(engine: *mut UILayoutEngine) {
    if engine.is_null() {
        return;
    }
    // SAFETY: `engine` is a live engine from the C allocator.
    unsafe {
        if !(*engine).root.is_null() {
            ui_layout_element_destroy((*engine).root);
        }
        if !(*engine).breakpoints.is_null() {
            libc::free((*engine).breakpoints.cast::<c_void>());
        }
        libc::free(engine.cast::<c_void>());
    }
}

/// `ui_layout_engine_set_viewport`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_layout_engine_set_viewport(
    engine: *mut UILayoutEngine,
    width: f32,
    height: f32,
) {
    if engine.is_null() {
        return;
    }
    // SAFETY: `engine` is a live engine.
    unsafe {
        if (*engine).viewport_width != width || (*engine).viewport_height != height {
            (*engine).viewport_width = width;
            (*engine).viewport_height = height;
            ui_layout_engine_update_breakpoint(engine);
            if !(*engine).root.is_null() {
                ui_layout_invalidate((*engine).root);
            }
            if (*engine).enable_debug {
                libc::printf(
                    c"[UILayoutEngine] Viewport changed to %.0fx%.0f\n".as_ptr(),
                    f64::from(width),
                    f64::from(height),
                );
            }
        }
    }
}

/// `ui_layout_engine_set_dpi_scale`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_layout_engine_set_dpi_scale(engine: *mut UILayoutEngine, scale: f32) {
    if engine.is_null() {
        return;
    }
    // SAFETY: `engine` is a live engine.
    unsafe {
        (*engine).viewport_dpi_scale = scale;
        if !(*engine).root.is_null() {
            ui_layout_invalidate((*engine).root);
        }
    }
}

/* ----------------------------------------------------- element management */

/// `ui_layout_element_create`: NULL names become `"UIElement"`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_layout_element_create(name: *const c_char) -> *mut UILayoutElement {
    // SAFETY: plain C allocation, zeroed like the C `memset`; `name` is NULL
    // or a C string.
    unsafe {
        let element = libc::malloc(size_of::<UILayoutElement>()).cast::<UILayoutElement>();
        if element.is_null() {
            return ptr::null_mut();
        }
        ptr::write_bytes(element.cast::<u8>(), 0, size_of::<UILayoutElement>());
        let e = &mut *element;
        e.id = NEXT_ELEMENT_ID.fetch_add(1, Ordering::Relaxed);
        e.name = if name.is_null() {
            strdup(c"UIElement".as_ptr())
        } else {
            strdup(name)
        };
        e.box_sizing = BOX_SIZING_CONTENT_BOX;
        e.min_width = 0.0;
        e.max_width = f32::INFINITY;
        e.min_height = 0.0;
        e.max_height = f32::INFINITY;
        e.preferred_width = -1.0;
        e.preferred_height = -1.0;
        e.anchor_preset = ANCHOR_TOP_LEFT;
        e.anchor = ui_get_anchor_preset_config(ANCHOR_TOP_LEFT);
        e.dock = DOCK_NONE;
        e.is_dirty = true;
        e.needs_measure = true;
        e.needs_arrange = true;
        e.child_capacity = 4;
        e.children = alloc::<*mut UILayoutElement>(e.child_capacity as usize);
        e.child_count = 0;
        element
    }
}

/// `ui_layout_element_destroy`: destroys the subtree.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_layout_element_destroy(element: *mut UILayoutElement) {
    if element.is_null() {
        return;
    }
    // SAFETY: `element` is a live element whose children are live.
    unsafe {
        for i in 0..(*element).child_count {
            ui_layout_element_destroy(child(element, i));
        }
        if !(*element).children.is_null() {
            libc::free((*element).children.cast::<c_void>());
        }
        if !(*element).name.is_null() {
            libc::free((*element).name.cast::<c_void>());
        }
        libc::free(element.cast::<c_void>());
    }
}

/// `ui_layout_element_add_child`: doubles the capacity when full. Like C,
/// the child is not detached from a previous parent.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_layout_element_add_child(
    parent: *mut UILayoutElement,
    child: *mut UILayoutElement,
) {
    if parent.is_null() || child.is_null() {
        return;
    }
    // SAFETY: both are live elements (possibly the same one, so only raw
    // pointer accesses are used).
    unsafe {
        if (*parent).child_count >= (*parent).child_capacity {
            (*parent).child_capacity = (*parent).child_capacity.wrapping_mul(2);
            (*parent).children = grow((*parent).children, (*parent).child_capacity as usize);
        }
        (*child).parent = parent;
        *(*parent).children.add((*parent).child_count as usize) = child;
        (*parent).child_count += 1;
        ui_layout_invalidate(parent);
    }
}

/// `ui_layout_element_remove_child`: removes the first occurrence.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_layout_element_remove_child(
    parent: *mut UILayoutElement,
    child_el: *mut UILayoutElement,
) {
    if parent.is_null() || child_el.is_null() {
        return;
    }
    // SAFETY: both are live elements (possibly the same one, so only raw
    // pointer accesses are used).
    unsafe {
        for i in 0..(*parent).child_count {
            if child(parent, i) == child_el {
                (*child_el).parent = ptr::null_mut();
                for j in i..(*parent).child_count - 1 {
                    let c = (*parent).children;
                    *c.add(j as usize) = *c.add(j as usize + 1);
                }
                (*parent).child_count -= 1;
                ui_layout_invalidate(parent);
                break;
            }
        }
    }
}

/* ------------------------------------------------------------ measure pass */

/// `ui_layout_measure`: bottom-up measure with a per-frame cache.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_layout_measure(
    engine: *mut UILayoutEngine,
    element: *mut UILayoutElement,
    available_width: f32,
    available_height: f32,
) {
    if engine.is_null() || element.is_null() {
        return;
    }
    // SAFETY: `engine` and the element tree are live; accesses go through
    // the raw pointers so the recursion never holds overlapping borrows.
    unsafe {
        let start_time = if (*engine).enable_profiling {
            get_time_ms()
        } else {
            0.0
        };

        if (*engine).enable_caching
            && !(*element).needs_measure
            && (*element).measure_result.is_cached
            && (*element).measure_result.cache_frame == (*engine).current_frame
        {
            (*engine).measure_cache_hits = (*engine).measure_cache_hits.wrapping_add(1);
            return;
        }
        (*engine).measure_cache_misses = (*engine).measure_cache_misses.wrapping_add(1);

        let available_width = available_width * (*engine).viewport_dpi_scale;
        let available_height = available_height * (*engine).viewport_dpi_scale;

        let available_content_width = fmax0(available_width - ui_get_horizontal_spacing(element));
        let available_content_height = fmax0(available_height - ui_get_vertical_spacing(element));

        for i in 0..(*element).child_count {
            ui_layout_measure(
                engine,
                child(element, i),
                available_content_width,
                available_content_height,
            );
        }

        (*element).measure_result = ui_element_compute_desired_size(
            element,
            available_content_width,
            available_content_height,
        );
        (*element).measure_result.is_cached = true;
        (*element).measure_result.cache_frame = (*engine).current_frame;
        (*element).needs_measure = false;

        if (*engine).enable_profiling {
            let end_time = get_time_ms();
            (*engine).total_measure_time_ms += (end_time - start_time) as f32;
        }
        (*engine).total_measure_passes = (*engine).total_measure_passes.wrapping_add(1);

        if (*engine).enable_debug {
            libc::printf(
                c"[Measure] %s: %.2fx%.2f (available: %.2fx%.2f)\n".as_ptr(),
                (*element).name,
                f64::from((*element).measure_result.desired_width),
                f64::from((*element).measure_result.desired_height),
                f64::from(available_width),
                f64::from(available_height),
            );
        }
    }
}

/// `ui_element_compute_desired_size`: preferred size, or the children's
/// widest margin box and stacked heights, plus padding and border for
/// content-box, clamped to min/max.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_element_compute_desired_size(
    element: *mut UILayoutElement,
    _available_width: f32,
    _available_height: f32,
) -> UILayoutMeasureResult {
    let mut result = UILayoutMeasureResult::default();
    if element.is_null() {
        return result;
    }
    // SAFETY: `element` and its children are live.
    unsafe {
        let e = &*element;
        let mut content_width = if e.preferred_width >= 0.0 {
            e.preferred_width
        } else {
            0.0
        };
        let mut content_height = if e.preferred_height >= 0.0 {
            e.preferred_height
        } else {
            0.0
        };

        if e.preferred_width < 0.0 || e.preferred_height < 0.0 {
            let mut max_child_width = 0.0f32;
            let mut total_child_height = 0.0f32;
            for i in 0..e.child_count {
                let c = &*child(element, i);
                let mut child_width = c.measure_result.desired_width;
                let mut child_height = c.measure_result.desired_height;
                child_width += c.margin.left + c.margin.right;
                child_height += c.margin.top + c.margin.bottom;
                if child_width > max_child_width {
                    max_child_width = child_width;
                }
                total_child_height += child_height;
            }
            if e.preferred_width < 0.0 {
                content_width = max_child_width;
            }
            if e.preferred_height < 0.0 {
                content_height = total_child_height;
            }
        }

        let mut size = ui_apply_box_sizing(element, content_width, content_height);
        if e.box_sizing == BOX_SIZING_CONTENT_BOX {
            size.width += e.padding.left + e.padding.right;
            size.width += e.border.left + e.border.right;
            size.height += e.padding.top + e.padding.bottom;
            size.height += e.border.top + e.border.bottom;
        }
        let size = ui_clamp_size(element, size);

        result.desired_width = size.width;
        result.desired_height = size.height;
        result.baseline_offset = 0.0;
    }
    result
}

/* ------------------------------------------------------------ arrange pass */

/// `ui_layout_arrange`: stores the final and content rects, then arranges
/// the children.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_layout_arrange(
    engine: *mut UILayoutEngine,
    element: *mut UILayoutElement,
    final_rect: UIRect,
) {
    if engine.is_null() || element.is_null() {
        return;
    }
    // SAFETY: `engine` and the element tree are live.
    unsafe {
        let start_time = if (*engine).enable_profiling {
            get_time_ms()
        } else {
            0.0
        };

        (*element).arrange_result.final_rect = final_rect;

        let e = &*element;
        let mut content_rect = final_rect;
        content_rect.x += e.margin.left;
        content_rect.y += e.margin.top;
        content_rect.width -= e.margin.left + e.margin.right;
        content_rect.height -= e.margin.top + e.margin.bottom;

        content_rect.x += e.border.left;
        content_rect.y += e.border.top;
        content_rect.width -= e.border.left + e.border.right;
        content_rect.height -= e.border.top + e.border.bottom;

        content_rect.x += e.padding.left;
        content_rect.y += e.padding.top;
        content_rect.width -= e.padding.left + e.padding.right;
        content_rect.height -= e.padding.top + e.padding.bottom;

        content_rect.width = fmax0(content_rect.width);
        content_rect.height = fmax0(content_rect.height);

        (*element).arrange_result.content_rect = content_rect;
        (*element).arrange_result.is_visible =
            content_rect.width > 0.0 && content_rect.height > 0.0;
        (*element).needs_arrange = false;

        ui_element_arrange_children(element, content_rect);

        if (*engine).enable_profiling {
            let end_time = get_time_ms();
            (*engine).total_arrange_time_ms += (end_time - start_time) as f32;
        }
        (*engine).total_arrange_passes = (*engine).total_arrange_passes.wrapping_add(1);

        if (*engine).enable_debug {
            libc::printf(
                c"[Arrange] %s: (%.2f, %.2f) %.2fx%.2f\n".as_ptr(),
                (*element).name,
                f64::from(final_rect.x),
                f64::from(final_rect.y),
                f64::from(final_rect.width),
                f64::from(final_rect.height),
            );
        }
    }
}

/// `ui_element_arrange_children`: a vertical stack, with dock and anchor
/// layouts. Children are only arranged recursively when `element` has a
/// grandparent, through a zeroed throwaway engine, as in C.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_element_arrange_children(
    element: *mut UILayoutElement,
    content_rect: UIRect,
) {
    // SAFETY: `element` is NULL or live, with live children.
    unsafe {
        if element.is_null() || (*element).child_count == 0 {
            return;
        }
        let mut current_y = content_rect.y;
        for i in 0..(*element).child_count {
            let c = child(element, i);
            let mut child_rect;
            if (*c).dock != DOCK_NONE {
                child_rect = ui_element_apply_dock_layout(c, content_rect);
            } else {
                child_rect = ui_element_apply_anchor_layout(c, content_rect);
                if (*c).anchor_preset == ANCHOR_TOP_LEFT {
                    child_rect.x = content_rect.x;
                    child_rect.y = current_y;
                    child_rect.width = (*c).measure_result.desired_width;
                    child_rect.height = (*c).measure_result.desired_height;
                }
            }

            let parent = (*element).parent;
            if !parent.is_null() && !(*parent).parent.is_null() {
                let mut dummy_engine: UILayoutEngine = core::mem::zeroed();
                dummy_engine.enable_profiling = false;
                dummy_engine.enable_debug = false;
                ui_layout_arrange(&mut dummy_engine, c, child_rect);
            }

            current_y += child_rect.height + (*c).margin.top + (*c).margin.bottom;
        }
    }
}

/// `ui_layout_invalidate`: marks the subtree for measure and arrange.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_layout_invalidate(element: *mut UILayoutElement) {
    if element.is_null() {
        return;
    }
    // SAFETY: `element` and its children are live.
    unsafe {
        (*element).is_dirty = true;
        (*element).needs_measure = true;
        (*element).needs_arrange = true;
        (*element).measure_result.is_cached = false;
        for i in 0..(*element).child_count {
            ui_layout_invalidate(child(element, i));
        }
    }
}

/* --------------------------------------------------------------- box model */

/// `ui_calculate_content_size`: outer size minus padding and border, not
/// below 0.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_calculate_content_size(
    element: *const UILayoutElement,
    outer_size: UISize,
) -> UISize {
    if element.is_null() {
        return UISize::default();
    }
    // SAFETY: `element` is live.
    let e = unsafe { &*element };
    let mut content = outer_size;
    content.width -= e.padding.left + e.padding.right;
    content.width -= e.border.left + e.border.right;
    content.height -= e.padding.top + e.padding.bottom;
    content.height -= e.border.top + e.border.bottom;
    content.width = fmax0(content.width);
    content.height = fmax0(content.height);
    content
}

/// `ui_calculate_border_box_size`: content size plus padding and border.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_calculate_border_box_size(
    element: *const UILayoutElement,
    content_size: UISize,
) -> UISize {
    if element.is_null() {
        return content_size;
    }
    // SAFETY: `element` is live.
    let e = unsafe { &*element };
    let mut b = content_size;
    b.width += e.padding.left + e.padding.right;
    b.width += e.border.left + e.border.right;
    b.height += e.padding.top + e.padding.bottom;
    b.height += e.border.top + e.border.bottom;
    b
}

/// `ui_get_horizontal_spacing`: margin + padding + border, left to right.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_get_horizontal_spacing(element: *const UILayoutElement) -> f32 {
    if element.is_null() {
        return 0.0;
    }
    // SAFETY: `element` is live.
    let e = unsafe { &*element };
    e.margin.left
        + e.margin.right
        + e.padding.left
        + e.padding.right
        + e.border.left
        + e.border.right
}

/// `ui_get_vertical_spacing`: margin + padding + border, top to bottom.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_get_vertical_spacing(element: *const UILayoutElement) -> f32 {
    if element.is_null() {
        return 0.0;
    }
    // SAFETY: `element` is live.
    let e = unsafe { &*element };
    e.margin.top
        + e.margin.bottom
        + e.padding.top
        + e.padding.bottom
        + e.border.top
        + e.border.bottom
}

/// `ui_apply_box_sizing`: the identity in both modes, as in C.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_apply_box_sizing(
    _element: *const UILayoutElement,
    width: f32,
    height: f32,
) -> UISize {
    UISize { width, height }
}

/* --------------------------------------------------------- anchor and dock */

/// `ui_element_set_anchor_preset`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_element_set_anchor_preset(
    element: *mut UILayoutElement,
    preset: AnchorPreset,
) {
    if element.is_null() {
        return;
    }
    // SAFETY: `element` is live.
    unsafe {
        (*element).anchor_preset = preset;
        (*element).anchor = ui_get_anchor_preset_config(preset);
        ui_layout_invalidate(element);
    }
}

/// `ui_element_set_anchor`: also switches the preset to custom.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_element_set_anchor(element: *mut UILayoutElement, anchor: UIAnchor) {
    if element.is_null() {
        return;
    }
    // SAFETY: `element` is live.
    unsafe {
        (*element).anchor = anchor;
        (*element).anchor_preset = ANCHOR_CUSTOM;
        ui_layout_invalidate(element);
    }
}

/// `ui_get_anchor_preset_config`: custom and out-of-range presets give an
/// all-zero anchor.
#[unsafe(no_mangle)]
pub extern "C" fn ui_get_anchor_preset_config(preset: AnchorPreset) -> UIAnchor {
    let (min_x, max_x, min_y, max_y) = match preset {
        ANCHOR_TOP_LEFT => (0.0, 0.0, 0.0, 0.0),
        ANCHOR_TOP_CENTER => (0.5, 0.5, 0.0, 0.0),
        ANCHOR_TOP_RIGHT => (1.0, 1.0, 0.0, 0.0),
        ANCHOR_MIDDLE_LEFT => (0.0, 0.0, 0.5, 0.5),
        ANCHOR_MIDDLE_CENTER => (0.5, 0.5, 0.5, 0.5),
        ANCHOR_MIDDLE_RIGHT => (1.0, 1.0, 0.5, 0.5),
        ANCHOR_BOTTOM_LEFT => (0.0, 0.0, 1.0, 1.0),
        ANCHOR_BOTTOM_CENTER => (0.5, 0.5, 1.0, 1.0),
        ANCHOR_BOTTOM_RIGHT => (1.0, 1.0, 1.0, 1.0),
        ANCHOR_STRETCH_HORIZONTAL => (0.0, 1.0, 0.5, 0.5),
        ANCHOR_STRETCH_VERTICAL => (0.5, 0.5, 0.0, 1.0),
        ANCHOR_STRETCH_BOTH => (0.0, 1.0, 0.0, 1.0),
        _ => (0.0, 0.0, 0.0, 0.0),
    };
    UIAnchor {
        min_x,
        max_x,
        min_y,
        max_y,
        offset_x: 0.0,
        offset_y: 0.0,
    }
}

/// `ui_element_apply_anchor_layout`: fixed size at an anchor point, or
/// stretched between the anchors (inset by the offset on both sides).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_element_apply_anchor_layout(
    element: *const UILayoutElement,
    parent_rect: UIRect,
) -> UIRect {
    if element.is_null() {
        return UIRect::default();
    }
    // SAFETY: `element` is live.
    let e = unsafe { &*element };
    let mut rect = UIRect::default();
    let a = e.anchor;

    let anchor_min_x = parent_rect.x + parent_rect.width * a.min_x;
    let anchor_max_x = parent_rect.x + parent_rect.width * a.max_x;
    let anchor_min_y = parent_rect.y + parent_rect.height * a.min_y;
    let anchor_max_y = parent_rect.y + parent_rect.height * a.max_y;

    if a.min_x == a.max_x {
        rect.width = e.measure_result.desired_width;
        rect.x = anchor_min_x + a.offset_x - rect.width * a.min_x;
    } else {
        rect.x = anchor_min_x + a.offset_x;
        rect.width = (anchor_max_x - anchor_min_x) - a.offset_x * 2.0;
    }

    if a.min_y == a.max_y {
        rect.height = e.measure_result.desired_height;
        rect.y = anchor_min_y + a.offset_y - rect.height * a.min_y;
    } else {
        rect.y = anchor_min_y + a.offset_y;
        rect.height = (anchor_max_y - anchor_min_y) - a.offset_y * 2.0;
    }
    rect
}

/// `ui_element_set_dock`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_element_set_dock(element: *mut UILayoutElement, dock: DockMode) {
    if element.is_null() {
        return;
    }
    // SAFETY: `element` is live.
    unsafe {
        (*element).dock = dock;
        ui_layout_invalidate(element);
    }
}

/// `ui_element_apply_dock_layout`: out-of-range modes return the parent
/// rect, like `DOCK_FILL`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_element_apply_dock_layout(
    element: *const UILayoutElement,
    parent_rect: UIRect,
) -> UIRect {
    if element.is_null() {
        return UIRect::default();
    }
    // SAFETY: `element` is live.
    let e = unsafe { &*element };
    let mut rect = parent_rect;
    let desired_width = e.measure_result.desired_width;
    let desired_height = e.measure_result.desired_height;
    match e.dock {
        DOCK_TOP => rect.height = desired_height,
        DOCK_BOTTOM => {
            rect.y = parent_rect.y + parent_rect.height - desired_height;
            rect.height = desired_height;
        }
        DOCK_LEFT => rect.width = desired_width,
        DOCK_RIGHT => {
            rect.x = parent_rect.x + parent_rect.width - desired_width;
            rect.width = desired_width;
        }
        DOCK_NONE => {
            rect.width = desired_width;
            rect.height = desired_height;
        }
        _ => {}
    }
    rect
}

/* -------------------------------------------------------------- responsive */

/// `ui_layout_engine_add_breakpoint`: doubles the capacity when full, then
/// re-evaluates the active breakpoint.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_layout_engine_add_breakpoint(
    engine: *mut UILayoutEngine,
    breakpoint: UIBreakpoint,
) {
    if engine.is_null() {
        return;
    }
    // SAFETY: `engine` is live and its array holds `breakpoint_capacity`.
    unsafe {
        let e = &mut *engine;
        if e.breakpoint_count >= e.breakpoint_capacity {
            e.breakpoint_capacity = e.breakpoint_capacity.wrapping_mul(2);
            e.breakpoints = grow(e.breakpoints, e.breakpoint_capacity as usize);
        }
        *e.breakpoints.add(e.breakpoint_count as usize) = breakpoint;
        e.breakpoint_count += 1;
        ui_layout_engine_update_breakpoint(engine);
    }
}

/// `ui_layout_engine_get_active_breakpoint`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_layout_engine_get_active_breakpoint(
    engine: *const UILayoutEngine,
) -> *mut UIBreakpoint {
    // SAFETY: `engine` is NULL or live.
    unsafe {
        if engine.is_null() || (*engine).breakpoint_count == 0 {
            return ptr::null_mut();
        }
        if (*engine).active_breakpoint_index < (*engine).breakpoint_count {
            return (*engine)
                .breakpoints
                .add((*engine).active_breakpoint_index as usize);
        }
    }
    ptr::null_mut()
}

/// `ui_layout_engine_update_breakpoint`: the first breakpoint whose range
/// holds the viewport width becomes active; none matching keeps the old one.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_layout_engine_update_breakpoint(engine: *mut UILayoutEngine) {
    // SAFETY: `engine` is NULL or live.
    unsafe {
        if engine.is_null() || (*engine).breakpoint_count == 0 {
            return;
        }
        let width = (*engine).viewport_width;
        let old_index = (*engine).active_breakpoint_index;
        for i in 0..(*engine).breakpoint_count {
            let bp = &*(*engine).breakpoints.add(i as usize);
            if width >= bp.min_width && width <= bp.max_width {
                (*engine).active_breakpoint_index = i;
                break;
            }
        }
        if old_index != (*engine).active_breakpoint_index && !(*engine).root.is_null() {
            ui_layout_invalidate((*engine).root);
            if (*engine).enable_debug {
                let bp = (*engine)
                    .breakpoints
                    .add((*engine).active_breakpoint_index as usize);
                libc::printf(
                    c"[UILayoutEngine] Breakpoint changed to: %s (scale: %.2f)\n".as_ptr(),
                    (*bp).name.as_ptr(),
                    f64::from((*bp).scale_factor),
                );
            }
        }
    }
}

/* --------------------------------------------------------------- utilities */

/// `ui_clamp_size`: clamps to the element's min/max.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_clamp_size(element: *const UILayoutElement, size: UISize) -> UISize {
    if element.is_null() {
        return size;
    }
    // SAFETY: `element` is live.
    let e = unsafe { &*element };
    UISize {
        width: clampf(size.width, e.min_width, e.max_width),
        height: clampf(size.height, e.min_height, e.max_height),
    }
}

/// `ui_element_needs_layout`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_element_needs_layout(element: *const UILayoutElement) -> bool {
    if element.is_null() {
        return false;
    }
    // SAFETY: `element` is live.
    let e = unsafe { &*element };
    e.is_dirty || e.needs_measure || e.needs_arrange
}

/// `clear_cache_recursive`.
unsafe fn clear_cache_recursive(element: *mut UILayoutElement) {
    if element.is_null() {
        return;
    }
    // SAFETY: `element` and its children are live.
    unsafe {
        (*element).measure_result.is_cached = false;
        (*element).needs_measure = true;
        for i in 0..(*element).child_count {
            clear_cache_recursive(child(element, i));
        }
    }
}

/// `ui_layout_clear_measure_cache`: clears the stored root's subtree.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_layout_clear_measure_cache(engine: *mut UILayoutEngine) {
    // SAFETY: `engine` is NULL or live.
    unsafe {
        if engine.is_null() || (*engine).root.is_null() {
            return;
        }
        clear_cache_recursive((*engine).root);
    }
}

/* ------------------------------------------------ performance and debugging */

/// `ui_layout_engine_set_caching`: disabling also clears the cache.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_layout_engine_set_caching(engine: *mut UILayoutEngine, enable: bool) {
    if engine.is_null() {
        return;
    }
    // SAFETY: `engine` is live.
    unsafe {
        (*engine).enable_caching = enable;
        if !enable {
            ui_layout_clear_measure_cache(engine);
        }
    }
}

/// `ui_layout_engine_set_profiling`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_layout_engine_set_profiling(engine: *mut UILayoutEngine, enable: bool) {
    if engine.is_null() {
        return;
    }
    // SAFETY: `engine` is live.
    unsafe { (*engine).enable_profiling = enable };
}

/// `ui_layout_engine_set_debug`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_layout_engine_set_debug(engine: *mut UILayoutEngine, enable: bool) {
    if engine.is_null() {
        return;
    }
    // SAFETY: `engine` is live.
    unsafe { (*engine).enable_debug = enable };
}

/// `ui_layout_engine_get_stats`: every output pointer may be NULL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_layout_engine_get_stats(
    engine: *const UILayoutEngine,
    out_measure_passes: *mut u32,
    out_arrange_passes: *mut u32,
    out_avg_measure_time_ms: *mut f32,
    out_avg_arrange_time_ms: *mut f32,
    out_cache_hits: *mut u32,
    out_cache_misses: *mut u32,
) {
    if engine.is_null() {
        return;
    }
    // SAFETY: `engine` is live; each output is NULL or writable.
    unsafe {
        let e = &*engine;
        if !out_measure_passes.is_null() {
            *out_measure_passes = e.total_measure_passes;
        }
        if !out_arrange_passes.is_null() {
            *out_arrange_passes = e.total_arrange_passes;
        }
        if !out_avg_measure_time_ms.is_null() {
            *out_avg_measure_time_ms = if e.total_measure_passes > 0 {
                e.total_measure_time_ms / e.total_measure_passes as f32
            } else {
                0.0
            };
        }
        if !out_avg_arrange_time_ms.is_null() {
            *out_avg_arrange_time_ms = if e.total_arrange_passes > 0 {
                e.total_arrange_time_ms / e.total_arrange_passes as f32
            } else {
                0.0
            };
        }
        if !out_cache_hits.is_null() {
            *out_cache_hits = e.measure_cache_hits;
        }
        if !out_cache_misses.is_null() {
            *out_cache_misses = e.measure_cache_misses;
        }
    }
}

/// `ui_layout_print_tree`: prints through C `printf`, two spaces per level.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_layout_print_tree(element: *const UILayoutElement, depth: c_int) {
    if element.is_null() {
        return;
    }
    // SAFETY: `element` and its children are live.
    unsafe {
        let e = &*element;
        for _ in 0..depth {
            libc::printf(c"  ".as_ptr());
        }
        libc::printf(
            c"%s: (%.2f, %.2f) %.2fx%.2f [desired: %.2fx%.2f]\n".as_ptr(),
            e.name,
            f64::from(e.arrange_result.final_rect.x),
            f64::from(e.arrange_result.final_rect.y),
            f64::from(e.arrange_result.final_rect.width),
            f64::from(e.arrange_result.final_rect.height),
            f64::from(e.measure_result.desired_width),
            f64::from(e.measure_result.desired_height),
        );
        for i in 0..e.child_count {
            ui_layout_print_tree(child(element, i), depth.wrapping_add(1));
        }
    }
}

/// `ui_layout_print_element`: prints through C `printf`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_layout_print_element(element: *const UILayoutElement) {
    if element.is_null() {
        return;
    }
    // SAFETY: `element` is live.
    unsafe {
        let e = &*element;
        libc::printf(c"=== Element: %s (ID: %u) ===\n".as_ptr(), e.name, e.id);
        let sizing = if e.box_sizing == BOX_SIZING_BORDER_BOX {
            c"border-box"
        } else {
            c"content-box"
        };
        libc::printf(c"Box Sizing: %s\n".as_ptr(), sizing.as_ptr());
        libc::printf(
            c"Anchor: %d, Dock: %d\n".as_ptr(),
            e.anchor_preset as c_int,
            e.dock as c_int,
        );
        libc::printf(
            c"Margin: %.2f %.2f %.2f %.2f\n".as_ptr(),
            f64::from(e.margin.top),
            f64::from(e.margin.right),
            f64::from(e.margin.bottom),
            f64::from(e.margin.left),
        );
        libc::printf(
            c"Padding: %.2f %.2f %.2f %.2f\n".as_ptr(),
            f64::from(e.padding.top),
            f64::from(e.padding.right),
            f64::from(e.padding.bottom),
            f64::from(e.padding.left),
        );
        libc::printf(
            c"Border: %.2f %.2f %.2f %.2f\n".as_ptr(),
            f64::from(e.border.top),
            f64::from(e.border.right),
            f64::from(e.border.bottom),
            f64::from(e.border.left),
        );
        libc::printf(
            c"Desired Size: %.2fx%.2f\n".as_ptr(),
            f64::from(e.measure_result.desired_width),
            f64::from(e.measure_result.desired_height),
        );
        libc::printf(
            c"Final Rect: (%.2f, %.2f) %.2fx%.2f\n".as_ptr(),
            f64::from(e.arrange_result.final_rect.x),
            f64::from(e.arrange_result.final_rect.y),
            f64::from(e.arrange_result.final_rect.width),
            f64::from(e.arrange_result.final_rect.height),
        );
        libc::printf(c"Children: %u\n".as_ptr(), e.child_count);
        let needs = if ui_element_needs_layout(element) {
            c"yes"
        } else {
            c"no"
        };
        libc::printf(c"Needs Layout: %s\n".as_ptr(), needs.as_ptr());
    }
}
