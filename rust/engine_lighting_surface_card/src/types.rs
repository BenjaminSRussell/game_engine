//! The C types from `surface_card.h` and `surface_atlas.h`, and the `vec3`
//! union from `src/engine/include/core/math/types.h`. The `const` checks at
//! the bottom pin sizes and field offsets;
//! `tests/parity/surface_card_parity_test.c` checks the same numbers on the C
//! side with `_Static_assert`.

use core::mem::offset_of;

#[cfg(target_arch = "aarch64")]
use core::arch::aarch64::float32x4_t as SimdVec;
#[cfg(target_arch = "x86")]
use core::arch::x86::__m128 as SimdVec;
#[cfg(target_arch = "x86_64")]
use core::arch::x86_64::__m128 as SimdVec;

/// C `vec3_t`:
/// `union ALIGN(16) { struct { f32 x, y, z, _w; }; f32 e[4]; simd_vec_t simd; }`.
/// Sixteen bytes, sixteen-aligned; the SIMD member is copied so the layout
/// matches C exactly. C copies the whole union, padding lane included, and so
/// does the port.
#[repr(C, align(16))]
#[derive(Clone, Copy)]
pub union Vec3 {
    /// `e[4]`: `x`, `y`, `z`, `_w` (padding lane).
    pub e: [f32; 4],
    #[cfg(any(target_arch = "x86_64", target_arch = "x86", target_arch = "aarch64"))]
    #[allow(
        dead_code,
        reason = "present only so the layout matches the C union; never read"
    )]
    simd: SimdVec,
}

impl Vec3 {
    /// `(vec3_t){x, y, z}`: the unnamed fourth lane is zero, as in a C
    /// compound literal.
    pub const fn new(x: f32, y: f32, z: f32) -> Self {
        Self { e: [x, y, z, 0.0] }
    }

    /// The four lanes.
    pub fn lanes(self) -> [f32; 4] {
        // SAFETY: every bit pattern of the sixteen bytes is four valid floats.
        unsafe { self.e }
    }
}

/// C `lumen_surface_atlas_region_t`. The pool never writes it: it stays as
/// `calloc` left it (all zero).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct AtlasRegion {
    /// `x`.
    pub x: u32,
    /// `y`.
    pub y: u32,
    /// `width`.
    pub width: u32,
    /// `height`.
    pub height: u32,
    /// `uv_scale_x`.
    pub uv_scale_x: f32,
    /// `uv_scale_y`.
    pub uv_scale_y: f32,
    /// `uv_bias_x`.
    pub uv_bias_x: f32,
    /// `uv_bias_y`.
    pub uv_bias_y: f32,
}

/// C `lumen_surface_card_t`: one pool slot.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct SurfaceCard {
    /// `position`.
    pub position: Vec3,
    /// `normal`.
    pub normal: Vec3,
    /// `extent`.
    pub extent: Vec3,
    /// `atlas_region`.
    pub atlas_region: AtlasRegion,
    /// `mesh_id`.
    pub mesh_id: u32,
    /// `active`.
    pub active: bool,
}

/// C `lumen_surface_card_handle_t`: a slot index, passed by value.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct SurfaceCardHandle {
    /// `id`: the slot index.
    pub id: u32,
}

/// C `lumen_surface_card_desc_t`. `flags` is never read.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct SurfaceCardDesc {
    /// `position`.
    pub position: Vec3,
    /// `normal`.
    pub normal: Vec3,
    /// `extent`.
    pub extent: Vec3,
    /// `mesh_id`.
    pub mesh_id: u32,
    /// `flags`.
    pub flags: u32,
}

/// C `lumen_surface_card_info_t`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct SurfaceCardInfo {
    /// `id`.
    pub id: u32,
    /// `position`.
    pub position: Vec3,
    /// `active`.
    pub active: bool,
    /// `initialized`.
    pub initialized: bool,
}

const _: () = {
    assert!(size_of::<Vec3>() == 16 && align_of::<Vec3>() == 16);
    assert!(size_of::<AtlasRegion>() == 32);
    assert!(size_of::<SurfaceCard>() == 96 && align_of::<SurfaceCard>() == 16);
    assert!(offset_of!(SurfaceCard, normal) == 16);
    assert!(offset_of!(SurfaceCard, extent) == 32);
    assert!(offset_of!(SurfaceCard, atlas_region) == 48);
    assert!(offset_of!(SurfaceCard, mesh_id) == 80);
    assert!(offset_of!(SurfaceCard, active) == 84);
    assert!(size_of::<SurfaceCardHandle>() == 4);
    assert!(size_of::<SurfaceCardDesc>() == 64);
    assert!(offset_of!(SurfaceCardDesc, mesh_id) == 48);
    assert!(offset_of!(SurfaceCardDesc, flags) == 52);
    assert!(size_of::<SurfaceCardInfo>() == 48);
    assert!(offset_of!(SurfaceCardInfo, position) == 16);
    assert!(offset_of!(SurfaceCardInfo, active) == 32);
    assert!(offset_of!(SurfaceCardInfo, initialized) == 33);
};
