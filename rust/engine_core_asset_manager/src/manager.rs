//! The exported `asset_manager_*` functions.

use core::ffi::{c_char, c_void};
use core::mem::size_of;
use core::ptr;

use engine_math::ffi::{CQuat, CVec3};

use crate::c::{self, VFS_MODE_READ_BINARY, clog};
use crate::types::{
    Asset, AssetInstance, AssetManager, AssetReloadCallback, AssetType, LODConfig, LODLevel,
    LoadingProgressCallback,
};

/// C `strncpy(dst, src, n)`: copies up to `n` bytes, stopping after a NUL,
/// and zero-fills the rest of the `n` bytes. A NULL `src` (where C crashes)
/// copies nothing and zero-fills.
///
/// # Safety
/// `dst` must hold `n` writable bytes; `src`, if not NULL, must be readable up
/// to its NUL or `n` bytes.
unsafe fn strncpy(dst: *mut c_char, src: *const c_char, n: usize) {
    let mut i = 0;
    if !src.is_null() {
        while i < n {
            // SAFETY: `i < n`, within both buffers per the contract.
            let ch = unsafe { *src.add(i) };
            if ch == 0 {
                break;
            }
            // SAFETY: as above.
            unsafe { *dst.add(i) = ch };
            i += 1;
        }
    }
    while i < n {
        // SAFETY: `i < n`.
        unsafe { *dst.add(i) = 0 };
        i += 1;
    }
}

/// `asset_manager_create`: allocates a zeroed manager and, for a nonzero
/// capacity, a zeroed asset array, then initialises the instance registry.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn asset_manager_create(
    initial_capacity: u32,
    ecs_world: *mut c_void,
    vfs: *mut c_void,
) -> *mut AssetManager {
    // SAFETY: plain allocation; the result is checked.
    let manager = unsafe { libc::calloc(1, size_of::<AssetManager>()) }.cast::<AssetManager>();
    if manager.is_null() {
        clog!(
            ERROR,
            c"asset_manager_create",
            c"Failed to allocate AssetManager"
        );
        return ptr::null_mut();
    }
    // SAFETY: `manager` is a fresh zeroed allocation of the right size.
    let m = unsafe { &mut *manager };
    m.capacity = initial_capacity;
    m.count = 0;

    if initial_capacity > 0 {
        // SAFETY: plain allocation; the result is checked.
        m.assets = unsafe { libc::calloc(initial_capacity as usize, size_of::<Asset>()) }.cast();
        if m.assets.is_null() {
            clog!(
                ERROR,
                c"asset_manager_create",
                c"Failed to allocate assets array"
            );
            // SAFETY: `manager` came from `calloc` above.
            unsafe { libc::free(manager.cast()) };
            return ptr::null_mut();
        }
    } else {
        m.assets = ptr::null_mut();
    }

    m.ecs_world = ecs_world;
    m.vfs = vfs;

    // SAFETY: the registry lives inside the live manager.
    unsafe { c::asset_instance_registry_init(&raw mut m.instance_registry, initial_capacity) };

    clog!(
        INFO,
        c"asset_manager_create",
        c"Asset Manager created with capacity %u",
        initial_capacity
    );
    manager
}

/// `asset_manager_destroy`: destroys the instance registry and frees the
/// manager. Like C, it does not free the asset array or the asset data.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn asset_manager_destroy(manager: *mut AssetManager) {
    if !manager.is_null() {
        // SAFETY: the caller passes a manager from `asset_manager_create`.
        unsafe {
            c::asset_instance_registry_destroy(&raw mut (*manager).instance_registry);
            libc::free(manager.cast());
        }
    }
}

/// `asset_manager_load`: returns the already loaded asset with `id` (retained),
/// or reads `path` through the VFS into a new asset slot.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn asset_manager_load(
    manager: *mut AssetManager,
    id: *const c_char,
    type_: AssetType,
    path: *const c_char,
) -> *mut Asset {
    // SAFETY: the caller passes NULL or a live manager.
    if manager.is_null() || unsafe { (*manager).vfs }.is_null() {
        clog!(
            ERROR,
            c"asset_manager_load",
            c"Asset Manager or VFS not initialized"
        );
        return ptr::null_mut();
    }
    // SAFETY: checked non-NULL above.
    let m = unsafe { &mut *manager };

    // SAFETY: `m` is live; `id` is NULL or a C string.
    let existing = unsafe { asset_manager_get(m, id) };
    if !existing.is_null() {
        // SAFETY: `existing` points into the asset array.
        unsafe { asset_manager_retain(existing) };
        return existing;
    }

    // SAFETY: C VFS call with the caller's arguments.
    if !unsafe { c::vfs_exists(m.vfs, path) } {
        clog!(
            ERROR,
            c"asset_manager_load",
            c"Asset load failed: File not found: %s",
            path
        );
        return ptr::null_mut();
    }

    // SAFETY: C VFS call with the caller's arguments.
    let file = unsafe { c::vfs_open(m.vfs, path, VFS_MODE_READ_BINARY) };
    if file.is_null() {
        clog!(
            ERROR,
            c"asset_manager_load",
            c"Asset load failed: Could not open file: %s",
            path
        );
        return ptr::null_mut();
    }

    // SAFETY: `file` is an open VFS file.
    let size = unsafe { c::vfs_size(file) };
    // C passes the u64 to calloc's size_t, truncating on 32-bit targets.
    // SAFETY: plain allocation; the result is checked.
    let data = unsafe { libc::calloc(1, size as usize) };
    if data.is_null() {
        clog!(
            ERROR,
            c"asset_manager_load",
            c"Asset load failed: Memory allocation failed (%llu bytes)",
            size as core::ffi::c_ulonglong
        );
        // SAFETY: `file` is open.
        unsafe { c::vfs_close(file) };
        return ptr::null_mut();
    }

    // SAFETY: `data` holds `size` bytes.
    if unsafe { c::vfs_read(file, data, size) } != size {
        clog!(
            WARN,
            c"asset_manager_load",
            c"Asset load warning: Read fewer bytes than expected"
        );
    }
    // SAFETY: `file` is open.
    unsafe { c::vfs_close(file) };

    if m.count >= m.capacity {
        clog!(
            ERROR,
            c"asset_manager_load",
            c"Asset Manager capacity reached!"
        );
        // SAFETY: `data` came from `calloc` above.
        unsafe { libc::free(data) };
        return ptr::null_mut();
    }

    // SAFETY: `count < capacity`, the length of the asset array.
    let asset = unsafe { m.assets.add(m.count as usize) };
    m.count += 1;
    // SAFETY: `asset` is a valid slot; `id`/`path` are NULL or C strings.
    unsafe {
        let a = &mut *asset;
        strncpy(a.id.as_mut_ptr(), id, a.id.len() - 1);
        strncpy(a.path.as_mut_ptr(), path, a.path.len() - 1);
        a.type_ = type_;
        a.data = data;
        a.size = size as u32;
        a.loaded = true;
        a.ref_count = 1;
    }

    // SAFETY: `asset` is valid; `id` is passed through as C does.
    let asset_size = unsafe { (*asset).size };
    clog!(
        INFO,
        c"asset_manager_load",
        c"Asset loaded: %s (Type: %d, Size: %u)",
        id,
        type_,
        asset_size
    );
    asset
}

/// `asset_manager_get`: linear search by id (`strcmp`).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn asset_manager_get(
    manager: *mut AssetManager,
    id: *const c_char,
) -> *mut Asset {
    if manager.is_null() || id.is_null() {
        return ptr::null_mut();
    }
    // SAFETY: the caller passes a live manager.
    let m = unsafe { &*manager };
    for i in 0..m.count as usize {
        // SAFETY: `i < count <= capacity`. `strcmp` on the slot's id reads
        // past the 128 bytes into `path` when a registered id has no NUL,
        // exactly as C does.
        unsafe {
            let a = m.assets.add(i);
            if libc::strcmp((*a).id.as_ptr(), id) == 0 {
                return a;
            }
        }
    }
    ptr::null_mut()
}

/// `asset_manager_unload`: a stub in C; does nothing.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn asset_manager_unload(_manager: *mut AssetManager, _id: *const c_char) {}

/// `asset_manager_retain`: increments the reference count (wrapping, as C's
/// unsigned arithmetic does).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn asset_manager_retain(asset: *mut Asset) {
    if !asset.is_null() {
        // SAFETY: the caller passes NULL or a live asset.
        unsafe { (*asset).ref_count = (*asset).ref_count.wrapping_add(1) };
    }
}

/// `asset_manager_release`: decrements a nonzero reference count. Nothing is
/// unloaded at zero.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn asset_manager_release(asset: *mut Asset) {
    // SAFETY: the caller passes NULL or a live asset.
    unsafe {
        if !asset.is_null() && (*asset).ref_count > 0 {
            (*asset).ref_count -= 1;
        }
    }
}

/// `asset_manager_register_asset`: copies `*asset` into the next free slot.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn asset_manager_register_asset(
    manager: *mut AssetManager,
    asset: *mut Asset,
) {
    if manager.is_null() || asset.is_null() {
        return;
    }
    // SAFETY: both checked non-NULL; the caller passes live objects.
    unsafe {
        let m = &mut *manager;
        if m.count < m.capacity {
            *m.assets.add(m.count as usize) = *asset;
            m.count += 1;
            clog!(
                INFO,
                c"asset_manager_register_asset",
                c"Registered asset: %s (Type: %d)",
                (*asset).id.as_ptr(),
                (*asset).type_
            );
        } else {
            clog!(
                ERROR,
                c"asset_manager_register_asset",
                c"Asset Manager capacity reached, cannot register asset: %s",
                (*asset).id.as_ptr()
            );
        }
    }
}

/// `asset_manager_preload`: a stub in C; does nothing.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn asset_manager_preload(
    _manager: *mut AssetManager,
    _manifest_path: *const c_char,
) {
}

/// `asset_manager_report`: a stub in C; does nothing.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn asset_manager_report(_manager: *mut AssetManager) {}

/// `asset_manager_enable_hot_reload`: a stub in C; does nothing.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn asset_manager_enable_hot_reload(
    _manager: *mut AssetManager,
    _watch_path: *const c_char,
) {
}

/// `asset_manager_disable_hot_reload`: a stub in C; does nothing.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn asset_manager_disable_hot_reload(_manager: *mut AssetManager) {}

/// `asset_manager_register_reload_callback`: a stub in C; does nothing.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn asset_manager_register_reload_callback(
    _manager: *mut AssetManager,
    _asset_id: *const c_char,
    _callback: AssetReloadCallback,
    _user_data: *mut c_void,
) {
}

/// `asset_manager_reload_asset`: a stub in C; does nothing.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn asset_manager_reload_asset(
    _manager: *mut AssetManager,
    _asset_id: *const c_char,
) {
}

/// `asset_manager_update`: a stub in C; does nothing.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn asset_manager_update(_manager: *mut AssetManager) {}

/// `asset_manager_preload_async`: a stub in C; does nothing (the callback is
/// never called).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn asset_manager_preload_async(
    _manager: *mut AssetManager,
    _manifest_path: *const c_char,
    _callback: LoadingProgressCallback,
    _user_data: *mut c_void,
) {
}

/// `asset_manager_set_lod_config`: a stub in C; the config is not stored.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn asset_manager_set_lod_config(
    _manager: *mut AssetManager,
    _config: LODConfig,
) {
}

/// `asset_manager_enable_lod`: a stub in C; `lod_enabled` is not changed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn asset_manager_enable_lod(_manager: *mut AssetManager, _enabled: bool) {}

/// `asset_manager_get_mesh_lod`: a stub in C; always NULL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn asset_manager_get_mesh_lod(
    _manager: *mut AssetManager,
    _id: *const c_char,
    _level: LODLevel,
) -> *mut Asset {
    ptr::null_mut()
}

/// `asset_manager_get_texture_lod`: a stub in C; always NULL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn asset_manager_get_texture_lod(
    _manager: *mut AssetManager,
    _id: *const c_char,
    _mip_level: u32,
) -> *mut Asset {
    ptr::null_mut()
}

/// `asset_manager_create_instance`: creates a registry instance for the asset
/// with `asset_id`. The transform is ignored, as in C (no ECS entity yet).
// `CVec3` carries `__m128` / `float32x4_t`, which the lint calls FFI-unsafe,
// but it mirrors the C union exactly; that is what fixes the calling convention.
#[allow(improper_ctypes_definitions)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn asset_manager_create_instance(
    manager: *mut AssetManager,
    asset_id: *const c_char,
    _position: CVec3,
    _rotation: CQuat,
) -> *mut AssetInstance {
    if manager.is_null() || asset_id.is_null() {
        return ptr::null_mut();
    }
    // SAFETY: the caller passes a live manager and a C string.
    let asset = unsafe { asset_manager_get(manager, asset_id) };
    if asset.is_null() {
        clog!(
            WARN,
            c"asset_manager_create_instance",
            c"Cannot create instance: Asset '%s' not found",
            asset_id
        );
        return ptr::null_mut();
    }
    // SAFETY: the registry lives inside the live manager.
    unsafe { c::asset_instance_registry_create(&raw mut (*manager).instance_registry, asset) }
}

/// `asset_manager_destroy_instance`: forwards to the registry.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn asset_manager_destroy_instance(
    manager: *mut AssetManager,
    instance_id: u32,
) {
    if manager.is_null() {
        return;
    }
    // SAFETY: the registry lives inside the live manager.
    unsafe {
        c::asset_instance_registry_destroy_instance(
            &raw mut (*manager).instance_registry,
            instance_id,
        );
    }
}

/// `asset_manager_get_instance`: forwards to the registry.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn asset_manager_get_instance(
    manager: *mut AssetManager,
    instance_id: u32,
) -> *mut AssetInstance {
    if manager.is_null() {
        return ptr::null_mut();
    }
    // SAFETY: the registry lives inside the live manager.
    unsafe { c::asset_instance_registry_get(&raw mut (*manager).instance_registry, instance_id) }
}

/// `asset_manager_get_instances_for_asset`: forwards to the registry.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn asset_manager_get_instances_for_asset(
    manager: *mut AssetManager,
    asset_id: *const c_char,
    out_instances: *mut *mut AssetInstance,
    max_count: u32,
) -> u32 {
    if manager.is_null() {
        return 0;
    }
    // SAFETY: the registry lives inside the live manager; the rest is the
    // caller's.
    unsafe {
        c::asset_instance_registry_get_instances_for_asset(
            &raw mut (*manager).instance_registry,
            asset_id,
            out_instances,
            max_count,
        )
    }
}
