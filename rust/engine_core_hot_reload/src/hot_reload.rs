//! `src/engine/core/hot_reload.c`, ported.
//!
//! One process-wide system: a config, a `modules` map and a `states` map,
//! both `hashmap_create(16, sizeof(char *), sizeof(void *), str_hash,
//! str_equals)`. The maps are used exactly as C uses them, and that use is
//! odd, so it is kept on purpose:
//! - the key passed to `hashmap_insert` / `hashmap_get` is the caller's
//!   string itself, not a pointer to it, so the map copies the first 8 bytes
//!   of the string's text as the key (and reads 8 bytes from the caller's
//!   buffer, whatever the string's length);
//! - the value passed is the module or state pointer itself, so the map
//!   copies the first 8 bytes of the `HotReloadModule` / `ReloadState`, which
//!   is its `name` / `id` pointer.
//!
//! # Intentional divergences (each is undefined behaviour in C)
//!
//! - `hot_reload_save_state` on a path already saved: C reads the map's
//!   8-byte value as a whole `ReloadState`, frees the bytes past its end as
//!   `data`, then frees the map's own value block (a later insert writes into
//!   freed memory). `hot_reload_restore_state` on a saved path reads `data`
//!   from past the same 8-byte block, so in C every restore hit reads garbage
//!   and in practice crashes. The port keeps every `ReloadState` it creates
//!   in a side table, found through the `id` pointer the map holds, so a
//!   second save frees the previous state properly and a restore copies the
//!   saved bytes back, as the header intends.
//! - `hot_reload_shutdown` leaves the destroyed maps' pointers in place in
//!   C, so a later register/save/restore before the next init touches freed
//!   memory. The port sets them to NULL (the map calls then do nothing, as
//!   before the first init) and frees the saved states, which nothing else
//!   can reach. Modules are not freed: callers still hold them, as in C.
//! - A NULL `module_name` (register) or `module_path` (save) is passed to
//!   `strdup` in C, which crashes. The port stores NULL for the name and
//!   returns `false` from save without storing anything.
//! - `hot_reload_save_state` with NULL `state_data` and a non-zero size
//!   makes C `memcpy` from NULL. The port leaves the new state's bytes
//!   uninitialised instead.

use crate::c::clog;
use crate::os::{self, TimeT};
use core::ffi::{c_char, c_void};
use core::ptr;
use engine_core_hashmap::hashmap::{
    HashMap, hashmap_create, hashmap_destroy, hashmap_get, hashmap_insert,
};
use std::sync::{Mutex, MutexGuard};

/// `HotReloadConfig`.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct HotReloadConfig {
    /// Code hot reload (checked by `hot_reload_update`).
    pub enable_code_hot_reload: bool,
    /// Asset hot reload (stored, unused).
    pub enable_asset_hot_reload: bool,
    /// Directory to watch (stored, unused).
    pub watch_path: *const c_char,
}

/// `ReloadState`.
#[repr(C)]
#[derive(Debug)]
pub struct ReloadState {
    /// Copy of the module path.
    pub id: *const c_char,
    /// `size` saved bytes.
    pub data: *mut c_void,
    /// Number of saved bytes.
    pub size: usize,
}

/// `HotReloadModule` (opaque in the header; the layout matches the C file,
/// whose first field is what the `modules` map stores).
#[repr(C)]
#[derive(Debug)]
pub struct HotReloadModule {
    /// Copy of the module name.
    pub name: *mut c_char,
    /// Copy of the library path.
    pub path: *mut c_char,
    /// `dlopen` handle, NULL after a failed reload.
    pub handle: *mut c_void,
    /// Library `st_mtime` when last loaded.
    pub last_modified: TimeT,
}

struct System {
    config: HotReloadConfig,
    modules: *mut HashMap,
    states: *mut HashMap,
    initialized: bool,
    /// Every live `ReloadState` this port created (see the module docs).
    saved: Vec<*mut ReloadState>,
}

// SAFETY: the raw pointers are only used under the mutex.
unsafe impl Send for System {}

static G: Mutex<System> = Mutex::new(System {
    config: HotReloadConfig {
        enable_code_hot_reload: false,
        enable_asset_hot_reload: false,
        watch_path: ptr::null(),
    },
    modules: ptr::null_mut(),
    states: ptr::null_mut(),
    initialized: false,
    saved: Vec::new(),
});

fn sys() -> MutexGuard<'static, System> {
    G.lock().unwrap_or_else(|e| e.into_inner())
}

/// `str_hash`: djb2 over the C string, `char` widened as the C compiler
/// does (signed on x86, unsigned on Linux arm64).
pub(crate) unsafe extern "C" fn str_hash(key: *const c_void) -> u32 {
    let mut s = key.cast::<c_char>();
    let mut hash: u32 = 5381;
    loop {
        // SAFETY: the map passes a key it was given or stored.
        let c = unsafe { *s };
        if c == 0 {
            return hash;
        }
        hash = (hash << 5).wrapping_add(hash).wrapping_add(c as i32 as u32);
        // SAFETY: not past the terminator yet.
        s = unsafe { s.add(1) };
    }
}

/// `str_equals`: `strcmp(a, b) == 0` (same bytes read as C).
unsafe extern "C" fn str_equals(a: *const c_void, b: *const c_void) -> bool {
    // SAFETY: as C.
    unsafe { libc::strcmp(a.cast(), b.cast()) == 0 }
}

/// `strdup` with `malloc`; NULL for NULL.
unsafe fn c_strdup(s: *const c_char) -> *mut c_char {
    if s.is_null() {
        return ptr::null_mut();
    }
    // SAFETY: `s` is a C string.
    let len = unsafe { libc::strlen(s) } + 1;
    // SAFETY: plain allocation.
    let p = unsafe { libc::malloc(len) }.cast::<c_char>();
    if !p.is_null() {
        // SAFETY: both blocks hold `len` bytes.
        unsafe { ptr::copy_nonoverlapping(s, p, len) };
    }
    p
}

/// Frees one `ReloadState` this port made.
unsafe fn free_state(state: *mut ReloadState) {
    // SAFETY: `state` came from `Box::into_raw` in save; id and data from malloc.
    unsafe {
        let st = Box::from_raw(state);
        libc::free(st.data);
        libc::free(st.id.cast_mut().cast());
    }
}

/// `hot_reload_init`.
#[unsafe(no_mangle)]
pub extern "C" fn hot_reload_init(config: HotReloadConfig) -> bool {
    let mut g = sys();
    if g.initialized {
        return true;
    }
    g.config = config;
    let ptr_size = size_of::<*const c_void>() as u32;
    // SAFETY: valid callbacks and sizes.
    unsafe {
        g.modules = hashmap_create(16, ptr_size, ptr_size, Some(str_hash), Some(str_equals));
        g.states = hashmap_create(16, ptr_size, ptr_size, Some(str_hash), Some(str_equals));
    }
    g.initialized = true;
    drop(g);
    clog!(
        INFO,
        LOG_CAT_GENERAL,
        c"hot_reload_init",
        c"Hot Reload System initialized"
    );
    true
}

/// `hot_reload_shutdown`.
#[unsafe(no_mangle)]
pub extern "C" fn hot_reload_shutdown() {
    let mut g = sys();
    if !g.initialized {
        return;
    }
    // SAFETY: both maps came from `hashmap_create` in init.
    unsafe {
        hashmap_destroy(g.modules);
        hashmap_destroy(g.states);
    }
    g.modules = ptr::null_mut();
    g.states = ptr::null_mut();
    for state in std::mem::take(&mut g.saved) {
        // SAFETY: each entry is live and only listed once.
        unsafe { free_state(state) };
    }
    g.initialized = false;
}

/// `hot_reload_update`: does nothing (C only checks the flag).
#[unsafe(no_mangle)]
pub extern "C" fn hot_reload_update() {
    // C returns early when the flag is off; otherwise its body is only a
    // comment ("Iterate and check logic"), so both paths do nothing.
    let _enabled = sys().config.enable_code_hot_reload;
}

/// `hot_reload_register_module`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn hot_reload_register_module(
    module_name: *const c_char,
    library_path: *const c_char,
) -> *mut HotReloadModule {
    // SAFETY: forwarded as C does.
    let mod_time = unsafe { os::file_mtime(library_path) };
    if mod_time == 0 {
        clog!(
            ERROR,
            LOG_CAT_IO,
            c"hot_reload_register_module",
            c"Failed to find module library: %s",
            library_path
        );
        return ptr::null_mut();
    }

    // SAFETY: as C.
    let handle = unsafe { os::dlopen(library_path, os::RTLD_NOW) };
    if handle.is_null() {
        // SAFETY: as C.
        let err = unsafe { os::dlerror() };
        clog!(
            ERROR,
            LOG_CAT_IO,
            c"hot_reload_register_module",
            c"Failed to load module: %s (Error: %s)",
            library_path,
            err
        );
        return ptr::null_mut();
    }

    // SAFETY: C strings (or NULL name, see the module docs).
    let module = Box::into_raw(Box::new(HotReloadModule {
        name: unsafe { c_strdup(module_name) },
        path: unsafe { c_strdup(library_path) },
        handle,
        last_modified: mod_time,
    }));

    let modules = sys().modules;
    // SAFETY: the map (or NULL) and the arguments C passes.
    unsafe { hashmap_insert(modules, module_name.cast(), module.cast()) };
    clog!(
        INFO,
        LOG_CAT_GENERAL,
        c"hot_reload_register_module",
        c"Registered hot-reload module: %s",
        module_name
    );
    module
}

/// `hot_reload_check_module`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn hot_reload_check_module(module: *mut HotReloadModule) -> bool {
    if module.is_null() {
        return false;
    }
    // SAFETY: a module from register.
    let m = unsafe { &mut *module };
    // SAFETY: as C.
    let current = unsafe { os::file_mtime(m.path) };
    if current > m.last_modified {
        clog!(
            INFO,
            LOG_CAT_GENERAL,
            c"hot_reload_check_module",
            c"Detected change in module: %s, reloading...",
            m.name
        );
        if !m.handle.is_null() {
            // SAFETY: a handle from dlopen.
            unsafe { os::dlclose(m.handle) };
        }
        // SAFETY: plain call.
        unsafe { os::usleep(100_000) };

        // SAFETY: as C.
        let new_handle = unsafe { os::dlopen(m.path, os::RTLD_NOW) };
        if !new_handle.is_null() {
            m.handle = new_handle;
            m.last_modified = current;
            clog!(
                INFO,
                LOG_CAT_GENERAL,
                c"hot_reload_check_module",
                c"Module %s reloaded successfully",
                m.name
            );
            return true;
        }
        // SAFETY: as C.
        let err = unsafe { os::dlerror() };
        clog!(
            ERROR,
            LOG_CAT_IO,
            c"hot_reload_check_module",
            c"Failed to reload module %s: %s",
            m.name,
            err
        );
        m.handle = ptr::null_mut();
    }
    false
}

/// `hot_reload_get_symbol`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn hot_reload_get_symbol(
    module: *mut HotReloadModule,
    symbol_name: *const c_char,
) -> *mut c_void {
    // SAFETY: a module from register, or NULL.
    if module.is_null() || unsafe { (*module).handle }.is_null() {
        return ptr::null_mut();
    }
    // SAFETY: as C.
    unsafe { os::dlsym((*module).handle, symbol_name) }
}

/// Finds the saved state the `states` map's value block points at (its
/// first 8 bytes are the state's `id` pointer).
unsafe fn find_state(g: &System, value: *mut c_void) -> Option<usize> {
    if value.is_null() {
        return None;
    }
    // SAFETY: the map's value block holds one pointer.
    let id = unsafe { value.cast::<*const c_char>().read_unaligned() };
    // SAFETY: every listed state is live.
    g.saved.iter().position(|&s| unsafe { (*s).id } == id)
}

/// `hot_reload_save_state`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn hot_reload_save_state(
    module_path: *const c_char,
    state_data: *mut c_void,
    state_size: usize,
) -> bool {
    if module_path.is_null() {
        return false;
    }
    let mut g = sys();
    // SAFETY: the map (or NULL) and a C string.
    let old = unsafe { hashmap_get(g.states, module_path.cast()) };
    // SAFETY: `old` is the map's value block or NULL.
    if let Some(i) = unsafe { find_state(&g, old) } {
        let state = g.saved.swap_remove(i);
        // SAFETY: listed, so live; now unlisted.
        unsafe { free_state(state) };
    }

    // SAFETY: plain allocation and copies of caller memory, as C.
    let state = unsafe {
        let data = libc::malloc(state_size);
        if !state_data.is_null() && !data.is_null() {
            ptr::copy_nonoverlapping(state_data.cast::<u8>(), data.cast::<u8>(), state_size);
        }
        Box::into_raw(Box::new(ReloadState {
            id: c_strdup(module_path),
            size: state_size,
            data,
        }))
    };
    g.saved.push(state);
    // SAFETY: as C: the key is the path text, the value the state's first 8 bytes.
    unsafe { hashmap_insert(g.states, module_path.cast(), state.cast()) };
    true
}

/// `hot_reload_restore_state`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn hot_reload_restore_state(
    module_path: *const c_char,
    state_data: *mut c_void,
    state_size: usize,
) -> bool {
    let g = sys();
    // SAFETY: the map (or NULL) and the key C passes.
    let value = unsafe { hashmap_get(g.states, module_path.cast()) };
    // SAFETY: the map's value block or NULL.
    let Some(i) = (unsafe { find_state(&g, value) }) else {
        return false;
    };
    // SAFETY: listed, so live.
    let state = unsafe { &*g.saved[i] };
    if !state_data.is_null() && !state.data.is_null() {
        // SAFETY: both blocks hold at least the smaller size.
        unsafe {
            ptr::copy_nonoverlapping(
                state.data.cast::<u8>(),
                state_data.cast::<u8>(),
                state_size.min(state.size),
            );
        }
        return true;
    }
    false
}
