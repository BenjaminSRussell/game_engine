//! The C functions the solver calls. None of them is ported yet, so they link
//! against the C objects in the Engine library: the flexbox and grid layouts
//! (`flexbox_layout.c`, `grid_layout.c`), the invalidation system
//! (`layout_invalidation.c`), the clock (`platform/time_system.c`) and the
//! unified logger.

use crate::types::{LayoutInvalidationSystem, UIElement};
use core::ffi::{c_char, c_int};

unsafe extern "C" {
    /// `flexbox_layout.h`. The C prototype takes a `FlexboxContainer*`, which
    /// starts with its `UIElement`, so the pointer is the same.
    pub(crate) fn flexbox_layout(
        container: *mut UIElement,
        available_width: f32,
        available_height: f32,
    );

    /// `grid_layout.h`. The C prototype takes a `GridContainer*`, which starts
    /// with its `UIElement`.
    pub(crate) fn grid_layout(
        container: *mut UIElement,
        available_width: f32,
        available_height: f32,
    );

    /// `layout_invalidation.h`.
    pub(crate) fn layout_invalidation_register_element(
        system: *mut LayoutInvalidationSystem,
        element_id: u32,
    );

    /// `layout_invalidation.h`.
    pub(crate) fn layout_invalidation_cache_layout(
        system: *mut LayoutInvalidationSystem,
        element_id: u32,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
    );

    /// `core/time_system.h`: a monotonic clock in nanoseconds.
    pub(crate) fn get_time_nanos() -> u64;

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
}

/// `LOG_LEVEL_INFO`.
pub(crate) const INFO: c_int = 2;
/// `LOG_CAT_GENERAL`.
pub(crate) const LOG_CAT_GENERAL: c_int = 0;

/// Logs through the C unified logger, like `LOG_INFO_CAT(LOG_CAT_GENERAL, ...)`.
macro_rules! clog {
    ($level:ident, $fmt:literal $(, $arg:expr)* $(,)?) => {{
        // SAFETY: the format and file strings are NUL-terminated, and the
        // arguments match the format's conversions.
        #[allow(unused_unsafe)]
        unsafe {
            $crate::c::unified_logger_log(
                $crate::c::$level,
                $crate::c::LOG_CAT_GENERAL,
                concat!(file!(), "\0").as_ptr().cast(),
                line!() as core::ffi::c_int,
                c"layout_solver_solve".as_ptr(),
                $fmt.as_ptr()
                $(, $arg)*
            )
        }
    }};
}
pub(crate) use clog;
