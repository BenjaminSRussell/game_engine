//! The operating-system calls `hot_reload.c` makes: `stat` (for the file's
//! modification time), `dlopen`, `dlclose`, `dlsym`, `dlerror` and `usleep`.
//! They stay C calls, so the parity driver can replace them with scripted
//! stubs that both the C and the Rust side see. `cargo test` uses an
//! in-process mock instead.

use core::ffi::c_int;

/// `time_t`.
pub(crate) type TimeT = libc::time_t;

/// `RTLD_NOW` (2 on Linux and on Apple platforms).
pub(crate) const RTLD_NOW: c_int = 2;

#[cfg(test)]
pub(crate) use mock::*;
#[cfg(not(test))]
pub(crate) use real::*;

#[cfg(not(test))]
mod real {
    use super::TimeT;
    use core::ffi::{c_char, c_int, c_uint, c_void};
    use core::mem::MaybeUninit;

    unsafe extern "C" {
        /// `dlfcn.h`.
        pub(crate) fn dlopen(filename: *const c_char, flag: c_int) -> *mut c_void;
        /// `dlfcn.h`.
        pub(crate) fn dlclose(handle: *mut c_void) -> c_int;
        /// `dlfcn.h`.
        pub(crate) fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
        /// `dlfcn.h`.
        pub(crate) fn dlerror() -> *mut c_char;
        /// `unistd.h`.
        pub(crate) fn usleep(usec: c_uint) -> c_int;
    }

    /// `get_file_modified_time`: `st_mtime` when `stat` succeeds, else 0.
    pub(crate) unsafe fn file_mtime(path: *const c_char) -> TimeT {
        let mut attr = MaybeUninit::<libc::stat>::zeroed();
        // SAFETY: `attr` is a writable `struct stat`; `path` is passed on
        // exactly as C passes it.
        if unsafe { libc::stat(path, attr.as_mut_ptr()) } == 0 {
            // SAFETY: `stat` filled it (and it was zeroed before).
            unsafe { attr.assume_init() }.st_mtime
        } else {
            0
        }
    }
}

#[cfg(test)]
mod mock {
    use super::TimeT;
    use core::ffi::{CStr, c_char, c_int, c_uint, c_void};
    use std::ffi::CString;
    use std::sync::{Mutex, MutexGuard};

    /// The scripted file system and loader.
    #[derive(Default)]
    pub(crate) struct Mock {
        /// `(path, mtime)`; a missing path makes `stat` fail.
        pub(crate) files: Vec<(CString, TimeT)>,
        /// Paths `dlopen` succeeds on.
        pub(crate) loadable: Vec<CString>,
        /// Handles handed out so far.
        pub(crate) opened: usize,
        /// Handles passed to `dlclose`.
        pub(crate) closed: Vec<usize>,
        /// `usleep` arguments.
        pub(crate) sleeps: Vec<c_uint>,
    }

    static MOCK: Mutex<Option<Mock>> = Mutex::new(None);

    /// Locks the mock (creating it on first use).
    pub(crate) fn mock() -> MutexGuard<'static, Option<Mock>> {
        let mut g = MOCK.lock().unwrap_or_else(|e| e.into_inner());
        if g.is_none() {
            *g = Some(Mock::default());
        }
        g
    }

    fn with<R>(f: impl FnOnce(&mut Mock) -> R) -> R {
        f(mock().as_mut().expect("mock created"))
    }

    unsafe fn text(p: *const c_char) -> Option<CString> {
        // SAFETY: tests pass NUL-terminated strings or NULL.
        (!p.is_null()).then(|| unsafe { CStr::from_ptr(p) }.to_owned())
    }

    pub(crate) unsafe fn file_mtime(path: *const c_char) -> TimeT {
        // SAFETY: forwarded.
        let Some(p) = (unsafe { text(path) }) else {
            return 0;
        };
        with(|m| m.files.iter().find(|(f, _)| *f == p).map_or(0, |&(_, t)| t))
    }

    pub(crate) unsafe fn dlopen(path: *const c_char, _flag: c_int) -> *mut c_void {
        // SAFETY: forwarded.
        let p = unsafe { text(path) };
        with(|m| {
            if p.is_some_and(|p| m.loadable.contains(&p)) {
                m.opened += 1;
                (m.opened * 0x1000) as *mut c_void
            } else {
                core::ptr::null_mut()
            }
        })
    }

    pub(crate) unsafe fn dlclose(handle: *mut c_void) -> c_int {
        with(|m| m.closed.push(handle as usize));
        0
    }

    pub(crate) unsafe fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void {
        // SAFETY: tests pass a NUL-terminated name.
        let len = unsafe { CStr::from_ptr(symbol) }.to_bytes().len();
        (handle as usize + len) as *mut c_void
    }

    pub(crate) unsafe fn dlerror() -> *mut c_char {
        c"mock dlerror".as_ptr().cast_mut()
    }

    pub(crate) unsafe fn usleep(usec: c_uint) -> c_int {
        with(|m| m.sleeps.push(usec));
        0
    }
}
