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

#[test]
fn stopped_sequence_without_shots_reports_zero_progress() {
    assert!(engine_gameplay_cinematics::cinematic_init());
    let name = CString::new("intro").unwrap();
    // SAFETY: `name` is a valid NUL-terminated string for the call.
    let id = unsafe { engine_gameplay_cinematics::cinematic_create_sequence(name.as_ptr()) };
    assert!(engine_gameplay_cinematics::cinematic_play_sequence(id));
    engine_gameplay_cinematics::cinematic_stop_sequence();

    assert_eq!(
        info_text(),
        "Cinematic: intro, Shot 1/0, 0.0% complete, 0.00s/0.00s"
    );
}
