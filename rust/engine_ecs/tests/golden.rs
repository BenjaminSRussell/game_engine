//! Save-file compatibility with the C ECS, on machines without a C compiler.
//!
//! `tests/golden/ecs_world_c_reference.bin` is the save image of a fixed small
//! world. CI rebuilds it from the original C code (`ecs_parity_test
//! --dump-save`, tests/parity/ecs_parity_test.c) and fails if it differs from
//! the committed copy. This test builds the same world with the Rust port and
//! checks that it saves the same bytes, and that loading the file and saving
//! again reproduces it.
//!
//! Set `ECS_GOLDEN_WRITE=1` to rewrite the committed file from the Rust port;
//! CI then confirms the C code writes the same bytes.

#![allow(missing_docs)]

use core::ffi::{c_char, c_int};
use std::ffi::CString;
use std::path::PathBuf;
use std::ptr;

use engine_ecs::*;

/// The ECS logs through the C logger, which this binary does not link.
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

fn golden_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden/ecs_world_c_reference.bin")
}

fn cstr(s: &str) -> CString {
    CString::new(s).unwrap()
}

/// Same steps as `dump_save` in tests/parity/ecs_parity_test.c.
unsafe fn build_world() -> *mut World {
    let (h, p, t) = (cstr("HealthComponent"), cstr("Position"), cstr("Tag"));
    // SAFETY: a fresh world; every value outlives its call.
    unsafe {
        let w = ecs_world_create(ptr::null());
        let health = ecs_register_component_simple(w, h.as_ptr(), 4);
        let pos = ecs_register_component_simple(w, p.as_ptr(), 12);
        let tag = ecs_register_component_simple(w, t.as_ptr(), 1);
        let e: Vec<Entity> = (0..6).map(|_| ecs_create_entity(w)).collect();
        for (i, &ent) in e.iter().enumerate() {
            let hp: i32 = 100 + i as i32;
            let pv: [f32; 3] = [i as f32, i as f32 * 0.5, -1.0];
            let tv: u8 = 0xA0 + i as u8;
            if i % 2 == 0 {
                ecs_add_component(w, ent, health, (&raw const hp).cast());
            }
            if i % 3 != 2 {
                ecs_add_component(w, ent, pos, pv.as_ptr().cast());
            }
            if i == 4 {
                ecs_add_component(w, ent, tag, (&raw const tv).cast());
            }
        }
        ecs_remove_component(w, e[0], health);
        ecs_destroy_entity(w, e[5]);
        w
    }
}

unsafe fn save_bytes(w: *mut World, name: &str) -> Vec<u8> {
    let path =
        std::env::temp_dir().join(format!("engine_ecs_golden_{}_{name}", std::process::id()));
    let c = cstr(path.to_str().unwrap());
    // SAFETY: live world, NUL-terminated path.
    assert!(
        unsafe { ecs_world_save(w, c.as_ptr()) },
        "save to {}",
        path.display()
    );
    let bytes = std::fs::read(&path).unwrap();
    let _ = std::fs::remove_file(&path);
    bytes
}

#[test]
fn rust_save_matches_the_c_reference_file() {
    // SAFETY: world created and destroyed here.
    let ours = unsafe {
        let w = build_world();
        let bytes = save_bytes(w, "built.bin");
        ecs_world_destroy(w);
        bytes
    };
    if std::env::var_os("ECS_GOLDEN_WRITE").is_some() {
        std::fs::create_dir_all(golden_path().parent().unwrap()).unwrap();
        std::fs::write(golden_path(), &ours).unwrap();
    }
    let golden = std::fs::read(golden_path()).expect("committed golden save file");
    assert_eq!(ours, golden, "Rust save image differs from the C reference");
    println!("golden save file: {} bytes, identical", golden.len());
}

#[test]
fn loading_the_c_reference_file_round_trips() {
    let golden = std::fs::read(golden_path()).expect("committed golden save file");
    let path = cstr(golden_path().to_str().unwrap());
    let (h, p, t) = (cstr("HealthComponent"), cstr("Position"), cstr("Tag"));
    // SAFETY: world created and destroyed here.
    unsafe {
        let w = ecs_world_create(ptr::null());
        let health = ecs_register_component_simple(w, h.as_ptr(), 4);
        let pos = ecs_register_component_simple(w, p.as_ptr(), 12);
        ecs_register_component_simple(w, t.as_ptr(), 1);
        assert!(ecs_world_load(w, path.as_ptr()));
        assert_eq!(ecs_world_get_stats(w).entity_count, 5);

        let e4 = ecs_get_entity_by_id(w, 5);
        assert!(ecs_is_valid(w, e4));
        let hp = ecs_get_component(w, e4, health)
            .cast::<i32>()
            .read_unaligned();
        assert_eq!(hp, 104);
        let pv = ecs_get_component(w, e4, pos)
            .cast::<[f32; 3]>()
            .read_unaligned();
        assert_eq!(pv, [4.0, 2.0, -1.0]);
        let e0 = ecs_get_entity_by_id(w, 1);
        assert!(!ecs_has_component(w, e0, health), "removed before saving");
        assert!(
            !ecs_is_valid(w, ecs_get_entity_by_id(w, 6)),
            "destroyed before saving"
        );

        assert_eq!(save_bytes(w, "resaved.bin"), golden);
        ecs_world_destroy(w);
    }
}
