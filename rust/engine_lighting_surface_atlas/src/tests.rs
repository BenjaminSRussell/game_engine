//! Unit tests: the scenarios of `tests/surface_atlas_test.c`, plus stand-ins
//! for the C functions the atlas calls.

use super::*;
use core::ffi::c_char;
use core::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;

static PACKER_INITS: AtomicU32 = AtomicU32::new(0);
static PACKER_SHUTDOWNS: AtomicU32 = AtomicU32::new(0);
static LOGS: AtomicU32 = AtomicU32::new(0);

/// The atlas is one global; tests take turns.
static LOCK: Mutex<()> = Mutex::new(());

#[unsafe(no_mangle)]
extern "C" fn lighting_lightmap_packer_init() -> c_int {
    PACKER_INITS.fetch_add(1, Ordering::SeqCst);
    0
}

#[unsafe(no_mangle)]
extern "C" fn lighting_lightmap_packer_shutdown() {
    PACKER_SHUTDOWNS.fetch_add(1, Ordering::SeqCst);
}

/// Non-variadic stand-in: counts calls; the text is checked by the parity
/// test.
#[unsafe(no_mangle)]
extern "C" fn unified_logger_log(
    _level: c_int,
    _category: c_int,
    _file: *const c_char,
    _line: c_int,
    _function: *const c_char,
    _format: *const c_char,
) {
    LOGS.fetch_add(1, Ordering::SeqCst);
}

fn alloc(w: u32, h: u32) -> Option<(u32, u32)> {
    let (mut x, mut y) = (0xFFFF_FFFF_u32, 0xFFFF_FFFE_u32);
    // SAFETY: valid out pointers.
    if unsafe { surface_atlas_allocate(w, h, &mut x, &mut y) } {
        Some((x, y))
    } else {
        assert_eq!((x, y), (0xFFFF_FFFF, 0xFFFF_FFFE), "reject wrote outputs");
        None
    }
}

fn init(size: u32) {
    // SAFETY: test-only, serialised by LOCK.
    assert_eq!(unsafe { surface_atlas_init(size) }, 0);
}

fn shutdown() {
    // SAFETY: test-only, serialised by LOCK.
    unsafe { surface_atlas_shutdown() };
}

#[test]
fn shelf_packing_matches_c_test() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    shutdown();
    let base_i = PACKER_INITS.load(Ordering::SeqCst);
    let base_s = PACKER_SHUTDOWNS.load(Ordering::SeqCst);
    let base_l = LOGS.load(Ordering::SeqCst);

    assert_eq!(alloc(1, 1), None, "allocate before init");
    shutdown();
    assert_eq!(PACKER_INITS.load(Ordering::SeqCst), base_i);
    assert_eq!(PACKER_SHUTDOWNS.load(Ordering::SeqCst), base_s);

    init(64);
    assert_eq!(PACKER_INITS.load(Ordering::SeqCst), base_i + 1);
    assert_eq!(LOGS.load(Ordering::SeqCst), base_l + 1);
    init(8);
    assert_eq!(
        PACKER_INITS.load(Ordering::SeqCst),
        base_i + 1,
        "second init"
    );
    assert_eq!(
        LOGS.load(Ordering::SeqCst),
        base_l + 1,
        "second init logged"
    );

    assert_eq!(alloc(0, 1), None);
    assert_eq!(alloc(1, 0), None);
    assert_eq!(alloc(65, 1), None);
    assert_eq!(alloc(1, 65), None);
    assert_eq!(alloc(32, 16), Some((0, 0)));
    assert_eq!(alloc(32, 16), Some((32, 0)));
    assert_eq!(alloc(16, 32), Some((0, 16)));
    assert_eq!(alloc(16, 8), Some((16, 16)));
    assert_eq!(alloc(48, 8), Some((0, 48)));
    assert_eq!(alloc(64, 8), Some((0, 56)));
    assert_eq!(alloc(1, 1), None, "atlas full");

    shutdown();
    assert_eq!(PACKER_SHUTDOWNS.load(Ordering::SeqCst), base_s + 1);
    assert_eq!(alloc(1, 1), None, "after shutdown");
    shutdown();
    assert_eq!(PACKER_SHUTDOWNS.load(Ordering::SeqCst), base_s + 1);

    init(32);
    assert_eq!(PACKER_INITS.load(Ordering::SeqCst), base_i + 2);
    assert_eq!(alloc(24, 24), Some((0, 0)));
    assert_eq!(alloc(16, 16), None, "reject does not consume space");
    assert_eq!(alloc(8, 8), Some((24, 0)));

    shutdown();
    init(16);
    // SAFETY: NULL outputs are allowed.
    assert!(unsafe { surface_atlas_allocate(4, 4, ptr::null_mut(), ptr::null_mut()) });
    assert_eq!(alloc(4, 4), Some((4, 0)), "NULL outputs still advance");
    shutdown();
}

#[test]
fn new_row_checks_run_even_if_row_has_room_for_narrower() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    shutdown();
    init(10);
    assert_eq!(alloc(6, 4), Some((0, 0)));
    // Too wide for the row: opens a new row at y = 4.
    assert_eq!(alloc(6, 6), Some((0, 4)));
    // Too wide again, and the new row (y = 10) has no height left.
    assert_eq!(alloc(5, 1), None);
    // Narrow enough for the current row.
    assert_eq!(alloc(4, 6), Some((6, 4)));
    shutdown();
}

#[test]
fn zero_size_atlas_rejects_everything() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    shutdown();
    init(0);
    assert_eq!(alloc(1, 1), None);
    shutdown();
}

#[test]
fn layout_matches_c() {
    assert_eq!(size_of::<SurfaceAtlasRegion>(), 32);
    assert_eq!(
        core::mem::offset_of!(SurfaceAtlasCtx, initialized),
        8 + 3 * size_of::<*mut c_void>()
    );
}
