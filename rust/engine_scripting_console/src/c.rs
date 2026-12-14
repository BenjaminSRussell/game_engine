//! The C functions this crate calls: the unified logger and, with the `imgui`
//! feature, the cimgui subset declared in `scripting/console_cimgui.h`.

use core::ffi::{c_char, c_int};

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
}

/// `LOG_LEVEL_INFO`.
pub(crate) const INFO: c_int = 2;
/// `LOG_LEVEL_ERROR`.
pub(crate) const ERROR: c_int = 4;
/// `LOG_CAT_GENERAL`: the plain `LOG_INFO` / `LOG_ERROR` macros.
pub(crate) const LOG_CAT_GENERAL: c_int = 0;

/// Logs through the C unified logger with `LOG_CAT_GENERAL`, passing the C
/// function name the original `__func__` would give.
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

/// `ImVec2_c` from `console_cimgui.h` (a plain struct of two floats).
#[cfg(feature = "imgui")]
#[repr(C)]
#[derive(Clone, Copy)]
#[allow(dead_code, reason = "the fields are read by C")]
pub(crate) struct ImVec2 {
    pub(crate) x: f32,
    pub(crate) y: f32,
}

/// `ImVec4_c` from `console_cimgui.h` (a plain struct of four floats).
#[cfg(feature = "imgui")]
#[repr(C)]
#[derive(Clone, Copy)]
#[allow(dead_code, reason = "the fields are read by C")]
pub(crate) struct ImVec4 {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) z: f32,
    pub(crate) w: f32,
}

/// `ImGuiWindowFlags_HorizontalScrollbar`.
#[cfg(feature = "imgui")]
pub(crate) const WINDOW_FLAGS_HORIZONTAL_SCROLLBAR: c_int = 1 << 11;
/// `ImGuiChildFlags_None`.
#[cfg(feature = "imgui")]
pub(crate) const CHILD_FLAGS_NONE: c_int = 0;
/// `ImGuiInputTextFlags_EnterReturnsTrue`.
#[cfg(feature = "imgui")]
pub(crate) const INPUT_TEXT_FLAGS_ENTER_RETURNS_TRUE: c_int = 1 << 6;

#[cfg(feature = "imgui")]
unsafe extern "C" {
    pub(crate) fn igBegin(name: *const c_char, p_open: *mut bool, flags: c_int) -> bool;
    pub(crate) fn igEnd();
    pub(crate) fn igBeginChild_Str(
        str_id: *const c_char,
        size: ImVec2,
        child_flags: c_int,
        window_flags: c_int,
    ) -> bool;
    pub(crate) fn igEndChild();
    pub(crate) fn igText(fmt: *const c_char, ...);
    pub(crate) fn igTextColored(col: ImVec4, fmt: *const c_char, ...);
    pub(crate) fn igInputText(
        label: *const c_char,
        buf: *mut c_char,
        buf_size: usize,
        flags: c_int,
        callback: *const core::ffi::c_void,
        user_data: *mut core::ffi::c_void,
    ) -> bool;
    pub(crate) fn igSetKeyboardFocusHere(offset: c_int);
}
