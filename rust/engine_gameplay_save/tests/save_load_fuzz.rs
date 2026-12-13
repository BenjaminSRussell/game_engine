//! Seeded fuzz test for `load_game`, the receive path for save files.
//!
//! Mirrors `tests/fuzz/save_system_fuzz.c` on the C side. Each iteration saves a
//! random payload, then corrupts the file on disk (bit flips, truncation,
//! overwritten header fields) and loads it back into a buffer of random size.
//! A load may be rejected, but it must not panic, and when it succeeds the
//! reported size must fit the caller's buffer. The test uses one seed so a
//! failure reproduces.
//!
//! This is the only test in this file: it changes the process working
//! directory, where the save slots live.

use std::ffi::c_void;
use std::fs;

use engine_gameplay_save::{load_game, save_game, save_init, save_shutdown};

/// The C logger the library calls. An integration test links the library without
/// its `cfg(test)` stubs, so the test supplies a no-op with the declared signature.
#[unsafe(no_mangle)]
extern "C" fn unified_logger_log(
    _level: std::ffi::c_int,
    _category: std::ffi::c_int,
    _file: *const std::ffi::c_char,
    _line: std::ffi::c_int,
    _function: *const std::ffi::c_char,
    _format: *const std::ffi::c_char,
) {
}

const ITERATIONS: u32 = 4000;
const SEED: u64 = 0x9E37_79B9_7F4A_7C15;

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

#[test]
fn load_game_survives_corrupted_save_files() {
    let dir = std::env::temp_dir().join(format!("save_fuzz_{}", std::process::id()));
    fs::create_dir_all(&dir).expect("create temp dir");
    let previous = std::env::current_dir().expect("current dir");
    std::env::set_current_dir(&dir).expect("enter temp dir");

    assert!(save_init(), "save_init");
    let mut rng = Rng(SEED);
    let mut accepted = 0u32;

    for it in 0..ITERATIONS {
        // save_game rejects empty payloads, so the payload is at least one byte.
        let payload_len = 1 + rng.below(4096) as usize;
        let payload: Vec<u8> = (0..payload_len).map(|_| rng.next() as u8).collect();
        let ok = unsafe { save_game(0, payload.as_ptr().cast::<c_void>(), payload.len() as u32) };
        assert!(ok, "iteration {it}: save_game should write a valid file");

        // Corrupt the saved file.
        let mut bytes = fs::read("save_slot_0.sav").expect("read saved file");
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
            2 if bytes.len() >= 28 => {
                // Overwrite one 4-byte header word: version, timestamp, checksum,
                // compressed size or uncompressed size (offsets 8 to 24).
                let field = 8 + (rng.below(5) as usize) * 4;
                let value = rng.next() as u32;
                bytes[field..field + 4].copy_from_slice(&value.to_le_bytes());
            }
            _ => {}
        }
        fs::write("save_slot_0.sav", &bytes).expect("write corrupted file");

        // Load into a buffer of random size, which may be smaller than the payload.
        let max_size = rng.below(8192) as u32;
        let mut buf = vec![0u8; max_size as usize];
        let mut out_size = u32::MAX;
        let loaded = unsafe {
            load_game(
                0,
                buf.as_mut_ptr().cast::<c_void>(),
                max_size,
                &mut out_size,
            )
        };
        if loaded {
            accepted += 1;
            assert!(
                out_size <= max_size,
                "iteration {it}: load reported {out_size} bytes into a {max_size}-byte buffer"
            );
        }
    }

    save_shutdown();
    std::env::set_current_dir(previous).expect("restore working directory");
    let _ = fs::remove_dir_all(&dir);
    eprintln!("save load fuzz: {ITERATIONS} iterations, {accepted} accepted, no panic");
}
