//! The cases of `tests/card_placement_test.c`, plus the C quirks. The
//! registry is one global, so everything runs in a single test in order.

use super::*;
use core::ptr;

fn desc(flags: u32) -> LumenCardPlacementDesc {
    LumenCardPlacementDesc {
        flags,
        user_data: ptr::null_mut(),
    }
}

fn h(id: u32) -> LumenCardPlacementHandle {
    LumenCardPlacementHandle { id }
}

fn create(d: Option<&LumenCardPlacementDesc>, out: Option<&mut LumenCardPlacementHandle>) -> c_int {
    let d = d.map_or(ptr::null(), |d| d as *const _);
    let out = out.map_or(ptr::null_mut(), |o| o as *mut _);
    // SAFETY: pointers are null or valid.
    unsafe { lumen_card_placement_create(out, d) }
}

fn info(handle: LumenCardPlacementHandle) -> Option<LumenCardPlacementInfo> {
    let mut out = LumenCardPlacementInfo::default();
    // SAFETY: out is valid.
    (unsafe { lumen_card_placement_get_info(handle, &mut out) } == 0).then_some(out)
}

#[test]
fn registry_matches_the_c_test() {
    let mut handle = h(0);
    let mut again = h(0);
    let cap = MAX_PLACEMENTS;

    // Before init.
    assert!(!lumen_card_placement_is_valid(handle));
    assert_eq!(create(Some(&desc(0)), Some(&mut handle)), -1);
    assert_eq!(lumen_card_placement_get_count(), 0);
    assert_eq!(info(handle), None);
    assert_eq!(lumen_card_placement_process_pending(), 0);

    assert_eq!(lumen_card_placement_init(), 0);
    assert_eq!(lumen_card_placement_init(), 0);
    assert_eq!(create(Some(&desc(0)), None), -1);
    assert_eq!(create(None, Some(&mut handle)), -1);
    assert_eq!(lumen_card_placement_get_count(), 0);

    assert_eq!(create(Some(&desc(0xABCD)), Some(&mut handle)), 0);
    assert_eq!(handle.id, 0);
    assert!(lumen_card_placement_is_valid(handle));
    assert_eq!(lumen_card_placement_get_count(), 1);
    assert_eq!(
        info(handle),
        Some(LumenCardPlacementInfo {
            id: 0,
            flags: 0xABCD,
            initialized: true
        })
    );
    // SAFETY: a NULL out pointer is rejected before any write.
    assert_eq!(
        unsafe { lumen_card_placement_get_info(handle, ptr::null_mut()) },
        -1
    );

    assert!(!lumen_card_placement_is_valid(h(cap)));
    assert_eq!(info(h(cap)), None);
    assert!(!lumen_card_placement_is_valid(h(5)));
    lumen_card_placement_destroy(h(5));
    lumen_card_placement_destroy(h(u32::MAX));
    assert_eq!(lumen_card_placement_get_count(), 1);

    let payload = 7i32;
    assert_eq!(
        lumen_card_placement_update(handle, (&payload as *const i32).cast(), 4),
        0
    );
    lumen_card_placement_mark_dirty(handle);
    assert!(lumen_card_placement_is_valid(handle));
    assert_eq!(lumen_card_placement_process_pending(), 0);
    lumen_card_placement_debug_print();
    assert_eq!(debug_line(17), b"Lumen Card Placements: 17 active\0");
    assert_eq!(
        debug_line(u32::MAX),
        b"Lumen Card Placements: 4294967295 active\0"
    );

    let mem = lumen_card_placement_get_memory_usage();
    assert_eq!(mem, 256 * 12);

    // Init while live keeps the slot.
    assert_eq!(lumen_card_placement_init(), 0);
    assert!(lumen_card_placement_is_valid(handle));
    assert_eq!(lumen_card_placement_get_count(), 1);

    lumen_card_placement_destroy(handle);
    assert!(!lumen_card_placement_is_valid(handle));
    assert_eq!(lumen_card_placement_get_count(), 0);
    lumen_card_placement_destroy(handle);
    assert_eq!(lumen_card_placement_get_count(), 0);

    assert_eq!(create(Some(&desc(3)), Some(&mut again)), 0);
    assert_eq!(again.id, handle.id);
    assert_eq!(lumen_card_placement_get_count(), 1);
    lumen_card_placement_destroy(again);

    let mut slots = [h(0); MAX_PLACEMENTS as usize];
    for (i, slot) in slots.iter_mut().enumerate() {
        assert_eq!(create(Some(&desc(i as u32)), Some(slot)), 0);
        assert_eq!(slot.id, i as u32);
    }
    assert_eq!(lumen_card_placement_get_count(), cap);
    // A rejected create leaves the out handle alone.
    handle = h(0x5555);
    assert_eq!(create(Some(&desc(1)), Some(&mut handle)), -2);
    assert_eq!(handle.id, 0x5555);
    assert_eq!(lumen_card_placement_get_count(), cap);
    assert_eq!(info(slots[9]).map(|i| i.flags), Some(9));

    lumen_card_placement_destroy(slots[9]);
    assert_eq!(lumen_card_placement_get_count(), cap - 1);
    assert_eq!(create(Some(&desc(1)), Some(&mut handle)), 0);
    assert_eq!(handle.id, 9);
    assert_eq!(lumen_card_placement_get_count(), cap);
    assert_eq!(create(Some(&desc(1)), Some(&mut again)), -2);

    lumen_card_placement_shutdown();
    assert_eq!(lumen_card_placement_get_count(), 0);
    assert!(!lumen_card_placement_is_valid(handle));
    assert_eq!(create(Some(&desc(1)), Some(&mut handle)), -1);
    // Destroy after shutdown does nothing (the slot stays marked live).
    lumen_card_placement_destroy(slots[2]);
    assert!(state().placements[2].initialized);
    assert_eq!(lumen_card_placement_get_memory_usage(), mem);

    assert_eq!(lumen_card_placement_init(), 0);
    assert_eq!(create(Some(&desc(1)), Some(&mut handle)), 0);
    assert_eq!(handle.id, 0);
    assert_eq!(lumen_card_placement_get_count(), 1);
    assert!(!lumen_card_placement_is_valid(slots[1]));

    lumen_card_placement_shutdown();
}
