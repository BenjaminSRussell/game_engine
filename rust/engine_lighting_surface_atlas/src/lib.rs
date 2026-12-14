//! The Lumen surface atlas from
//! `src/engine/lighting/lumen/surface_cache/surface_atlas.c`, ported to Rust.
//! Every export keeps its C name and ABI (`surface_atlas.h`).
//!
//! The atlas is a square of `size` x `size` texels that hands out rectangles
//! with a shelf (row) packer: rectangles fill the current row left to right;
//! one that does not fit the rest of the row opens a new row below the
//! tallest rectangle of the current one. Nothing is ever freed short of
//! shutdown. The atlas owns placement; the lightmap packer is only started
//! and stopped alongside it.
//!
//! Behaviour matches C exactly, quirks included:
//! - `surface_atlas_init` on an initialised atlas returns 0 and changes
//!   nothing (no packer call, no log, the size is kept).
//! - `surface_atlas_init` ignores the packer's result and always returns 0;
//!   it logs `"Surface Atlas Initialized: %dx%d"` with the size printed
//!   through `%d` (so sizes past `INT_MAX` print negative, as in C).
//! - When a rectangle does not fit the rest of the row, the "new row" checks
//!   run even if a narrower rectangle could still fit; a failed allocation
//!   changes no state.
//! - `surface_atlas_allocate` accepts NULL output pointers and still
//!   reserves the space.
//!
//! The C file keeps its state in statics. Like C, the atlas is not
//! thread-safe: callers must not use it from two threads at once.

#![allow(
    clippy::missing_safety_doc,
    reason = "every export mirrors a C function; the C header is the contract"
)]

mod c;
#[cfg(test)]
mod tests;

use core::cell::UnsafeCell;
use core::ffi::{c_int, c_void};
use core::ptr;

/// `surface_atlas_ctx_t` from `surface_atlas.h`. The texture pointers are
/// never set by the C code; they are kept for layout fidelity.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct SurfaceAtlasCtx {
    /// Atlas width in texels.
    pub width: u32,
    /// Atlas height in texels.
    pub height: u32,
    /// Albedo atlas texture (unused).
    pub albedo_atlas: *mut c_void,
    /// Emission atlas texture (unused).
    pub emission_atlas: *mut c_void,
    /// Depth atlas texture (unused).
    pub depth_atlas: *mut c_void,
    /// Whether `surface_atlas_init` has run.
    pub initialized: bool,
}

/// `lumen_surface_atlas_region_t` from `surface_atlas.h` (declared there,
/// not used by `surface_atlas.c`).
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SurfaceAtlasRegion {
    /// Left edge in texels.
    pub x: u32,
    /// Top edge in texels.
    pub y: u32,
    /// Width in texels.
    pub width: u32,
    /// Height in texels.
    pub height: u32,
    /// UV scale, x.
    pub uv_scale_x: f32,
    /// UV scale, y.
    pub uv_scale_y: f32,
    /// UV bias, x.
    pub uv_bias_x: f32,
    /// UV bias, y.
    pub uv_bias_y: f32,
}

/// The C file statics `g_atlas`, `g_cursor_x`, `g_cursor_y`, `g_row_h`.
struct State {
    atlas: SurfaceAtlasCtx,
    cursor_x: u32,
    cursor_y: u32,
    row_h: u32,
}

impl State {
    /// `surface_atlas_reset_cursor`.
    fn reset_cursor(&mut self) {
        self.cursor_x = 0;
        self.cursor_y = 0;
        self.row_h = 0;
    }
}

/// A static the C code mutates freely. Like C, nothing serialises access;
/// see the crate documentation.
struct Global<T>(UnsafeCell<T>);

// SAFETY: the C API is single-threaded by contract; this only lets the static
// exist. Every access goes through the exports, which callers must not run
// concurrently (as in C).
unsafe impl<T> Sync for Global<T> {}

static STATE: Global<State> = Global(UnsafeCell::new(State {
    atlas: SurfaceAtlasCtx {
        width: 0,
        height: 0,
        albedo_atlas: ptr::null_mut(),
        emission_atlas: ptr::null_mut(),
        depth_atlas: ptr::null_mut(),
        initialized: false,
    },
    cursor_x: 0,
    cursor_y: 0,
    row_h: 0,
}));

/// The atlas state.
///
/// # Safety
/// No other reference to the state may be live; see [`Global`].
unsafe fn state() -> &'static mut State {
    // SAFETY: the caller guarantees exclusive access.
    unsafe { &mut *STATE.0.get() }
}

/// `surface_atlas_init`: sets the atlas to `size` x `size`, resets the
/// shelf cursor and starts the lightmap packer. Returns 0 (also when already
/// initialised, which changes nothing).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn surface_atlas_init(size: u32) -> c_int {
    // SAFETY: single-threaded by contract; the reference ends before any
    // outside call can re-enter.
    let s = unsafe { state() };
    if s.atlas.initialized {
        return 0;
    }

    s.atlas.width = size;
    s.atlas.height = size;
    s.reset_cursor();

    // SAFETY: plain C call; packer init takes no size, the atlas owns
    // placement. C ignores the result.
    unsafe { c::lighting_lightmap_packer_init() };

    // SAFETY: the packer does not touch the atlas state.
    let s = unsafe { state() };
    s.atlas.initialized = true;
    // SAFETY: NUL-terminated strings; `%d` takes the C `uint32_t` passed
    // through varargs, as in C.
    unsafe {
        c::unified_logger_log(
            c::INFO,
            c::LOG_CAT_GENERAL,
            concat!(file!(), "\0").as_ptr().cast(),
            line!() as c_int,
            c"surface_atlas_init".as_ptr(),
            c"Surface Atlas Initialized: %dx%d".as_ptr(),
            size,
            size,
        );
    }
    0
}

/// `surface_atlas_shutdown`: stops the lightmap packer and clears the atlas.
/// Does nothing when not initialised.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn surface_atlas_shutdown() {
    // SAFETY: single-threaded by contract.
    if !unsafe { state() }.atlas.initialized {
        return;
    }

    // SAFETY: plain C call.
    unsafe { c::lighting_lightmap_packer_shutdown() };

    // SAFETY: the packer does not touch the atlas state.
    let s = unsafe { state() };
    s.atlas.initialized = false;
    s.atlas.width = 0;
    s.atlas.height = 0;
    s.reset_cursor();
}

/// `surface_atlas_allocate`: reserves a `w` x `h` rectangle on the shelf
/// and writes its corner to `out_x` / `out_y` (each may be NULL). Returns
/// false, changing nothing, when the atlas is not initialised, a size is 0,
/// or the rectangle does not fit.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn surface_atlas_allocate(
    w: u32,
    h: u32,
    out_x: *mut u32,
    out_y: *mut u32,
) -> bool {
    // SAFETY: single-threaded by contract.
    let s = unsafe { state() };
    if !s.atlas.initialized || w == 0 || h == 0 {
        return false;
    }
    if w > s.atlas.width || h > s.atlas.height {
        return false;
    }

    // C `uint32_t` arithmetic; the checks keep it from wrapping, and the
    // wrapping forms keep C's modular meaning if they ever did not.
    let mut x = s.cursor_x;
    let y;
    if w > s.atlas.width.wrapping_sub(x) {
        if s.row_h > s.atlas.height.wrapping_sub(s.cursor_y) {
            return false;
        }
        y = s.cursor_y.wrapping_add(s.row_h);
        x = 0;
        if h > s.atlas.height.wrapping_sub(y) {
            return false;
        }
        s.cursor_y = y;
        s.row_h = h;
        s.cursor_x = w;
    } else {
        y = s.cursor_y;
        if h > s.atlas.height.wrapping_sub(y) {
            return false;
        }
        if h > s.row_h {
            s.row_h = h;
        }
        s.cursor_x = x.wrapping_add(w);
    }

    if !out_x.is_null() {
        // SAFETY: the caller passes NULL or a writable `uint32_t`.
        unsafe { *out_x = x };
    }
    if !out_y.is_null() {
        // SAFETY: as above.
        unsafe { *out_y = y };
    }
    true
}
