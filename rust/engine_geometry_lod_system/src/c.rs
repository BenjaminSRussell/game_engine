//! The C types and functions the LOD system touches.
//!
//! Chain building and destruction stay in C (`lod_generator.c`); the system
//! only stores the `lod_chain_t*` they return. Memory and printing go through
//! the C library, as in the original, so allocation failure and the printed
//! text (including how NaN and infinity are spelled) are the platform's own.

use core::ffi::{c_char, c_int, c_void};

/// The leading fields of `mesh_t` (`geometry/geometry_types.h`). The system
/// only stores mesh pointers and, in `lod_system_print_mesh_info`, reads
/// `vertex_count` and `index_count`; the rest of the struct is never touched.
#[repr(C)]
pub struct MeshHead {
    /// `char name[64]`.
    pub name: [c_char; 64],
    /// `u32 id`.
    pub id: u32,
    /// `u32 flags`.
    pub flags: u32,
    /// `geometry_vertex_t* vertices`.
    pub vertices: *mut c_void,
    /// `u32 vertex_count`.
    pub vertex_count: u32,
    /// `u32 vertex_capacity`.
    pub vertex_capacity: u32,
    /// `u32* indices`.
    pub indices: *mut u32,
    /// `u32 index_count`.
    pub index_count: u32,
}

/// `lod_generation_config_t` (`geometry/lod/lod_generator.h`). Only passed
/// through to C; laid out here so `LodChain` has the C size.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct LodGenerationConfig {
    /// Target reduction for LODs 1-4.
    pub reduction_ratios: [f32; 4],
    /// Position, normal and UV error weights.
    pub quality_weights: [f32; 3],
    /// Preserve mesh boundaries.
    pub preserve_boundaries: bool,
    /// Preserve UV and material seams.
    pub preserve_seams: bool,
    /// Preserve sharp features.
    pub preserve_features: bool,
    /// Sharp-feature angle in degrees.
    pub feature_angle: f32,
    /// Vertex weld distance.
    pub weld_distance: f32,
    /// Normal smoothing factor.
    pub normal_smoothing: f32,
}

/// `lod_chain_t` (`geometry/lod/lod_generator.h`).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct LodChain {
    /// `mesh_t* lods[8]`.
    pub lods: [*mut MeshHead; 8],
    /// Screen-coverage thresholds.
    pub switch_distances: [f32; 8],
    /// Geometric error per LOD.
    pub geometric_errors: [f32; 8],
    /// Number of LODs in the chain.
    pub lod_count: u32,
    /// Config used to generate the chain.
    pub config: LodGenerationConfig,
}

/// Byte offset of `lods` in `lod_chain_t`.
pub const LODS_OFFSET: usize = core::mem::offset_of!(LodChain, lods);
/// Byte offset of `switch_distances` in `lod_chain_t`.
pub const SWITCH_DISTANCES_OFFSET: usize = core::mem::offset_of!(LodChain, switch_distances);

unsafe extern "C" {
    /// `lod_generator.c`.
    pub fn lod_generate_chain(
        source: *const MeshHead,
        ratios: *const f32,
        count: u32,
    ) -> *mut LodChain;
    /// `lod_generator.c`.
    pub fn lod_generate_chain_advanced(
        source: *const MeshHead,
        config: *const LodGenerationConfig,
    ) -> *mut LodChain;
    /// `lod_generator.c`.
    pub fn lod_chain_destroy(chain: *mut LodChain);
}

// MSVC defines printf inline in its headers; the linkable symbol lives in
// legacy_stdio_definitions.lib. Only matters for local Windows test builds.
#[cfg_attr(target_env = "msvc", link(name = "legacy_stdio_definitions"))]
unsafe extern "C" {
    pub fn malloc(size: usize) -> *mut c_void;
    pub fn realloc(ptr: *mut c_void, size: usize) -> *mut c_void;
    pub fn free(ptr: *mut c_void);
    pub fn printf(format: *const c_char, ...) -> c_int;
}
