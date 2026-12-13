//! Regression: `cinematic_get_info` reports a stopped sequence's progress the
//! way `cinematic_get_progress` does, which is 0.0 unless the sequence is
//! playing (src/engine/gameplay/cinematics.c). A sequence with no shots has a
//! zero total duration, so `current_time / total_duration` is 0/0 (NaN); that
//! must not reach the text as `-nan%`.

use core::ffi::{c_char, c_int};
use std::ffi::CString;

/// Integration tests link the library without its `cfg(test)` logger stub, so
/// supply a no-op with the declared signature.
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

fn info_text() -> String {
    let mut buf = [0xAAu8; 256];
    // SAFETY: `buf` is writable for `buf.len()` bytes.
    unsafe {
        engine_gameplay_cinematics::cinematic_get_info(buf.as_mut_ptr().cast(), buf.len() as u32);
    }
    let end = buf
        .iter()
        .position(|&b| b == 0)
        .expect("cinematic_get_info must NUL-terminate its output");
    String::from_utf8(buf[..end].to_vec()).expect("description is ASCII")
}

// On Windows MSVC, snprintf is an inline function in the UCRT headers; the
// linkable symbol lives in legacy_stdio_definitions.lib.
#[cfg_attr(
    all(windows, target_env = "msvc"),
    link(name = "legacy_stdio_definitions")
)]
unsafe extern "C" {
    fn snprintf(buf: *mut c_char, n: usize, format: *const c_char, ...) -> c_int;
}

/// The platform's own `printf("%.1f")` of `v`, the spelling the C reference uses.
fn libc_fixed1(v: f64) -> String {
    let mut buf = [0u8; 64];
    // SAFETY: `buf` is writable for its length, the format is NUL-terminated,
    // and `%.1f` takes one double.
    let n = unsafe { snprintf(buf.as_mut_ptr().cast(), buf.len(), c"%.1f".as_ptr(), v) };
    String::from_utf8_lossy(&buf[..n as usize]).into_owned()
}

#[test]
fn playing_sequence_with_zero_duration_prints_progress_as_the_platform_does() {
    assert!(engine_gameplay_cinematics::cinematic_init());
    let name = CString::new("intro").unwrap();
    // SAFETY: `name` is a valid NUL-terminated string for the call.
    let id = unsafe { engine_gameplay_cinematics::cinematic_create_sequence(name.as_ptr()) };
    assert!(engine_gameplay_cinematics::cinematic_play_sequence(id));

    // No shots, so the total duration is 0 and progress is 0/0 (NaN). C prints
    // it with the platform's printf; the Rust port must match that spelling.
    let zero = std::hint::black_box(0.0f32);
    let nan = zero / zero;
    let expected = format!(
        "Cinematic: intro, Shot 1/0, {}% complete, 0.00s/0.00s",
        libc_fixed1(nan as f64)
    );
    assert_eq!(info_text(), expected);
}
