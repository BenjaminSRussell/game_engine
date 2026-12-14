//! The registry state and the exported `subsystem_registry_*` functions.
//!
//! The state is one process-wide table, like `static SubsystemEntry
//! g_subsystems[64]` and `g_subsystem_count` in C. The create, initialize,
//! tick, shutdown and destroy callbacks may call back into any
//! `subsystem_registry_*` function, so the table is only ever touched through
//! raw pointers, with no reference held across a call out to C. Each loop
//! re-reads the count and recomputes the entry address on every iteration,
//! exactly as the C loops do.

use core::cell::UnsafeCell;
use core::ffi::{CStr, c_char};
use core::ptr;

use crate::c::clog;

/// `MAX_SUBSYSTEMS`.
pub const MAX_SUBSYSTEMS: usize = 64;

/// `EngineConfig` (`core/initialization/public/engine_init.h`). The registry
/// only passes the pointer through to each subsystem's `initialize`, so the
/// type is opaque here.
#[repr(C)]
pub struct EngineConfig {
    _opaque: [u8; 0],
}

/// `ISubsystemVTable`: the lifecycle callbacks of one subsystem. Any entry
/// may be NULL.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ISubsystemVTable {
    /// `bool (*initialize)(ISubsystem *self, const EngineConfig *config)`.
    pub initialize:
        Option<unsafe extern "C" fn(this: *mut ISubsystem, config: *const EngineConfig) -> bool>,
    /// `void (*tick)(ISubsystem *self, float delta_time)`.
    pub tick: Option<unsafe extern "C" fn(this: *mut ISubsystem, delta_time: f32)>,
    /// `void (*shutdown)(ISubsystem *self)`.
    pub shutdown: Option<unsafe extern "C" fn(this: *mut ISubsystem)>,
    /// `void (*destroy)(ISubsystem *self)`.
    pub destroy: Option<unsafe extern "C" fn(this: *mut ISubsystem)>,
}

/// `ISubsystem`: the base every subsystem instance starts with.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ISubsystem {
    /// `const ISubsystemVTable *vtable` (may be NULL).
    pub vtable: *const ISubsystemVTable,
    /// `const char *name`: set by `subsystem_registry_initialize_all` to the
    /// descriptor's name pointer.
    pub name: *const c_char,
    /// `uint32_t id`: set by `subsystem_registry_initialize_all` to the
    /// entry's index after sorting.
    pub id: u32,
}

/// `SubsystemDescriptor`: what `subsystem_registry_register` copies.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct SubsystemDescriptor {
    /// `const char *name`; the pointer is stored, not the text.
    pub name: *const c_char,
    /// `const char **dependencies` (stored, never read).
    pub dependencies: *const *const c_char,
    /// `uint32_t dependency_count` (stored, never read).
    pub dependency_count: u32,
    /// `int32_t priority`: higher initializes first.
    pub priority: i32,
    /// `ISubsystem *(*create_func)(void)`.
    pub create_func: Option<unsafe extern "C" fn() -> *mut ISubsystem>,
}

/// `SubsystemEntry`, without the C `registered` flag, which is set to true
/// on registration and never read.
#[derive(Clone, Copy)]
pub(crate) struct SubsystemEntry {
    pub(crate) descriptor: SubsystemDescriptor,
    pub(crate) instance: *mut ISubsystem,
    pub(crate) initialized: bool,
}

impl SubsystemEntry {
    /// A zeroed entry, as the C static starts.
    const ZERO: Self = Self {
        descriptor: SubsystemDescriptor {
            name: ptr::null(),
            dependencies: ptr::null(),
            dependency_count: 0,
            priority: 0,
            create_func: None,
        },
        instance: ptr::null_mut(),
        initialized: false,
    };
}

/// `g_subsystems` and `g_subsystem_count`.
pub(crate) struct Registry {
    pub(crate) entries: [SubsystemEntry; MAX_SUBSYSTEMS],
    pub(crate) count: u32,
}

/// Holder for the process-wide table.
struct Global(UnsafeCell<Registry>);

// SAFETY: the C API is single-threaded; callers serialize access, as they
// must for the C original.
unsafe impl Sync for Global {}

static G_REGISTRY: Global = Global(UnsafeCell::new(Registry {
    entries: [SubsystemEntry::ZERO; MAX_SUBSYSTEMS],
    count: 0,
}));

/// Raw pointer to the table.
pub(crate) fn state() -> *mut Registry {
    G_REGISTRY.0.get()
}

/// Raw pointer to entry `i` (which must be below `MAX_SUBSYSTEMS`).
///
/// # Safety
/// No reference to the table may be live.
unsafe fn entry_at(i: usize) -> *mut SubsystemEntry {
    // SAFETY: `i` is in bounds (callers only pass indices below the count,
    // which never exceeds MAX_SUBSYSTEMS); no reference is created.
    unsafe {
        (&raw mut (*state()).entries)
            .cast::<SubsystemEntry>()
            .add(i)
    }
}

/// Empties the table (tests only; C has no reset).
#[cfg(test)]
pub(crate) fn reset() {
    // SAFETY: tests serialize access to the registry.
    unsafe {
        let reg = state();
        (*reg).entries = [SubsystemEntry::ZERO; MAX_SUBSYSTEMS];
        (*reg).count = 0;
    }
}

/// `subsystem_registry_register`: appends a copy of `descriptor` (with no
/// instance yet). Fails on a NULL descriptor, name or create function, or
/// when 64 subsystems are registered.
///
/// C quirk kept: the duplicate check goes through `subsystem_registry_get`,
/// which returns the *instance*, so a name is only seen as a duplicate once
/// it has been created by `subsystem_registry_initialize_all`. Before that
/// the same name can be registered again (and takes another slot). A
/// detected duplicate logs a warning and returns true.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn subsystem_registry_register(
    descriptor: *const SubsystemDescriptor,
) -> bool {
    // SAFETY: the caller passes NULL or a valid descriptor.
    let Some(d) = (unsafe { descriptor.as_ref() }).copied() else {
        clog!(
            ERROR,
            c"subsystem_registry_register",
            c"Invalid subsystem descriptor"
        );
        return false;
    };
    if d.name.is_null() || d.create_func.is_none() {
        clog!(
            ERROR,
            c"subsystem_registry_register",
            c"Invalid subsystem descriptor"
        );
        return false;
    }

    let reg = state();
    // SAFETY: plain read of the count; no reference is held.
    if unsafe { (*reg).count } as usize >= MAX_SUBSYSTEMS {
        clog!(
            ERROR,
            c"subsystem_registry_register",
            c"Max subsystems reached"
        );
        return false;
    }

    // SAFETY: `d.name` is a NUL-terminated string (non-NULL, checked above).
    if !unsafe { subsystem_registry_get(d.name) }.is_null() {
        clog!(
            WARN,
            c"subsystem_registry_register",
            c"Subsystem %s already registered",
            d.name
        );
        return true;
    }

    // SAFETY: the count is below MAX_SUBSYSTEMS (checked above, and nothing
    // ran in between that could change it); no reference is held.
    unsafe {
        let i = (*reg).count;
        (*reg).count = i + 1;
        *entry_at(i as usize) = SubsystemEntry {
            descriptor: d,
            instance: ptr::null_mut(),
            initialized: false,
        };
    }

    clog!(
        INFO,
        c"subsystem_registry_register",
        c"Registered subsystem: %s",
        d.name
    );
    true
}

/// `sort_subsystems`: bubble sort by priority, highest first. Equal
/// priorities keep their order (the comparison is strict).
///
/// With no subsystems registered, C computes `g_subsystem_count - 1` in
/// `uint32_t` (4294967295) and walks far past the 64-entry array (undefined
/// behaviour, in practice a crash or a corrupted neighbour). The port does
/// nothing in that case.
///
/// # Safety
/// No reference to the table may be live.
unsafe fn sort_subsystems() {
    // SAFETY: the sort calls nothing outside this function, so this is the
    // only access to the table while the reference lives.
    let reg = unsafe { &mut *state() };
    let count = reg.count;
    if count == 0 {
        return;
    }
    for i in 0..count - 1 {
        for j in 0..count - i - 1 {
            let (j, k) = (j as usize, j as usize + 1);
            if reg.entries[j].descriptor.priority < reg.entries[k].descriptor.priority {
                reg.entries.swap(j, k);
            }
        }
    }
}

/// `subsystem_registry_initialize_all`: sorts by priority, then for each
/// entry in order creates the instance, sets its `name` and `id`, and calls
/// its `initialize` (when the vtable and the callback are non-NULL). Stops
/// and returns false at the first NULL instance or failed `initialize`;
/// entries before it stay initialized.
///
/// C behaviour kept: every entry is created again on each call, including
/// ones already initialized (the old instance is overwritten, not
/// destroyed); entries registered by a callback during the loop are picked
/// up by the same loop, unsorted; an instance whose `initialize` failed stays
/// in the table (so `subsystem_registry_get` returns it) and the initialized
/// flag is left as it was: false for a fresh entry (never ticked or shut
/// down), but still true if an earlier pass initialized the entry, in which
/// case the failed instance is ticked and shut down like a working one.
///
/// # Safety
/// `config` is passed through untouched. Every registered create function
/// must return NULL or a valid instance whose vtable is NULL or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn subsystem_registry_initialize_all(config: *const EngineConfig) -> bool {
    // SAFETY: no reference to the table is live here.
    unsafe { sort_subsystems() };

    let reg = state();
    clog!(
        INFO,
        c"subsystem_registry_initialize_all",
        c"Initializing %d subsystems...",
        // SAFETY: plain read.
        unsafe { (*reg).count }
    );

    let mut i: u32 = 0;
    // SAFETY (whole loop): the count is re-read each iteration and never
    // exceeds MAX_SUBSYSTEMS; entries and instances are accessed through raw
    // pointers only, so callbacks may re-enter the registry; instances are
    // valid per the function contract.
    unsafe {
        while i < (*reg).count {
            let entry = entry_at(i as usize);

            clog!(
                INFO,
                c"subsystem_registry_initialize_all",
                c"Creating subsystem: %s",
                (*entry).descriptor.name
            );
            // Registration rejects a NULL create function, so it is never
            // NULL here; treat it as a failed create if it were.
            let instance = match (*entry).descriptor.create_func {
                Some(create) => create(),
                None => ptr::null_mut(),
            };
            (*entry).instance = instance;
            if (*entry).instance.is_null() {
                clog!(
                    FATAL,
                    c"subsystem_registry_initialize_all",
                    c"Failed to create subsystem: %s",
                    (*entry).descriptor.name
                );
                return false;
            }

            (*(*entry).instance).name = (*entry).descriptor.name;
            (*(*entry).instance).id = i;

            let vtable = (*(*entry).instance).vtable;
            let initialize = if vtable.is_null() {
                None
            } else {
                (*vtable).initialize
            };
            if let Some(initialize) = initialize {
                clog!(
                    INFO,
                    c"subsystem_registry_initialize_all",
                    c"Initializing subsystem: %s",
                    (*entry).descriptor.name
                );
                if !initialize((*entry).instance, config) {
                    clog!(
                        FATAL,
                        c"subsystem_registry_initialize_all",
                        c"Failed to initialize subsystem: %s",
                        (*entry).descriptor.name
                    );
                    return false;
                }
            }

            (*entry).initialized = true;
            i += 1;
        }
    }

    true
}

/// `subsystem_registry_shutdown_all`: in reverse table order, for every
/// initialized entry with an instance, calls `shutdown` then `destroy` (each
/// when non-NULL), then clears the instance and the initialized flag. The
/// entries stay registered.
///
/// C re-reads the entry's instance after `shutdown` returns; if that
/// callback cleared it (by calling `subsystem_registry_shutdown_all`
/// itself), C dereferences NULL. The port skips `destroy` in that case.
///
/// # Safety
/// Every stored instance and vtable must still be valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn subsystem_registry_shutdown_all() {
    let reg = state();
    // SAFETY (whole loop): the index starts below the count and only goes
    // down; entries and instances are accessed through raw pointers only;
    // instances are valid per the function contract.
    unsafe {
        let mut i: i32 = (*reg).count as i32 - 1;
        while i >= 0 {
            let entry = entry_at(i as usize);
            if (*entry).initialized && !(*entry).instance.is_null() {
                clog!(
                    INFO,
                    c"subsystem_registry_shutdown_all",
                    c"Shutting down subsystem: %s",
                    (*entry).descriptor.name
                );
                let vtable = (*(*entry).instance).vtable;
                if !vtable.is_null() {
                    if let Some(shutdown) = (*vtable).shutdown {
                        shutdown((*entry).instance);
                    }
                }

                let instance = (*entry).instance;
                if !instance.is_null() {
                    let vtable = (*instance).vtable;
                    if !vtable.is_null() {
                        if let Some(destroy) = (*vtable).destroy {
                            destroy(instance);
                        }
                    }
                }

                (*entry).instance = ptr::null_mut();
                (*entry).initialized = false;
            }
            i -= 1;
        }
    }
}

/// `subsystem_registry_update_all`: in table order, calls `tick` on every
/// initialized entry that has an instance, a vtable and a `tick` callback.
///
/// # Safety
/// Every stored instance and vtable must still be valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn subsystem_registry_update_all(delta_time: f32) {
    let reg = state();
    let mut i: u32 = 0;
    // SAFETY (whole loop): the count is re-read each iteration; entries and
    // instances are accessed through raw pointers only; instances are valid
    // per the function contract.
    unsafe {
        while i < (*reg).count {
            let entry = entry_at(i as usize);
            if (*entry).initialized && !(*entry).instance.is_null() {
                let vtable = (*(*entry).instance).vtable;
                if !vtable.is_null() {
                    if let Some(tick) = (*vtable).tick {
                        tick((*entry).instance, delta_time);
                    }
                }
            }
            i += 1;
        }
    }
}

/// `subsystem_registry_get`: the instance of the first entry whose name
/// equals `name` (`strcmp`), or NULL for a NULL or unknown name. Before
/// `subsystem_registry_initialize_all` (and after shutdown) the instance,
/// and so the result, is NULL.
///
/// # Safety
/// `name` must be NULL or a NUL-terminated string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn subsystem_registry_get(name: *const c_char) -> *mut ISubsystem {
    if name.is_null() {
        return ptr::null_mut();
    }
    // SAFETY: `name` is NUL-terminated per the contract.
    let wanted = unsafe { CStr::from_ptr(name) }.to_bytes();
    let reg = state();
    let mut i: u32 = 0;
    // SAFETY: the count never exceeds MAX_SUBSYSTEMS and every registered
    // name is a non-NULL, NUL-terminated string; nothing here calls out.
    unsafe {
        while i < (*reg).count {
            let entry = entry_at(i as usize);
            if CStr::from_ptr((*entry).descriptor.name).to_bytes() == wanted {
                return (*entry).instance;
            }
            i += 1;
        }
    }
    ptr::null_mut()
}
