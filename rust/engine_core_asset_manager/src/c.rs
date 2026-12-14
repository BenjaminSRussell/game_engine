//! The C functions this crate calls: the unified logger, the VFS and the
//! asset instance registry. They stay in C.

use core::ffi::{c_char, c_int, c_void};

use crate::types::{Asset, AssetInstance, AssetInstanceRegistry};

unsafe extern "C" {
    /// `core/logging/unified_logger.h`.
    pub(crate) fn unified_logger_log(
        level: c_int,
        category: c_int,
        file: *const c_char,
        line: c_int,
        function: *const c_char,
        format: *const c_char,
        ...
    );

    /// `core/resource/vfs/vfs.h`.
    pub(crate) fn vfs_exists(vfs: *mut c_void, path: *const c_char) -> bool;
    /// `core/resource/vfs/vfs.h`.
    pub(crate) fn vfs_open(vfs: *mut c_void, path: *const c_char, mode: c_int) -> *mut c_void;
    /// `core/resource/vfs/vfs.h`.
    pub(crate) fn vfs_close(file: *mut c_void);
    /// `core/resource/vfs/vfs.h`.
    pub(crate) fn vfs_read(file: *mut c_void, buffer: *mut c_void, size: u64) -> u64;
    /// `core/resource/vfs/vfs.h`.
    pub(crate) fn vfs_size(file: *mut c_void) -> u64;

    /// `core/resource/asset_instance.h`.
    pub(crate) fn asset_instance_registry_init(
        registry: *mut AssetInstanceRegistry,
        initial_capacity: u32,
    );
    /// `core/resource/asset_instance.h`.
    pub(crate) fn asset_instance_registry_destroy(registry: *mut AssetInstanceRegistry);
    /// `core/resource/asset_instance.h`.
    pub(crate) fn asset_instance_registry_create(
        registry: *mut AssetInstanceRegistry,
        source_asset: *mut Asset,
    ) -> *mut AssetInstance;
    /// `core/resource/asset_instance.h`.
    pub(crate) fn asset_instance_registry_destroy_instance(
        registry: *mut AssetInstanceRegistry,
        instance_id: u32,
    );
    /// `core/resource/asset_instance.h`.
    pub(crate) fn asset_instance_registry_get(
        registry: *mut AssetInstanceRegistry,
        instance_id: u32,
    ) -> *mut AssetInstance;
    /// `core/resource/asset_instance.h`.
    pub(crate) fn asset_instance_registry_get_instances_for_asset(
        registry: *mut AssetInstanceRegistry,
        asset_id: *const c_char,
        out_instances: *mut *mut AssetInstance,
        max_count: u32,
    ) -> u32;
}

/// `VFS_MODE_READ_BINARY`.
pub(crate) const VFS_MODE_READ_BINARY: c_int = 3;

/// `LOG_LEVEL_INFO`.
pub(crate) const INFO: c_int = 2;
/// `LOG_LEVEL_WARN`.
pub(crate) const WARN: c_int = 3;
/// `LOG_LEVEL_ERROR`.
pub(crate) const ERROR: c_int = 4;
/// `LOG_CAT_GENERAL`: the plain `LOG_*` macros.
pub(crate) const LOG_CAT_GENERAL: c_int = 0;

/// Logs through the C unified logger with `LOG_CAT_GENERAL`, passing the C
/// function name the way C's `__func__` would.
macro_rules! clog {
    ($level:ident, $func:literal, $fmt:literal $(, $arg:expr)* $(,)?) => {{
        // SAFETY: the format, file and function strings are NUL-terminated,
        // and the arguments match the format's conversions.
        #[allow(unused_unsafe)]
        unsafe {
            $crate::c::unified_logger_log(
                $crate::c::$level,
                $crate::c::LOG_CAT_GENERAL,
                concat!(file!(), "\0").as_ptr().cast(),
                line!() as core::ffi::c_int,
                $func.as_ptr(),
                $fmt.as_ptr()
                $(, $arg)*
            )
        }
    }};
}
pub(crate) use clog;
