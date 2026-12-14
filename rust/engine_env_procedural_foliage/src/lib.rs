//! The procedural foliage spawner from
//! `src/engine/environment/procedural/procedural_foliage.c`, ported to Rust.
//! Every export keeps its C name and ABI
//! (`src/engine/include/environment/procedural_foliage.h`).
//!
//! The spawner draws its numbers from the C library's `srand` / `rand` and
//! computes slopes with the C library's `acosf` (see [`c`]), in the same order
//! and with the same `f32` operations as the C code, so a seed places the same
//! instances bit for bit on both sides.
//!
//! Deliberate differences from the C code (all in undefined behaviour):
//! - `area * density` outside the `u32` range (negative, NaN or 2^32 and up)
//!   converts with Rust's saturating `as u32` (negative and NaN give 0). C's
//!   conversion is undefined there; AArch64 saturates the same way, while
//!   x86-64 GCC wraps, so a negative density placed up to 100000 instances in
//!   C on x86-64 and places none here.
//! - With a terrain provider whose `get_normal` writes nothing, C reads an
//!   uninitialised normal; the port starts it at zero.
//!
//! Everything else matches C, including the quirks: `steps` is ignored, the
//! terrain is only consulted when both `get_height` and `get_normal` are set,
//! the flat-plane fallback checks height 0 against the type's range but not
//! the slope, `random_pitch_angle`, `radius`, `layer_name` and `tile_size` are
//! never read, and the type loop re-reads `type_count` (and the area fields)
//! on every pass, so a callback that changes the spawner sees the change.

#![allow(
    clippy::missing_safety_doc,
    reason = "every export mirrors a C function; the C header is the contract"
)]
#![allow(
    improper_ctypes,
    improper_ctypes_definitions,
    reason = "Vec3 carries a float32x4_t / __m128 member, which rustc calls FFI-unsafe, \
              but it mirrors the C union exactly; that is what fixes the calling convention"
)]

mod c;
#[cfg(test)]
mod tests;

use core::ffi::{c_char, c_void};
use core::mem::{offset_of, size_of};
use core::ptr;

pub use engine_math::ffi::CVec3 as Vec3;

/// `MAX_FOLIAGE_TYPES`.
pub const MAX_FOLIAGE_TYPES: usize = 32;

/// C `FoliageType`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct FoliageType {
    /// Mesh path handed to the spawn callback.
    pub mesh_path: [c_char; 128],
    /// Instances per unit area.
    pub density: f32,
    /// Collision / spacing radius (unused).
    pub radius: f32,
    /// Smallest scale.
    pub min_scale: f32,
    /// Largest scale.
    pub max_scale: f32,
    /// Uniform scale when true; otherwise Y gets its own draw.
    pub lock_scale_xy: bool,
    /// Unused.
    pub random_pitch_angle: f32,
    /// Draw a yaw in [0, 360) when true.
    pub random_yaw: bool,
    /// Smallest slope in degrees.
    pub min_slope: f32,
    /// Largest slope in degrees.
    pub max_slope: f32,
    /// Lowest height.
    pub min_height: f32,
    /// Highest height.
    pub max_height: f32,
    /// Landscape layer name (unused).
    pub layer_name: [c_char; 64],
}

/// `f32 (*get_height)(f32 x, f32 z, void *user_data)`.
pub type HeightFn = Option<unsafe extern "C" fn(f32, f32, *mut c_void) -> f32>;
/// `void (*get_normal)(f32 x, f32 z, Vec3 *out_normal, void *user_data)`.
pub type NormalFn = Option<unsafe extern "C" fn(f32, f32, *mut Vec3, *mut c_void)>;
/// `void (*callback)(const char *mesh, Vec3 pos, Vec3 scale, f32 rot)`.
pub type SpawnFn = Option<unsafe extern "C" fn(*const c_char, Vec3, Vec3, f32)>;

/// C `ProceduralFoliageSpawner`.
#[repr(C)]
pub struct ProceduralFoliageSpawner {
    /// Registered foliage types.
    pub types: [FoliageType; MAX_FOLIAGE_TYPES],
    /// Number of registered types.
    pub type_count: u32,
    /// Corner of the generation area.
    pub origin: Vec3,
    /// Extent along X.
    pub width: f32,
    /// Extent along Z.
    pub length: f32,
    /// Seed passed to `srand` at the start of every simulation.
    pub random_seed: u32,
    /// Unused.
    pub tile_size: u32,
    /// Terrain height query.
    pub get_height: HeightFn,
    /// Terrain normal query.
    pub get_normal: NormalFn,
    /// Passed to both terrain queries.
    pub terrain_user_data: *mut c_void,
}

const _: () = {
    assert!(size_of::<FoliageType>() == 236);
    assert!(offset_of!(FoliageType, density) == 128);
    assert!(offset_of!(FoliageType, lock_scale_xy) == 144);
    assert!(offset_of!(FoliageType, random_pitch_angle) == 148);
    assert!(offset_of!(FoliageType, random_yaw) == 152);
    assert!(offset_of!(FoliageType, min_slope) == 156);
    assert!(offset_of!(FoliageType, max_height) == 168);
    assert!(offset_of!(FoliageType, layer_name) == 172);
    assert!(offset_of!(ProceduralFoliageSpawner, type_count) == 7552);
    assert!(offset_of!(ProceduralFoliageSpawner, origin) == 7568);
    assert!(offset_of!(ProceduralFoliageSpawner, width) == 7584);
    assert!(offset_of!(ProceduralFoliageSpawner, random_seed) == 7592);
    assert!(offset_of!(ProceduralFoliageSpawner, tile_size) == 7596);
};
#[cfg(target_pointer_width = "64")]
const _: () = {
    assert!(offset_of!(ProceduralFoliageSpawner, get_height) == 7600);
    assert!(offset_of!(ProceduralFoliageSpawner, terrain_user_data) == 7616);
    assert!(size_of::<ProceduralFoliageSpawner>() == 7632);
};

const fn vec3(x: f32, y: f32, z: f32) -> Vec3 {
    Vec3 { e: [x, y, z, 0.0] }
}

/// `random_f32`: `(f32)rand() / (f32)RAND_MAX`.
unsafe fn random_f32() -> f32 {
    // SAFETY: `rand` has no preconditions.
    (unsafe { c::rand() }) as f32 / c::RAND_MAX as f32
}

/// `random_range`: `min + random_f32() * (max - min)`.
unsafe fn random_range(min: f32, max: f32) -> f32 {
    // SAFETY: as for `random_f32`.
    min + unsafe { random_f32() } * (max - min)
}

/// `ProceduralFoliageSpawner *foliage_spawner_create(void)`. The spawner is
/// `calloc`ed; callers release it with `free`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn foliage_spawner_create() -> *mut ProceduralFoliageSpawner {
    // SAFETY: plain allocation; an all-zero spawner is valid (NULL function
    // pointers, zero floats, false bools).
    let spawner = unsafe { c::calloc(1, size_of::<ProceduralFoliageSpawner>()) }
        .cast::<ProceduralFoliageSpawner>();
    if !spawner.is_null() {
        // SAFETY: `spawner` is a fresh, zeroed allocation of the right size.
        unsafe {
            (*spawner).type_count = 0;
            (*spawner).random_seed = 12345;
            (*spawner).tile_size = 64;
            (*spawner).width = 100.0;
            (*spawner).length = 100.0;
        }
    }
    spawner
}

/// `void foliage_spawner_add_type(ProceduralFoliageSpawner *spawner, FoliageType type)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn foliage_spawner_add_type(
    spawner: *mut ProceduralFoliageSpawner,
    type_: FoliageType,
) {
    if spawner.is_null() {
        return;
    }
    // SAFETY: the caller passes a live spawner; the index is below
    // MAX_FOLIAGE_TYPES.
    unsafe {
        let count = (*spawner).type_count;
        if (count as usize) < MAX_FOLIAGE_TYPES {
            (*spawner).type_count = count + 1;
            (*spawner).types[count as usize] = type_;
        }
    }
}

/// `is_valid_location`: height and slope checks for one candidate point.
unsafe fn is_valid_location(
    spawner: *mut ProceduralFoliageSpawner,
    type_: *mut FoliageType,
    x: f32,
    z: f32,
    out_y: &mut f32,
    out_normal: &mut Vec3,
) -> bool {
    // SAFETY: the caller passes a live spawner and a type inside it (or any
    // readable FoliageType, as C does).
    unsafe {
        let (Some(get_height), Some(get_normal)) = ((*spawner).get_height, (*spawner).get_normal)
        else {
            // Flat plane at y = 0 without a terrain provider.
            *out_y = 0.0;
            *out_normal = vec3(0.0, 1.0, 0.0);
            return !(0.0 < (*type_).min_height || 0.0 > (*type_).max_height);
        };

        let y = get_height(x, z, (*spawner).terrain_user_data);
        if y < (*type_).min_height || y > (*type_).max_height {
            return false;
        }

        let mut normal = vec3(0.0, 0.0, 0.0);
        get_normal(x, z, &mut normal, (*spawner).terrain_user_data);

        let slope_dot = normal.e[1];
        #[allow(
            clippy::approx_constant,
            reason = "C divides by the literal 3.14159f, not by PI"
        )]
        let angle_deg = c::acosf(slope_dot) * (180.0f32 / 3.14159f32);
        if angle_deg < (*type_).min_slope || angle_deg > (*type_).max_slope {
            return false;
        }

        *out_y = y;
        *out_normal = normal;
        true
    }
}

/// `void foliage_spawner_simulate(ProceduralFoliageSpawner *spawner, u32 steps,
/// void (*callback)(const char *mesh, Vec3 pos, Vec3 scale, f32 rot))`.
/// `steps` is ignored, as in C.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn foliage_spawner_simulate(
    spawner: *mut ProceduralFoliageSpawner,
    _steps: u32,
    callback: SpawnFn,
) {
    let Some(callback) = callback else {
        return;
    };
    if spawner.is_null() {
        return;
    }
    // SAFETY: the caller passes a live spawner. Fields are read through the
    // raw pointer on every use, as C does, because the callback may change
    // them.
    unsafe {
        c::srand((*spawner).random_seed);

        let mut t: u32 = 0;
        while t < (*spawner).type_count {
            // C indexes without a bound check; so does this.
            let type_ = (&raw mut (*spawner).types)
                .cast::<FoliageType>()
                .add(t as usize);

            let area = (*spawner).width * (*spawner).length;
            let mut target_count = (area * (*type_).density) as u32;
            if target_count > 100_000 {
                target_count = 100_000;
            }

            let mut placed_count: u32 = 0;
            let mut attempts: u32 = 0;
            let max_attempts = target_count.wrapping_mul(5);

            while placed_count < target_count && attempts < max_attempts {
                attempts = attempts.wrapping_add(1);

                let tx = random_f32();
                let tz = random_f32();

                let world_x = (*spawner).origin.e[0] + tx * (*spawner).width;
                let world_z = (*spawner).origin.e[2] + tz * (*spawner).length;

                let mut y = 0.0f32;
                let mut normal = vec3(0.0, 1.0, 0.0);

                if is_valid_location(spawner, type_, world_x, world_z, &mut y, &mut normal) {
                    let pos = vec3(world_x, y, world_z);

                    let s_base = random_range((*type_).min_scale, (*type_).max_scale);
                    let mut scale = vec3(s_base, s_base, s_base);
                    if !(*type_).lock_scale_xy {
                        scale.e[1] = random_range((*type_).min_scale, (*type_).max_scale);
                    }

                    let mut rot = 0.0f32;
                    if (*type_).random_yaw {
                        rot = random_range(0.0, 360.0);
                    }

                    callback(ptr::addr_of!((*type_).mesh_path).cast(), pos, scale, rot);
                    placed_count = placed_count.wrapping_add(1);
                }
            }
            t = t.wrapping_add(1);
        }
    }
}
