//! `#[repr(C)]` copies of the C types the modal manager reads and writes:
//! `ModalBackdrop` and `ModalManager` (`src/engine/ui/modal_manager.h`), the
//! math union `Vec4` (`src/engine/include/core/math/types.h`), and the leading
//! `type` field of `UIEvent` (`src/engine/ui/widgets/widget.h`). The `const`
//! checks at the bottom pin size and field offsets;
//! `tests/parity/modal_manager_parity_test.c` checks the same numbers on the C
//! side with `_Static_assert`.

use core::mem::offset_of;

#[cfg(target_arch = "aarch64")]
use core::arch::aarch64::float32x4_t as SimdVec;
#[cfg(target_arch = "x86")]
use core::arch::x86::__m128 as SimdVec;
#[cfg(target_arch = "x86_64")]
use core::arch::x86_64::__m128 as SimdVec;

/// C `vec4` / `Vec4`:
/// `union ALIGN(16) { struct { f32 x, y, z, w; }; f32 e[4]; simd_vec_t simd; }`.
/// The SIMD member is copied so that passing it by value uses the same
/// registers as C (on AArch64 it is not a float aggregate).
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

/// C `UIDialog` (`src/engine/ui/widgets/dialog.h`). The manager only stores
/// and compares the pointers, so it stays opaque here.
#[repr(C)]
pub struct UIDialog {
    _opaque: [u8; 0],
}

/// The leading field of C `struct UIEvent`. The manager reads only `type`
/// (for a log line), so the rest of the 96-byte struct is not modelled; the
/// type is only ever used behind a pointer.
#[repr(C)]
pub struct UIEvent {
    /// `type` (`UIEventType`).
    pub event_type: u32,
}

/// C `ModalBackdrop`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ModalBackdrop {
    /// `color` (RGBA).
    pub color: Vec4,
    /// `opacity`.
    pub opacity: f32,
    /// `intercept_events`.
    pub intercept_events: bool,
    /// `fade`.
    pub fade: f32,
}

/// C `ModalManager`, field for field.
#[repr(C)]
pub struct ModalManager {
    /// `dialogs` (heap, `memory_alloc`, released with `free`).
    pub dialogs: *mut *mut UIDialog,
    /// `count`.
    pub count: u32,
    /// `capacity`.
    pub capacity: u32,
    /// `backdrop`.
    pub backdrop: ModalBackdrop,
    /// `base_z_index`.
    pub base_z_index: u32,
    /// `z_index_step`.
    pub z_index_step: u32,
    /// `next_z_index`.
    pub next_z_index: u32,
    /// `intercept_events`.
    pub intercept_events: bool,
    /// `backdrop_visible`.
    pub backdrop_visible: bool,
    /// `animation_speed`.
    pub animation_speed: f32,
}

#[cfg(target_pointer_width = "64")]
const _: () = {
    assert!(size_of::<Vec4>() == 16 && align_of::<Vec4>() == 16);
    assert!(size_of::<ModalBackdrop>() == 32);
    assert!(offset_of!(ModalBackdrop, opacity) == 16);
    assert!(offset_of!(ModalBackdrop, intercept_events) == 20);
    assert!(offset_of!(ModalBackdrop, fade) == 24);
    assert!(size_of::<ModalManager>() == 80);
    assert!(offset_of!(ModalManager, count) == 8);
    assert!(offset_of!(ModalManager, capacity) == 12);
    assert!(offset_of!(ModalManager, backdrop) == 16);
    assert!(offset_of!(ModalManager, base_z_index) == 48);
    assert!(offset_of!(ModalManager, z_index_step) == 52);
    assert!(offset_of!(ModalManager, next_z_index) == 56);
    assert!(offset_of!(ModalManager, intercept_events) == 60);
    assert!(offset_of!(ModalManager, backdrop_visible) == 61);
    assert!(offset_of!(ModalManager, animation_speed) == 64);
};
