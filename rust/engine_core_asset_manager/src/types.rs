//! `#[repr(C)]` mirrors of the types in `include/core/asset_manager.h`,
//! `include/core/resource/asset_instance.h` and `include/rendering/lod_system.h`.

use core::ffi::{c_char, c_int, c_void};

/// C `AssetType` (a plain C enum, so an `int`). Kept as an integer: C callers
/// may pass any value and it is only stored and logged.
pub type AssetType = c_int;

/// `MAX_LOD_LEVELS`.
pub const MAX_LOD_LEVELS: usize = 4;

/// C `LODLevel` (a plain C enum, so an `int`).
pub type LODLevel = c_int;

/// C `struct Asset`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Asset {
    /// `char id[128]`.
    pub id: [c_char; 128],
    /// `char path[256]`.
    pub path: [c_char; 256],
    /// `AssetType type`.
    pub type_: AssetType,
    /// `void *data`: owned by the manager once loaded.
    pub data: *mut c_void,
    /// `u32 size`.
    pub size: u32,
    /// `bool loaded`.
    pub loaded: bool,
    /// `u32 ref_count`.
    pub ref_count: u32,
}

/// C `AssetInstance`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct AssetInstance {
    /// `uint32_t instance_id`.
    pub instance_id: u32,
    /// `Asset *source_asset`.
    pub source_asset: *mut Asset,
    /// `uint32_t entity_id`.
    pub entity_id: u32,
    /// `uint32_t transform_component_id`.
    pub transform_component_id: u32,
    /// `bool is_active`.
    pub is_active: bool,
}

/// C `AssetInstanceRegistry`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct AssetInstanceRegistry {
    /// `AssetInstance *instances`.
    pub instances: *mut AssetInstance,
    /// `uint32_t capacity`.
    pub capacity: u32,
    /// `uint32_t count`.
    pub count: u32,
    /// `uint32_t next_id`.
    pub next_id: u32,
}

/// C `LODConfig`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct LODConfig {
    /// `f32 distances[MAX_LOD_LEVELS]`.
    pub distances: [f32; MAX_LOD_LEVELS],
    /// `f32 hysteresis`.
    pub hysteresis: f32,
    /// `bool use_geometric_error`.
    pub use_geometric_error: bool,
    /// `f32 target_error`.
    pub target_error: f32,
}

/// C `AssetReloadCallback`.
pub type AssetReloadCallback =
    Option<unsafe extern "C" fn(asset_id: *const c_char, user_data: *mut c_void)>;

/// C `ReloadCallbackEntry`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ReloadCallbackEntry {
    /// `char asset_id[128]`.
    pub asset_id: [c_char; 128],
    /// `AssetReloadCallback callback`.
    pub callback: AssetReloadCallback,
    /// `void *user_data`.
    pub user_data: *mut c_void,
}

/// C `LoadingProgress`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct LoadingProgress {
    /// `u32 total_assets`.
    pub total_assets: u32,
    /// `u32 loaded_assets`.
    pub loaded_assets: u32,
    /// `float progress`.
    pub progress: f32,
}

/// C `LoadingProgressCallback`.
pub type LoadingProgressCallback =
    Option<unsafe extern "C" fn(progress: *const LoadingProgress, user_data: *mut c_void)>;

/// The `pthread_mutex_t mutex` member (absent under `PLATFORM_WEB`). Only its
/// size and alignment matter: the C module never initialises or locks it, it
/// stays zeroed from `calloc`.
#[cfg(unix)]
pub type MutexStorage = libc::pthread_mutex_t;
/// The `pthread_mutex_t mutex` member. winpthreads (MinGW) defines
/// `pthread_mutex_t` as `intptr_t`.
#[cfg(not(unix))]
pub type MutexStorage = isize;

/// C `AssetManager`.
#[repr(C)]
pub struct AssetManager {
    /// `Asset *assets`.
    pub assets: *mut Asset,
    /// `u32 count`.
    pub count: u32,
    /// `u32 capacity`.
    pub capacity: u32,
    /// `VFS *vfs` (opaque here).
    pub vfs: *mut c_void,
    /// `struct ThreadPool *thread_pool` (never set by the C module).
    pub thread_pool: *mut c_void,
    /// `FileWatcher *watcher` (never set by the C module).
    pub watcher: *mut c_void,
    /// `ReloadCallbackEntry *reload_callbacks` (never set by the C module).
    pub reload_callbacks: *mut ReloadCallbackEntry,
    /// `u32 callback_count`.
    pub callback_count: u32,
    /// `u32 callback_capacity`.
    pub callback_capacity: u32,
    /// `LODConfig lod_config`.
    pub lod_config: LODConfig,
    /// `bool lod_enabled`.
    pub lod_enabled: bool,
    /// `AssetInstanceRegistry instance_registry`.
    pub instance_registry: AssetInstanceRegistry,
    /// `World *ecs_world` (opaque here).
    pub ecs_world: *mut c_void,
    /// `pthread_mutex_t mutex`.
    pub mutex: MutexStorage,
}
