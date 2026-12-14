//! The C `Widget` base struct (`src/engine/ui/widgets/widget.h`) and the
//! `Vec2` value type it uses, copied field for field so a `UIProgressBar`
//! built here has the layout the C header declares. The widget functions
//! themselves (`widget_create`, `widget_set_size`, ...) stay in C
//! (`widget.c`); see [`crate::c`].

// `MeasureFn` returns `CVec2`, which carries `__m128` / `float32x4_t`; rustc
// calls that FFI-unsafe, but the union mirrors the C `Size` exactly and the
// SIMD member is what fixes the calling convention.
#![allow(improper_ctypes_definitions)]

use core::ffi::{c_char, c_int, c_void};
use core::mem::{align_of, offset_of, size_of};

use engine_math::ffi::CVec4;

#[cfg(target_arch = "aarch64")]
use core::arch::aarch64::float32x4_t as SimdVec;
#[cfg(target_arch = "x86")]
use core::arch::x86::__m128 as SimdVec;
#[cfg(target_arch = "x86_64")]
use core::arch::x86_64::__m128 as SimdVec;

/// C `vec2` / `Vec2` / `Size`:
/// `union ALIGN(16) { struct { f32 x, y; }; f32 e[2]; simd_vec_t simd; }`.
///
/// The SIMD member makes it 16 bytes, 16-aligned, and decides how it is
/// passed and returned by value (general registers on AArch64, `xmm0` on
/// x86-64), so it is copied here rather than modelled as `[f32; 2]`.
#[repr(C, align(16))]
#[derive(Clone, Copy)]
pub union CVec2 {
    /// `e[2]`: `x`, `y`.
    pub e: [f32; 2],
    #[cfg(any(target_arch = "x86_64", target_arch = "x86", target_arch = "aarch64"))]
    #[allow(
        dead_code,
        reason = "present only so the C calling convention matches; never read"
    )]
    simd: SimdVec,
}

impl CVec2 {
    /// `(Vec2){x, y}`.
    #[must_use]
    pub const fn new(x: f32, y: f32) -> Self {
        Self { e: [x, y] }
    }

    /// `x`.
    #[must_use]
    pub fn x(self) -> f32 {
        // SAFETY: every bit pattern is a valid `[f32; 2]`.
        unsafe { self.e[0] }
    }

    /// `y`.
    #[must_use]
    pub fn y(self) -> f32 {
        // SAFETY: every bit pattern is a valid `[f32; 2]`.
        unsafe { self.e[1] }
    }
}

/// C `BoxEdges`: `{ float top, right, bottom, left; }`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BoxEdges {
    /// `top`.
    pub top: f32,
    /// `right`.
    pub right: f32,
    /// `bottom`.
    pub bottom: f32,
    /// `left`.
    pub left: f32,
}

/// `void (*)(Widget*)`: `destroy` and `render`.
pub type WidgetFn = unsafe extern "C" fn(*mut Widget);
/// `void (*)(Widget*, float, float)`: `layout`.
pub type LayoutFn = unsafe extern "C" fn(*mut Widget, f32, f32);
/// `Size (*)(Widget*, float, float)`: `measure`.
pub type MeasureFn = unsafe extern "C" fn(*mut Widget, f32, f32) -> CVec2;
/// `bool (*)(Widget*, UIEvent*)`: `handle_event`.
pub type HandleEventFn = unsafe extern "C" fn(*mut Widget, *mut c_void) -> bool;

/// C `struct Widget`, the base every widget embeds first.
#[repr(C)]
pub struct Widget {
    /// `id`.
    pub id: u32,
    /// `name` (`strdup`, freed with `free`).
    pub name: *mut c_char,
    /// `text`.
    pub text: *mut c_char,
    /// `parent`.
    pub parent: *mut Widget,
    /// `children` (`memory_alloc`, freed with `memory_free`).
    pub children: *mut *mut Widget,
    /// `child_count`.
    pub child_count: u32,
    /// `child_capacity`.
    pub child_capacity: u32,
    /// `position`.
    pub position: CVec2,
    /// `size`.
    pub size: CVec2,
    /// `min_size`.
    pub min_size: CVec2,
    /// `max_size`.
    pub max_size: CVec2,
    /// `preferred_size`.
    pub preferred_size: CVec2,
    /// `background_color`.
    pub background_color: CVec4,
    /// `border_color`.
    pub border_color: CVec4,
    /// `text_color`.
    pub text_color: CVec4,
    /// `border_width`.
    pub border_width: f32,
    /// `corner_radius`.
    pub corner_radius: f32,
    /// `opacity`.
    pub opacity: f32,
    /// `state` (`WidgetState`).
    pub state: c_int,
    /// `visible`.
    pub visible: bool,
    /// `enabled`.
    pub enabled: bool,
    /// `focused`.
    pub focused: bool,
    /// `hoverable`.
    pub hoverable: bool,
    /// `focusable`.
    pub focusable: bool,
    /// `draggable`.
    pub draggable: bool,
    /// `margin`.
    pub margin: BoxEdges,
    /// `padding`.
    pub padding: BoxEdges,
    /// `border`.
    pub border: BoxEdges,
    /// `event_handlers` (`UIEventHandler*`).
    pub event_handlers: *mut c_void,
    /// `handler_count`.
    pub handler_count: u32,
    /// `focus_navigation` (`UIFocusNavigation`).
    pub focus_navigation: c_int,
    /// `focus_prev`.
    pub focus_prev: *mut Widget,
    /// `focus_next`.
    pub focus_next: *mut Widget,
    /// `tooltip_text`.
    pub tooltip_text: *mut c_char,
    /// `user_data`.
    pub user_data: *mut c_void,
    /// `dirty`.
    pub dirty: bool,
    /// `needs_layout`.
    pub needs_layout: bool,
    /// `needs_redraw`.
    pub needs_redraw: bool,
    /// `z_index`.
    pub z_index: u32,
    /// `destroy`.
    pub destroy: Option<WidgetFn>,
    /// `render`.
    pub render: Option<WidgetFn>,
    /// `layout`.
    pub layout: Option<LayoutFn>,
    /// `measure`.
    pub measure: Option<MeasureFn>,
    /// `handle_event`.
    pub handle_event: Option<HandleEventFn>,
}

// Layout pins for LP64 (AArch64 and x86-64 Linux/macOS). The parity driver
// `_Static_assert`s the same numbers on the C side.
#[cfg(target_pointer_width = "64")]
const _: () = {
    assert!(size_of::<CVec2>() == 16 && align_of::<CVec2>() == 16);
    assert!(offset_of!(Widget, name) == 8);
    assert!(offset_of!(Widget, children) == 32);
    assert!(offset_of!(Widget, position) == 48);
    assert!(offset_of!(Widget, size) == 64);
    assert!(offset_of!(Widget, min_size) == 80);
    assert!(offset_of!(Widget, max_size) == 96);
    assert!(offset_of!(Widget, background_color) == 128);
    assert!(offset_of!(Widget, border_width) == 176);
    assert!(offset_of!(Widget, state) == 188);
    assert!(offset_of!(Widget, visible) == 192);
    assert!(offset_of!(Widget, focusable) == 196);
    assert!(offset_of!(Widget, margin) == 200);
    assert!(offset_of!(Widget, event_handlers) == 248);
    assert!(offset_of!(Widget, focus_navigation) == 260);
    assert!(offset_of!(Widget, tooltip_text) == 280);
    assert!(offset_of!(Widget, dirty) == 296);
    assert!(offset_of!(Widget, needs_layout) == 297);
    assert!(offset_of!(Widget, z_index) == 300);
    assert!(offset_of!(Widget, destroy) == 304);
    assert!(offset_of!(Widget, render) == 312);
    assert!(offset_of!(Widget, layout) == 320);
    assert!(offset_of!(Widget, measure) == 328);
    assert!(offset_of!(Widget, handle_event) == 336);
    assert!(size_of::<Widget>() == 352 && align_of::<Widget>() == 16);
};
