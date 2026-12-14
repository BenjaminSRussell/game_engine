//! The C library function the season clock calls.
//!
//! The C code announces each change with `printf("...\n")` on `stdout`. The
//! port writes the same bytes through the C library's `puts`, which appends
//! the newline (GCC itself turns those `printf` calls into `puts`), so the
//! text goes through the same `stdout` buffer as every other C message and
//! keeps its order with them.

use core::ffi::{CStr, c_char, c_int};

#[cfg(not(test))]
unsafe extern "C" {
    fn puts(s: *const c_char) -> c_int;
}

/// Writes `line` and a newline to the C `stdout`.
pub(crate) fn print_line(line: &CStr) {
    // SAFETY: `line` is NUL-terminated.
    unsafe {
        puts(line.as_ptr());
    }
}

/// Unit-test stand-in for `puts`: records each line instead of printing it.
#[cfg(test)]
unsafe fn puts(s: *const c_char) -> c_int {
    // SAFETY: `print_line` passes a NUL-terminated string.
    let line = unsafe { CStr::from_ptr(s) }.to_owned();
    test_out::LINES.with(|l| l.borrow_mut().push(line));
    0
}

#[cfg(test)]
pub(crate) mod test_out {
    use core::cell::RefCell;
    use std::ffi::CString;

    std::thread_local! {
        pub(crate) static LINES: RefCell<Vec<CString>> = const { RefCell::new(Vec::new()) };
    }

    /// Takes the lines printed on this thread so far.
    pub(crate) fn take() -> Vec<String> {
        LINES.with(|l| {
            l.borrow_mut()
                .drain(..)
                .map(|s| s.into_string().unwrap())
                .collect()
        })
    }
}
