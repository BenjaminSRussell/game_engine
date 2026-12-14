//! `#[repr(C)]` copies of the C types the animation module reads and writes:
//! `UIAnimation` and `UIKeyframe` (`src/engine/ui/ui_animation.h`), `Widget`
//! (`src/engine/ui/widgets/widget.h`) and the math unions `Vec2` / `Vec4`
//! (`src/engine/include/core/math/types.h`). The `const` checks at the bottom
//! pin sizes and field offsets; `tests/parity/ui_animation_parity_test.c`
//! checks the same numbers on the C side with `_Static_assert`.

use core::ffi::{c_char, c_void};
use core::mem::offset_of;

#[cfg(target_arch = "aarch64")]
use core::arch::aarch64::float32x4_t as SimdVec;
#[cfg(target_arch = "x86")]
use core::arch::x86::__m128 as SimdVec;
#[cfg(target_arch = "x86_64")]
use core::arch::x86_64::__m128 as SimdVec;

/// C `vec2` / `Vec2`:
/// `union ALIGN(16) { struct { f32 x, y; }; f32 e[2]; simd_vec_t simd; }`.
/// Sixteen bytes; the SIMD member is copied so that passing it by value uses
/// the same registers as C (on AArch64 it is not a float aggregate).
///
/// The members must stay exactly these two. On x86_64 System V the union is
/// classified per eightbyte: `e[2]` gives (SSE), `simd` gives (SSE, SSEUP),
/// so the whole union travels in one XMM register. Any member that covers
/// the upper eight bytes with floats (say `[f32; 4]`) turns the second
/// eightbyte into SSE, and Rust would then pass and return the union in two
/// XMM registers while C uses one. The upper lanes are read and written
/// through [`Vec2::to_lanes`] / [`Vec2::from_lanes`] instead.
#[repr(C, align(16))]
#[derive(Clone, Copy)]
pub union Vec2 {
    /// `e[2]`: `x`, `y`.
    pub e: [f32; 2],
    #[cfg(any(target_arch = "x86_64", target_arch = "x86", target_arch = "aarch64"))]
    #[allow(
        dead_code,
        reason = "present only so the C calling convention matches; never read"
    )]
    simd: SimdVec,
}

impl Vec2 {
    /// A vector from all sixteen bytes as four float lanes (C copies the
    /// whole union on assignment, upper lanes included).
    pub const fn from_lanes(lanes: [f32; 4]) -> Self {
        // SAFETY: both are sixteen bytes of plain floats; the union's
        // alignment is restored by the by-value return.
        unsafe { core::mem::transmute::<[f32; 4], Self>(lanes) }
    }

    /// All sixteen bytes as four float lanes.
    pub const fn to_lanes(self) -> [f32; 4] {
        // SAFETY: every Vec2 here is built from four initialised lanes or
        // received from C, where all sixteen bytes are register contents.
        unsafe { core::mem::transmute::<Self, [f32; 4]>(self) }
    }

    /// A vector with the given lanes and the upper eight bytes zeroed.
    pub const fn new(x: f32, y: f32) -> Self {
        Self::from_lanes([x, y, 0.0, 0.0])
    }

    /// Replaces lane `i` (0 = `x`, 1 = `y`), keeping the other bytes.
    pub fn set_lane(&mut self, i: usize, value: f32) {
        let mut l = self.to_lanes();
        l[i] = value;
        *self = Self::from_lanes(l);
    }

    /// Lane `i`.
    pub fn lane(self, i: usize) -> f32 {
        self.to_lanes()[i]
    }

    /// `x`.
    pub fn x(self) -> f32 {
        self.lane(0)
    }

    /// `y`.
    pub fn y(self) -> f32 {
        self.lane(1)
    }
}

/// C `vec4` / `Vec4`:
/// `union ALIGN(16) { struct { f32 x, y, z, w; }; f32 e[4]; simd_vec_t simd; }`.
#[repr(C, align(16))]
#[derive(Clone, Copy)]
pub union Vec4 {
    /// `e[4]`: `x`, `y`, `z`, `w`.
    pub e: [f32; 4],
    #[cfg(any(target_arch = "x86_64", target_arch = "x86", target_arch = "aarch64"))]
    #[allow(
        dead_code,
        reason = "present only so the C calling convention matches; never read"
    )]
    simd: SimdVec,
}

impl Vec4 {
    /// A vector with the given lanes.
    pub const fn new(x: f32, y: f32, z: f32, w: f32) -> Self {
        Self { e: [x, y, z, w] }
    }

    /// The four lanes.
    pub fn lanes(self) -> [f32; 4] {
        // SAFETY: `e` covers all sixteen bytes, which are always floats.
        unsafe { self.e }
    }
}

/// C `BoxEdges`.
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

/// One of the `Widget` function-table pointers. The animation code never
/// calls them, so their exact signatures are not spelled out here; any
/// function pointer has the same size and alignment.
pub type WidgetVfn = Option<unsafe extern "C" fn()>;

/// C `struct Widget`, field for field. The animation code reads `opacity`
/// and `size` directly and passes the pointer to `widget.c` for the rest.
#[repr(C)]
pub struct Widget {
    /// `id`.
    pub id: u32,
    /// `name`.
    pub name: *mut c_char,
    /// `text`.
    pub text: *mut c_char,
    /// `parent`.
    pub parent: *mut Widget,
    /// `children`.
    pub children: *mut *mut Widget,
    /// `child_count`.
    pub child_count: u32,
    /// `child_capacity`.
    pub child_capacity: u32,
    /// `position`.
    pub position: Vec2,
    /// `size`.
    pub size: Vec2,
    /// `min_size`.
    pub min_size: Vec2,
    /// `max_size`.
    pub max_size: Vec2,
    /// `preferred_size`.
    pub preferred_size: Vec2,
    /// `background_color`.
    pub background_color: Vec4,
    /// `border_color`.
    pub border_color: Vec4,
    /// `text_color`.
    pub text_color: Vec4,
    /// `border_width`.
    pub border_width: f32,
    /// `corner_radius`.
    pub corner_radius: f32,
    /// `opacity`.
    pub opacity: f32,
    /// `state` (`WidgetState`).
    pub state: u32,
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
    /// `event_handlers` (opaque here).
    pub event_handlers: *mut c_void,
    /// `handler_count`.
    pub handler_count: u32,
    /// `focus_navigation` (`UIFocusNavigation`).
    pub focus_navigation: u32,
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
    pub destroy: WidgetVfn,
    /// `render`.
    pub render: WidgetVfn,
    /// `layout`.
    pub layout: WidgetVfn,
    /// `measure`.
    pub measure: WidgetVfn,
    /// `handle_event`.
    pub handle_event: WidgetVfn,
}

/// C `UIAnimationCallback`.
pub type UIAnimationCallback =
    Option<unsafe extern "C" fn(anim: *mut UIAnimation, user_data: *mut c_void)>;

/// The `UIKeyframe::value` union (`float f; Vec2 v2; Vec4 v4;`): sixteen
/// bytes, 16-aligned. Kept as raw lanes so that writing one member and
/// reading another sees the same bytes as in C.
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct KeyframeValue {
    /// The four float lanes; `f` is lane 0, `v2` lanes 0..2 (plus its upper
    /// eight bytes), `v4` lanes 0..4.
    pub lanes: [f32; 4],
}

/// C `UIKeyframe`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct UIKeyframe {
    /// `time`.
    pub time: f32,
    /// `value`.
    pub value: KeyframeValue,
    /// `easing` (`UIEasingType`).
    pub easing: u32,
}

/// The `UIAnimation::values` union:
/// `{ struct { float start, end; } f; struct { Vec2 start, end; } v2;
/// struct { Vec4 start, end; } v4; }`. Thirty-two bytes, 16-aligned, kept as
/// raw lanes: `f.start` is lane 0 and `f.end` lane 1; `v2`/`v4` `start` is
/// lanes 0..4 and `end` lanes 4..8.
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TweenValues {
    /// The eight float lanes.
    pub lanes: [f32; 8],
}

/// C `struct UIAnimation`.
#[repr(C)]
pub struct UIAnimation {
    /// `target`.
    pub target: *mut Widget,
    /// `property` (`UIAnimationProperty`).
    pub property: u32,
    /// `mode` (`UIAnimationMode`).
    pub mode: u32,
    /// `custom_target`: a `float*`, `Vec2*` or `Vec4*`.
    pub custom_target: *mut c_void,
    /// `easing` (`UIEasingType`).
    pub easing: u32,
    /// `bezier_p1_x`.
    pub bezier_p1_x: f32,
    /// `bezier_p1_y`.
    pub bezier_p1_y: f32,
    /// `bezier_p2_x`.
    pub bezier_p2_x: f32,
    /// `bezier_p2_y`.
    pub bezier_p2_y: f32,
    /// `values`.
    pub values: TweenValues,
    /// `keyframes` (heap, `REALLOC`).
    pub keyframes: *mut UIKeyframe,
    /// `keyframe_count`.
    pub keyframe_count: u32,
    /// `keyframe_capacity`.
    pub keyframe_capacity: u32,
    /// `duration`.
    pub duration: f32,
    /// `elapsed`.
    pub elapsed: f32,
    /// `delay`.
    pub delay: f32,
    /// `is_playing`.
    pub is_playing: bool,
    /// `is_finished`.
    pub is_finished: bool,
    /// `loop`.
    pub r#loop: bool,
    /// `ping_pong`.
    pub ping_pong: bool,
    /// `reverse`.
    pub reverse: bool,
    /// `auto_destroy`.
    pub auto_destroy: bool,
    /// `on_complete`.
    pub on_complete: UIAnimationCallback,
    /// `user_data`.
    pub user_data: *mut c_void,
    /// `next_in_sequence`.
    pub next_in_sequence: *mut UIAnimation,
    /// `next` (the active list).
    pub next: *mut UIAnimation,
}

/// The file-local `TransitionData` in `ui_animation.c`.
#[repr(C)]
pub(crate) struct TransitionData {
    pub(crate) current: *mut Widget,
    pub(crate) next: *mut Widget,
}

#[cfg(target_pointer_width = "64")]
const _: () = {
    assert!(size_of::<Vec2>() == 16 && align_of::<Vec2>() == 16);
    assert!(size_of::<Vec4>() == 16 && align_of::<Vec4>() == 16);
    assert!(size_of::<Widget>() == 352);
    assert!(offset_of!(Widget, position) == 48);
    assert!(offset_of!(Widget, size) == 64);
    assert!(offset_of!(Widget, background_color) == 128);
    assert!(offset_of!(Widget, opacity) == 184);
    assert!(offset_of!(Widget, visible) == 192);
    assert!(offset_of!(Widget, handle_event) == 336);
    assert!(size_of::<UIKeyframe>() == 48);
    assert!(offset_of!(UIKeyframe, value) == 16);
    assert!(offset_of!(UIKeyframe, easing) == 32);
    assert!(size_of::<UIAnimation>() == 160);
    assert!(offset_of!(UIAnimation, custom_target) == 16);
    assert!(offset_of!(UIAnimation, easing) == 24);
    assert!(offset_of!(UIAnimation, bezier_p2_y) == 40);
    assert!(offset_of!(UIAnimation, values) == 48);
    assert!(offset_of!(UIAnimation, keyframes) == 80);
    assert!(offset_of!(UIAnimation, keyframe_capacity) == 92);
    assert!(offset_of!(UIAnimation, duration) == 96);
    assert!(offset_of!(UIAnimation, delay) == 104);
    assert!(offset_of!(UIAnimation, is_playing) == 108);
    assert!(offset_of!(UIAnimation, auto_destroy) == 113);
    assert!(offset_of!(UIAnimation, on_complete) == 120);
    assert!(offset_of!(UIAnimation, user_data) == 128);
    assert!(offset_of!(UIAnimation, next_in_sequence) == 136);
    assert!(offset_of!(UIAnimation, next) == 144);
    assert!(size_of::<TransitionData>() == 16);
};
