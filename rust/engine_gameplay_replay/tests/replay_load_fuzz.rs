//! Seeded fuzz test for `replay_load`, the receive path for replay files.
//!
//! Mirrors `tests/fuzz/physics_replay_fuzz.c` on the C side. Each iteration records
//! a short replay with random frames and input events, saves it, corrupts the file
//! on disk (bit flips, truncation, overwritten header words), and loads it back.
//! A load may be rejected, but it must not panic, and a rejected load must not
//! leave the system active (recording or playing).
//!
//! The replay system is process-wide, so this file holds the only test.

use std::ffi::{CString, c_char, c_int};
use std::fs;

use engine_gameplay_replay::{
    replay_add_frame, replay_add_input_event, replay_is_playing, replay_is_recording, replay_load,
    replay_save, replay_shutdown, replay_start_recording, replay_stop_recording,
};

const ITERATIONS: u32 = 3000;
const SEED: u64 = 0x9E37_79B9_7F4A_7C15;
const PATH: &str = "replay_fuzz_target.rep";

/// The C logger the library calls. An integration test links the library without
/// its `cfg(test)` stubs, so the test supplies a no-op with the declared signature.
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

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        // xorshift64*
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: u64) -> u64 {
        if n == 0 { 0 } else { self.next() % n }
    }
}

fn record_valid_replay(rng: &mut Rng, path: &CString) {
    let name = CString::new("fuzz_map").expect("name");
    let started = unsafe { replay_start_recording(name.as_ptr(), 0) };
    assert!(started, "start recording");
    let frames = 1 + rng.below(40);
    for f in 0..frames {
        replay_add_frame(f as f32 / 60.0);
        for _ in 0..rng.below(4) {
            replay_add_input_event(rng.below(16) as u32, rng.below(8) as u32, rng.next() as u32);
        }
    }
    replay_stop_recording();
    let saved = unsafe { replay_save(path.as_ptr()) };
    assert!(saved, "replay_save should write a valid file");
}

#[test]
fn replay_load_survives_corrupted_files() {
    let path = CString::new(PATH).expect("path");
    let mut rng = Rng(SEED);
    let mut accepted = 0u32;

    for it in 0..ITERATIONS {
        record_valid_replay(&mut rng, &path);

        let mut bytes = fs::read(PATH).expect("read saved replay");
        match rng.below(4) {
            0 if !bytes.is_empty() => {
                for _ in 0..3 {
                    let at = rng.below(bytes.len() as u64) as usize;
                    bytes[at] ^= 1 << rng.below(8);
                }
            }
            1 => {
                let keep = rng.below(bytes.len() as u64 + 1) as usize;
                bytes.truncate(keep);
            }
            2 if bytes.len() >= 32 => {
                // Overwrite one 4-byte header word (counts, sizes, checksum).
                let field = (rng.below(6) as usize) * 4;
                let value = rng.next() as u32;
                bytes[field..field + 4].copy_from_slice(&value.to_le_bytes());
            }
            _ => {}
        }
        fs::write(PATH, &bytes).expect("write corrupted replay");

        let loaded = unsafe { replay_load(path.as_ptr()) };
        if loaded {
            accepted += 1;
        }
        assert!(
            !replay_is_recording(),
            "iteration {it}: load left recording active"
        );
        assert!(
            !replay_is_playing(),
            "iteration {it}: load left playback active"
        );
    }

    replay_shutdown();
    let _ = fs::remove_file(PATH);
    eprintln!("replay load fuzz: {ITERATIONS} iterations, {accepted} accepted, no panic");
}
