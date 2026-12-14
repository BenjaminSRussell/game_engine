//! Unit tests, with in-process stand-ins for the C logger, VFS and instance
//! registry. The C parity driver (`tests/parity/asset_manager_parity_test.c`)
//! checks the exports against the C module itself.

use core::ffi::{c_char, c_int, c_void};
use core::mem::{offset_of, size_of};
use core::ptr;

use engine_math::ffi::{CQuat, CVec3};

use crate::manager::*;
use crate::types::*;

/// A scripted file system: `vfs_open` returns the `TestVfs` itself as the file.
#[repr(C)]
struct TestVfs {
    exists: bool,
    open_ok: bool,
    size: u64,
    short_read: bool,
    fill: u8,
    opens: u32,
    closes: u32,
}

impl TestVfs {
    fn new(size: u64) -> Self {
        Self {
            exists: true,
            open_ok: true,
            size,
            short_read: false,
            fill: 0xAB,
            opens: 0,
            closes: 0,
        }
    }
    fn as_ptr(&mut self) -> *mut c_void {
        ptr::from_mut(self).cast()
    }
}

mod stubs {
    use super::*;

    /// Non-variadic stand-in: the logged text is not checked by unit tests.
    #[unsafe(no_mangle)]
    extern "C" fn unified_logger_log(
        _level: c_int,
        _category: c_int,
        _file: *const c_char,
        _line: c_int,
        _function: *const c_char,
        _format: *const c_char,
    ) {
    }

    #[unsafe(no_mangle)]
    unsafe extern "C" fn vfs_exists(vfs: *mut c_void, _path: *const c_char) -> bool {
        // SAFETY: tests pass a `TestVfs`.
        unsafe { (*vfs.cast::<TestVfs>()).exists }
    }
    #[unsafe(no_mangle)]
    unsafe extern "C" fn vfs_open(
        vfs: *mut c_void,
        _path: *const c_char,
        mode: c_int,
    ) -> *mut c_void {
        assert_eq!(mode, 3, "VFS_MODE_READ_BINARY");
        // SAFETY: tests pass a `TestVfs`.
        let v = unsafe { &mut *vfs.cast::<TestVfs>() };
        if !v.open_ok {
            return ptr::null_mut();
        }
        v.opens += 1;
        vfs
    }
    #[unsafe(no_mangle)]
    unsafe extern "C" fn vfs_close(file: *mut c_void) {
        // SAFETY: the file is a `TestVfs`.
        unsafe { (*file.cast::<TestVfs>()).closes += 1 };
    }
    #[unsafe(no_mangle)]
    unsafe extern "C" fn vfs_read(file: *mut c_void, buffer: *mut c_void, size: u64) -> u64 {
        // SAFETY: the file is a `TestVfs`; `buffer` holds `size` bytes.
        unsafe {
            let v = &*file.cast::<TestVfs>();
            ptr::write_bytes(buffer.cast::<u8>(), v.fill, size as usize);
            if v.short_read {
                size.saturating_sub(1)
            } else {
                size
            }
        }
    }
    #[unsafe(no_mangle)]
    unsafe extern "C" fn vfs_size(file: *mut c_void) -> u64 {
        // SAFETY: the file is a `TestVfs`.
        unsafe { (*file.cast::<TestVfs>()).size }
    }

    #[unsafe(no_mangle)]
    unsafe extern "C" fn asset_instance_registry_init(r: *mut AssetInstanceRegistry, cap: u32) {
        let cap = if cap > 0 { cap } else { 64 };
        // SAFETY: `r` is the manager's registry.
        unsafe {
            (*r).capacity = cap;
            (*r).instances = libc::calloc(cap as usize, size_of::<AssetInstance>()).cast();
            (*r).count = 0;
            (*r).next_id = 1;
        }
    }
    #[unsafe(no_mangle)]
    unsafe extern "C" fn asset_instance_registry_destroy(r: *mut AssetInstanceRegistry) {
        // SAFETY: `r` is the manager's registry.
        unsafe {
            libc::free((*r).instances.cast());
            (*r).instances = ptr::null_mut();
            (*r).count = 0;
            (*r).capacity = 0;
        }
    }
    #[unsafe(no_mangle)]
    unsafe extern "C" fn asset_instance_registry_create(
        r: *mut AssetInstanceRegistry,
        a: *mut Asset,
    ) -> *mut AssetInstance {
        // SAFETY: `r` is the manager's registry; tests stay under capacity.
        unsafe {
            let r = &mut *r;
            if r.count >= r.capacity {
                return ptr::null_mut();
            }
            let inst = r.instances.add(r.count as usize);
            *inst = AssetInstance {
                instance_id: r.next_id,
                source_asset: a,
                entity_id: 0,
                transform_component_id: 0,
                is_active: true,
            };
            r.next_id += 1;
            r.count += 1;
            inst
        }
    }
    #[unsafe(no_mangle)]
    unsafe extern "C" fn asset_instance_registry_destroy_instance(
        r: *mut AssetInstanceRegistry,
        id: u32,
    ) {
        // SAFETY: `r` is the manager's registry.
        unsafe {
            let r = &mut *r;
            for i in 0..r.count as usize {
                if (*r.instances.add(i)).instance_id == id {
                    (*r.instances.add(i)).is_active = false;
                }
            }
        }
    }
    #[unsafe(no_mangle)]
    unsafe extern "C" fn asset_instance_registry_get(
        r: *mut AssetInstanceRegistry,
        id: u32,
    ) -> *mut AssetInstance {
        // SAFETY: `r` is the manager's registry.
        unsafe {
            let r = &*r;
            for i in 0..r.count as usize {
                let p = r.instances.add(i);
                if (*p).instance_id == id && (*p).is_active {
                    return p;
                }
            }
        }
        ptr::null_mut()
    }
    #[unsafe(no_mangle)]
    unsafe extern "C" fn asset_instance_registry_get_instances_for_asset(
        r: *mut AssetInstanceRegistry,
        _asset_id: *const c_char,
        _out: *mut *mut AssetInstance,
        max_count: u32,
    ) -> u32 {
        // SAFETY: `r` is the manager's registry.
        unsafe { (*r).count.min(max_count) }
    }
}

fn cstr(a: &[c_char]) -> String {
    a.iter()
        .take_while(|&&c| c != 0)
        .map(|&c| c as u8 as char)
        .collect()
}

#[test]
fn layout_matches_c() {
    // Measured from the C header with gcc on each target.
    assert_eq!(size_of::<Asset>(), 416);
    assert_eq!(offset_of!(Asset, type_), 384);
    assert_eq!(offset_of!(Asset, data), 392);
    assert_eq!(offset_of!(Asset, size), 400);
    assert_eq!(offset_of!(Asset, loaded), 404);
    assert_eq!(offset_of!(Asset, ref_count), 408);
    assert_eq!(size_of::<LODConfig>(), 28);
    assert_eq!(size_of::<AssetInstanceRegistry>(), 24);
    assert_eq!(offset_of!(AssetManager, vfs), 16);
    assert_eq!(offset_of!(AssetManager, callback_count), 48);
    assert_eq!(offset_of!(AssetManager, lod_config), 56);
    assert_eq!(offset_of!(AssetManager, lod_enabled), 84);
    assert_eq!(offset_of!(AssetManager, instance_registry), 88);
    assert_eq!(offset_of!(AssetManager, ecs_world), 112);
    assert_eq!(offset_of!(AssetManager, mutex), 120);
    #[cfg(all(target_os = "linux", target_env = "gnu", target_arch = "x86_64"))]
    assert_eq!(size_of::<AssetManager>(), 160);
    #[cfg(all(target_os = "linux", target_env = "gnu", target_arch = "aarch64"))]
    assert_eq!(size_of::<AssetManager>(), 168);
    #[cfg(windows)]
    assert_eq!(size_of::<AssetManager>(), 128);
}

#[test]
fn create_load_get_retain_release_destroy() {
    let mut vfs = TestVfs::new(5);
    let world = 0x1234usize as *mut c_void;
    // SAFETY: the stubs above stand in for the C side.
    unsafe {
        let m = asset_manager_create(2, world, vfs.as_ptr());
        assert!(!m.is_null());
        assert_eq!((*m).capacity, 2);
        assert_eq!((*m).count, 0);
        assert_eq!((*m).ecs_world, world);
        assert_eq!((*m).instance_registry.capacity, 2);

        let a = asset_manager_load(m, c"tex".as_ptr(), 1, c"a/b.png".as_ptr());
        assert!(!a.is_null());
        assert_eq!(cstr(&(*a).id), "tex");
        assert_eq!(cstr(&(*a).path), "a/b.png");
        assert_eq!((*a).type_, 1);
        assert_eq!((*a).size, 5);
        assert!((*a).loaded);
        assert_eq!((*a).ref_count, 1);
        assert_eq!(*(*a).data.cast::<u8>().add(4), 0xAB);
        assert_eq!((vfs.opens, vfs.closes), (1, 1));

        // A second load of the same id retains without touching the VFS.
        let again = asset_manager_load(m, c"tex".as_ptr(), 9, c"other".as_ptr());
        assert_eq!(again, a);
        assert_eq!((*a).ref_count, 2);
        assert_eq!(vfs.opens, 1);

        assert_eq!(asset_manager_get(m, c"tex".as_ptr()), a);
        assert!(asset_manager_get(m, c"nope".as_ptr()).is_null());
        assert!(asset_manager_get(m, ptr::null()).is_null());
        assert!(asset_manager_get(ptr::null_mut(), c"tex".as_ptr()).is_null());

        asset_manager_release(a);
        asset_manager_release(a);
        asset_manager_release(a);
        assert_eq!((*a).ref_count, 0, "release stops at zero");
        asset_manager_retain(a);
        assert_eq!((*a).ref_count, 1);
        asset_manager_retain(ptr::null_mut());
        asset_manager_release(ptr::null_mut());

        let assets = (*m).assets;
        let data = (*a).data;
        asset_manager_destroy(m);
        // C leaks these; the test frees them.
        libc::free(data);
        libc::free(assets.cast());
    }
}

#[test]
fn load_failures() {
    let mut vfs = TestVfs::new(3);
    // SAFETY: the stubs above stand in for the C side.
    unsafe {
        assert!(asset_manager_load(ptr::null_mut(), c"x".as_ptr(), 0, c"p".as_ptr()).is_null());
        let no_vfs = asset_manager_create(1, ptr::null_mut(), ptr::null_mut());
        assert!(asset_manager_load(no_vfs, c"x".as_ptr(), 0, c"p".as_ptr()).is_null());
        asset_manager_destroy(no_vfs);

        let m = asset_manager_create(0, ptr::null_mut(), vfs.as_ptr());
        assert!((*m).assets.is_null());
        vfs.exists = false;
        assert!(asset_manager_load(m, c"x".as_ptr(), 0, c"p".as_ptr()).is_null());
        vfs.exists = true;
        vfs.open_ok = false;
        assert!(asset_manager_load(m, c"x".as_ptr(), 0, c"p".as_ptr()).is_null());
        vfs.open_ok = true;
        // Capacity 0: the file is read and closed, then the load fails.
        assert!(asset_manager_load(m, c"x".as_ptr(), 0, c"p".as_ptr()).is_null());
        assert_eq!((vfs.opens, vfs.closes), (1, 1));
        // An allocation that cannot succeed fails after closing the file.
        vfs.size = u64::MAX / 2;
        assert!(asset_manager_load(m, c"x".as_ptr(), 0, c"p".as_ptr()).is_null());
        assert_eq!((vfs.opens, vfs.closes), (2, 2));
        assert_eq!((*m).count, 0);
        asset_manager_destroy(m);
    }
}

#[test]
fn strncpy_truncates_ids_and_paths() {
    let mut vfs = TestVfs::new(0);
    vfs.short_read = true;
    let long_id = [b'i'; 200]
        .iter()
        .chain(b"\0")
        .map(|&b| b as c_char)
        .collect::<Vec<_>>();
    let long_path = [b'p'; 300]
        .iter()
        .chain(b"\0")
        .map(|&b| b as c_char)
        .collect::<Vec<_>>();
    // SAFETY: the stubs above stand in for the C side.
    unsafe {
        let m = asset_manager_create(1, ptr::null_mut(), vfs.as_ptr());
        let a = asset_manager_load(m, long_id.as_ptr(), 2, long_path.as_ptr());
        assert!(!a.is_null());
        assert_eq!(cstr(&(*a).id).len(), 127);
        assert_eq!(cstr(&(*a).path).len(), 255);
        assert_eq!((*a).size, 0);
        let assets = (*m).assets;
        libc::free((*a).data);
        asset_manager_destroy(m);
        libc::free(assets.cast());
    }
}

#[test]
fn register_and_instances() {
    let mut vfs = TestVfs::new(1);
    let mut src = Asset {
        id: [0; 128],
        path: [0; 256],
        type_: 7,
        data: ptr::null_mut(),
        size: 42,
        loaded: true,
        ref_count: 3,
    };
    src.id[0] = b'm' as c_char;
    // SAFETY: the stubs above stand in for the C side.
    unsafe {
        let m = asset_manager_create(1, ptr::null_mut(), vfs.as_ptr());
        asset_manager_register_asset(m, &raw mut src);
        assert_eq!((*m).count, 1);
        let a = asset_manager_get(m, c"m".as_ptr());
        assert_eq!((*a).size, 42);
        assert_eq!((*a).ref_count, 3);
        // Full: not registered.
        asset_manager_register_asset(m, &raw mut src);
        assert_eq!((*m).count, 1);
        asset_manager_register_asset(m, ptr::null_mut());
        asset_manager_register_asset(ptr::null_mut(), &raw mut src);

        let pos = CVec3 {
            e: [1.0, 2.0, 3.0, 0.0],
        };
        let rot = CQuat {
            w: 1.0,
            x: 0.0,
            y: 0.0,
            z: 0.0,
        };
        assert!(asset_manager_create_instance(m, c"none".as_ptr(), pos, rot).is_null());
        assert!(asset_manager_create_instance(m, ptr::null(), pos, rot).is_null());
        assert!(asset_manager_create_instance(ptr::null_mut(), c"m".as_ptr(), pos, rot).is_null());
        let inst = asset_manager_create_instance(m, c"m".as_ptr(), pos, rot);
        assert!(!inst.is_null());
        assert_eq!((*inst).source_asset, a);
        let id = (*inst).instance_id;
        assert_eq!(asset_manager_get_instance(m, id), inst);
        assert_eq!(
            asset_manager_get_instances_for_asset(m, c"m".as_ptr(), ptr::null_mut(), 8),
            1
        );
        asset_manager_destroy_instance(m, id);
        assert!(asset_manager_get_instance(m, id).is_null());
        assert!(asset_manager_get_instance(ptr::null_mut(), id).is_null());
        assert_eq!(
            asset_manager_get_instances_for_asset(
                ptr::null_mut(),
                c"m".as_ptr(),
                ptr::null_mut(),
                8
            ),
            0
        );
        asset_manager_destroy_instance(ptr::null_mut(), id);

        // The stubs leave the manager alone.
        asset_manager_unload(m, c"m".as_ptr());
        asset_manager_preload(m, c"manifest".as_ptr());
        asset_manager_report(m);
        asset_manager_enable_hot_reload(m, c"dir".as_ptr());
        asset_manager_disable_hot_reload(m);
        asset_manager_register_reload_callback(m, c"m".as_ptr(), None, ptr::null_mut());
        asset_manager_reload_asset(m, c"m".as_ptr());
        asset_manager_update(m);
        asset_manager_preload_async(m, c"manifest".as_ptr(), None, ptr::null_mut());
        let cfg = LODConfig {
            distances: [1.0, 2.0, 3.0, 4.0],
            hysteresis: 0.5,
            use_geometric_error: true,
            target_error: 1.0,
        };
        asset_manager_set_lod_config(m, cfg);
        asset_manager_enable_lod(m, true);
        assert!(!(*m).lod_enabled);
        assert_eq!((*m).lod_config.distances, [0.0; 4]);
        assert!(asset_manager_get_mesh_lod(m, c"m".as_ptr(), 0).is_null());
        assert!(asset_manager_get_texture_lod(m, c"m".as_ptr(), 0).is_null());
        assert_eq!((*m).count, 1);
        assert_eq!((*a).ref_count, 3);

        let assets = (*m).assets;
        asset_manager_destroy(m);
        asset_manager_destroy(ptr::null_mut());
        libc::free(assets.cast());
    }
}
