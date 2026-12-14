//! Unit tests. `lod_generator.c` is stood in for by the `stubs` module, which
//! builds chains from caller-owned meshes and records every call. The system
//! is one global, so every test holds `LOCK` and starts from a shut-down
//! system.

use super::*;
use core::ffi::CStr;
use std::sync::Mutex;

static LOCK: Mutex<()> = Mutex::new(());

mod stubs {
    use super::super::c::{LodChain, LodGenerationConfig, MeshHead};
    use std::sync::Mutex;

    /// Calls seen: ("simple"/"advanced"/"destroy", chain or source address).
    pub(super) static CALLS: Mutex<Vec<(&'static str, usize)>> = Mutex::new(Vec::new());

    fn record(what: &'static str, addr: usize) {
        CALLS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push((what, addr));
    }

    /// A chain whose LOD 0 is `source` and LOD i+1 is `source` too, with
    /// switch distance `ratios[i]`. Leaked on purpose; destroy only records.
    fn chain_from(source: *const MeshHead, ratios: &[f32]) -> *mut LodChain {
        // SAFETY: an all-zero chain is valid.
        let mut chain: LodChain = unsafe { core::mem::zeroed() };
        chain.lods[0] = source.cast_mut();
        chain.switch_distances[0] = 1.0;
        chain.lod_count = 1;
        for &r in ratios {
            let n = chain.lod_count as usize;
            chain.lods[n] = source.cast_mut();
            chain.switch_distances[n] = r;
            chain.lod_count += 1;
        }
        Box::into_raw(Box::new(chain))
    }

    #[unsafe(no_mangle)]
    unsafe extern "C" fn lod_generate_chain(
        source: *const MeshHead,
        ratios: *const f32,
        count: u32,
    ) -> *mut LodChain {
        record("simple", source as usize);
        if source.is_null() || ratios.is_null() || count == 0 {
            return core::ptr::null_mut();
        }
        // SAFETY: the tests pass `count` readable floats.
        let r = unsafe { core::slice::from_raw_parts(ratios, count.min(7) as usize) };
        chain_from(source, r)
    }

    #[unsafe(no_mangle)]
    unsafe extern "C" fn lod_generate_chain_advanced(
        source: *const MeshHead,
        config: *const LodGenerationConfig,
    ) -> *mut LodChain {
        record("advanced", source as usize);
        if source.is_null() || config.is_null() {
            return core::ptr::null_mut();
        }
        // SAFETY: a live config.
        let r = unsafe { (*config).reduction_ratios };
        chain_from(source, &r)
    }

    #[unsafe(no_mangle)]
    unsafe extern "C" fn lod_chain_destroy(chain: *mut LodChain) {
        record("destroy", chain as usize);
    }
}

fn fresh() -> std::sync::MutexGuard<'static, ()> {
    let guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    // SAFETY: tests hold LOCK.
    unsafe {
        lod_system_shutdown();
        lod_system_set_global_bias(0.0);
        lod_system_disable_force_lod();
    }
    stubs::CALLS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
    guard
}

fn calls() -> Vec<(&'static str, usize)> {
    stubs::CALLS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

fn mesh(vertices: u32, indices: u32) -> Box<MeshHead> {
    // SAFETY: an all-zero mesh head is valid.
    let mut m: Box<MeshHead> = Box::new(unsafe { core::mem::zeroed() });
    m.vertex_count = vertices;
    m.index_count = indices;
    m
}

fn chain(lods: &[*mut MeshHead], switches: &[f32]) -> *mut LodChain {
    // SAFETY: an all-zero chain is valid.
    let mut c: LodChain = unsafe { core::mem::zeroed() };
    for (i, (&l, &s)) in lods.iter().zip(switches).enumerate() {
        c.lods[i] = l;
        c.switch_distances[i] = s;
    }
    c.lod_count = lods.len() as u32;
    Box::into_raw(Box::new(c))
}

#[test]
fn layout_matches_c() {
    #[cfg(target_pointer_width = "64")]
    {
        assert_eq!(size_of::<LodChain>(), 176);
        assert_eq!(core::mem::offset_of!(LodChain, lod_count), 128);
        assert_eq!(core::mem::offset_of!(MeshHead, vertex_count), 80);
        assert_eq!(core::mem::offset_of!(MeshHead, index_count), 96);
    }
    assert_eq!(size_of::<LodGenerationConfig>(), 44);
}

#[test]
fn everything_fails_before_init() {
    let _g = fresh();
    let m = mesh(3, 3);
    let (mut a, mut b, mut c) = (7u32, 7u32, 7u32);
    // SAFETY: tests hold LOCK.
    unsafe {
        assert_eq!(lod_system_register_mesh(&*m, c"x".as_ptr()), u32::MAX);
        assert!(!lod_system_unregister_mesh(0));
        assert!(lod_system_select_lod(0, 1.0).is_null());
        assert!(lod_system_get_lod_chain(0).is_null());
        assert!(!lod_system_generate_lods(0, ptr::null()));
        assert!(!lod_system_generate_lods_simple(0, ptr::null(), 0));
        assert!(!lod_system_set_lod_chain(0, ptr::null_mut()));
        assert_eq!(lod_system_get_current_lod(0), 0);
        lod_system_get_statistics(&mut a, &mut b, &mut c);
    }
    assert_eq!((a, b, c), (7, 7, 7));
    assert!(calls().is_empty());
}

#[test]
fn register_ids_and_names() {
    let _g = fresh();
    let m = mesh(3, 3);
    // SAFETY: tests hold LOCK.
    unsafe {
        assert_eq!(lod_system_init(), 0);
        assert_eq!(lod_system_init(), 0);
        assert_eq!(
            lod_system_register_mesh(ptr::null(), c"n".as_ptr()),
            u32::MAX
        );
        assert_eq!(lod_system_register_mesh(&*m, c"a".as_ptr()), 0);
        assert_eq!(lod_system_register_mesh(&*m, ptr::null()), 1);
        let long = [b'q'; 80];
        let mut long_c = long.to_vec();
        long_c.push(0);
        assert_eq!(lod_system_register_mesh(&*m, long_c.as_ptr().cast()), 2);
        let s = state();
        let e1 = &*s.mesh_entries.add(1);
        assert_eq!(CStr::from_ptr(e1.name.as_ptr()).to_bytes(), b"mesh_1");
        let e2 = &*s.mesh_entries.add(2);
        assert_eq!(CStr::from_ptr(e2.name.as_ptr()).to_bytes().len(), 63);
        assert!(lod_system_unregister_mesh(1));
        assert!(!lod_system_unregister_mesh(1));
        assert_eq!(lod_system_register_mesh(&*m, c"b".as_ptr()), 3);
        let mut total = 0;
        lod_system_get_statistics(&mut total, ptr::null_mut(), ptr::null_mut());
        assert_eq!(total, 3);
        lod_system_shutdown();
        assert_eq!(lod_system_init(), 0);
        assert_eq!(lod_system_register_mesh(&*m, c"a".as_ptr()), 0);
    }
}

#[test]
fn table_grows_past_initial_capacity() {
    let _g = fresh();
    let m = mesh(3, 3);
    // SAFETY: tests hold LOCK.
    unsafe {
        lod_system_init();
        for i in 0..2100u32 {
            assert_eq!(lod_system_register_mesh(&*m, ptr::null()), i);
        }
        assert_eq!(state().mesh_capacity, 4096);
        assert!(lod_system_unregister_mesh(0));
        assert_eq!(lod_system_get_current_lod(2099), 0);
        assert!(lod_system_select_lod(2099, 0.5) == (&*m as *const MeshHead).cast_mut());
    }
}

#[test]
fn selection_bias_and_switches() {
    let _g = fresh();
    let (mut l0, mut l1, mut l2) = (mesh(300, 90), mesh(120, 36), mesh(40, 12));
    let (p0, p1, p2): (*mut MeshHead, *mut MeshHead, *mut MeshHead) =
        (&mut *l0, &mut *l1, &mut *l2);
    // SAFETY: tests hold LOCK.
    unsafe {
        lod_system_init();
        let id = lod_system_register_mesh(p0, c"hero".as_ptr());
        assert_eq!(lod_system_select_lod(id, 0.9), p0);
        let ch = chain(&[p0, p1, p2], &[1.0, 0.5, 0.25]);
        assert!(lod_system_set_lod_chain(id, ch));
        assert_eq!(lod_system_get_lod_chain(id), ch);
        assert_eq!(lod_system_select_lod(id, 0.5), p0);
        assert_eq!(lod_system_select_lod(id, 0.49), p1);
        assert_eq!(lod_system_get_current_lod(id), 1);
        assert_eq!(lod_system_select_lod(id, 0.2), p2);
        assert_eq!(lod_system_select_lod(id, 0.9), p0);
        let mut sw = 0;
        lod_system_get_statistics(ptr::null_mut(), ptr::null_mut(), &mut sw);
        assert_eq!(sw, 3);
        lod_system_set_global_bias(-0.25);
        assert_eq!(lod_system_select_lod(id, 0.6), p1);
        lod_system_set_global_bias(0.0);
        lod_system_force_lod_level(99);
        assert_eq!(lod_system_select_lod(id, 0.9), p2);
        lod_system_force_lod_level(0);
        assert_eq!(lod_system_select_lod(id, 0.0), p0);
        lod_system_disable_force_lod();
        assert_eq!(lod_system_get_current_lod(id), 1);
        lod_system_set_global_hysteresis(-0.5);
        lod_system_set_global_hysteresis(f32::NAN);
        assert_eq!(state().global_hysteresis, 0.1);
        lod_system_set_global_hysteresis(1.0);
        assert_eq!(state().global_hysteresis, 1.0);
        // Same chain again: destroyed, then installed anyway.
        assert!(lod_system_set_lod_chain(id, ch));
        assert_eq!(calls(), vec![("destroy", ch as usize)]);
        drop(Box::from_raw(ch));
    }
}

#[test]
fn generation_overwrites_and_failure_clears() {
    let _g = fresh();
    let mut m = mesh(10, 30);
    let p: *mut MeshHead = &mut *m;
    let ratios = [0.5f32, 0.25];
    // SAFETY: tests hold LOCK.
    unsafe {
        lod_system_init();
        let id = lod_system_register_mesh(p, ptr::null());
        assert!(!lod_system_generate_lods_simple(42, ratios.as_ptr(), 2));
        assert!(lod_system_generate_lods_simple(id, ratios.as_ptr(), 2));
        let first = lod_system_get_lod_chain(id);
        assert_eq!((*first).lod_count, 3);
        let mut cfg: LodGenerationConfig = core::mem::zeroed();
        cfg.reduction_ratios = [0.75, 0.5, 0.25, 0.1];
        assert!(lod_system_generate_lods(id, &cfg));
        assert_eq!((*lod_system_get_lod_chain(id)).lod_count, 5);
        assert!(!lod_system_generate_lods(id, ptr::null()));
        assert!(lod_system_get_lod_chain(id).is_null());
        // No destroy for the two overwritten chains.
        assert!(calls().iter().all(|c| c.0 != "destroy"));
        assert!(lod_system_generate_lods_simple(id, ratios.as_ptr(), 2));
        let last = lod_system_get_lod_chain(id);
        let mut with = 0;
        lod_system_get_statistics(ptr::null_mut(), &mut with, ptr::null_mut());
        assert_eq!(with, 1);
        lod_system_shutdown();
        assert_eq!(calls().last(), Some(&("destroy", last as usize)));
    }
}

#[test]
fn float_to_u32_cases() {
    assert_eq!(float_to_u32(2.0), 2);
    assert_eq!(float_to_u32(4_294_967_040.0), 4_294_967_040);
    #[cfg(not(target_arch = "aarch64"))]
    assert_eq!(float_to_u32(4_294_967_296.0), 0);
    #[cfg(target_arch = "aarch64")]
    assert_eq!(float_to_u32(4_294_967_296.0), u32::MAX);
}

#[test]
fn printing_does_not_crash() {
    let _g = fresh();
    let mut m = mesh(9, 9);
    let p: *mut MeshHead = &mut *m;
    // SAFETY: tests hold LOCK.
    unsafe {
        lod_system_print_statistics();
        lod_system_init();
        let id = lod_system_register_mesh(p, c"m".as_ptr());
        lod_system_print_mesh_info(id);
        lod_system_print_mesh_info(77);
        let ch = chain(&[p, p], &[1.0, 0.5]);
        lod_system_set_lod_chain(id, ch);
        lod_system_force_lod_level(1);
        lod_system_print_statistics();
        lod_system_print_mesh_info(id);
        lod_system_shutdown();
        drop(Box::from_raw(ch));
    }
}
