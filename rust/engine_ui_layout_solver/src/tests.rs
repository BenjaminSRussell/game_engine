//! Unit tests with recording stubs for the C functions the solver calls.
//! The C-against-Rust comparison is `tests/parity/layout_solver_parity_test.c`.

use crate::*;
use core::ffi::{c_char, c_int};
use core::mem::{offset_of, size_of};
use core::ptr;
use std::sync::Mutex;

#[derive(Clone, Debug, PartialEq)]
enum Ev {
    Flex(u32, u32, u32),
    Grid(u32, u32, u32),
    Register(u32),
    Cache(u32, [u32; 4]),
    Time,
    Log(c_int),
}

static EVENTS: Mutex<Vec<Ev>> = Mutex::new(Vec::new());
static CLOCK: Mutex<(u64, u64)> = Mutex::new((0, 0));
/// Serialises the tests: the stubs share global state.
static SERIAL: Mutex<()> = Mutex::new(());

fn push(ev: Ev) {
    EVENTS.lock().unwrap().push(ev);
}

fn take_events() -> Vec<Ev> {
    std::mem::take(&mut *EVENTS.lock().unwrap())
}

fn set_clock(start: u64, step: u64) {
    *CLOCK.lock().unwrap() = (start, step);
}

/// Gives every child of `e` the size (w * fw, h * fh).
unsafe fn size_children(e: *mut UIElement, w: f32, h: f32, fw: f32, fh: f32) {
    unsafe {
        for i in 0..(*e).child_count {
            let c = *(*e).children.add(i as usize);
            if !c.is_null() {
                (*c).layout.size = Size {
                    width: w * fw,
                    height: h * fh,
                };
            }
        }
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn flexbox_layout(e: *mut UIElement, w: f32, h: f32) {
    unsafe {
        push(Ev::Flex((*e).id, w.to_bits(), h.to_bits()));
        size_children(e, w, h, 0.5, 0.25);
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn grid_layout(e: *mut UIElement, w: f32, h: f32) {
    unsafe {
        push(Ev::Grid((*e).id, w.to_bits(), h.to_bits()));
        size_children(e, w, h, 0.25, 0.5);
    }
}

#[unsafe(no_mangle)]
extern "C" fn layout_invalidation_register_element(_s: *mut LayoutInvalidationSystem, id: u32) {
    push(Ev::Register(id));
}

#[unsafe(no_mangle)]
extern "C" fn layout_invalidation_cache_layout(
    _s: *mut LayoutInvalidationSystem,
    id: u32,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
) {
    push(Ev::Cache(
        id,
        [x.to_bits(), y.to_bits(), w.to_bits(), h.to_bits()],
    ));
}

#[unsafe(no_mangle)]
extern "C" fn get_time_nanos() -> u64 {
    push(Ev::Time);
    let mut c = CLOCK.lock().unwrap();
    let now = c.0;
    c.0 = c.0.wrapping_add(c.1);
    now
}

/// Non-variadic stand-in: the arguments after the format are not read.
#[unsafe(no_mangle)]
extern "C" fn unified_logger_log(
    level: c_int,
    _category: c_int,
    _file: *const c_char,
    _line: c_int,
    _function: *const c_char,
    _format: *const c_char,
) {
    push(Ev::Log(level));
}

/// A test tree node, heap-allocated so its address is stable.
struct Node {
    el: Box<UIElement>,
    kids: Vec<*mut UIElement>,
}

fn element(id: u32, layout_type: LayoutType) -> Node {
    // SAFETY: all-zero is a valid UIElement (NULL pointers, zero numbers).
    let mut el: Box<UIElement> = Box::new(unsafe { core::mem::zeroed() });
    el.id = id;
    el.layout_type = layout_type;
    el.visible = true;
    Node {
        el,
        kids: Vec::new(),
    }
}

impl Node {
    fn ptr(&mut self) -> *mut UIElement {
        &mut *self.el
    }
    fn set_children(&mut self, kids: Vec<*mut UIElement>) {
        self.kids = kids;
        self.el.children = self.kids.as_mut_ptr();
        self.el.child_count = self.kids.len() as u32;
        self.el.child_capacity = self.kids.len() as u32;
    }
}

#[test]
fn layouts_match_the_c_headers() {
    assert_eq!(size_of::<UIElement>(), 384);
    assert_eq!(offset_of!(UIElement, layout_type), 16);
    assert_eq!(offset_of!(UIElement, flex_item), 20);
    assert_eq!(offset_of!(UIElement, grid_item), 52);
    assert_eq!(offset_of!(UIElement, layout), 228);
    assert_eq!(offset_of!(UIElement, margin), 268);
    assert_eq!(offset_of!(UIElement, parent), 344);
    assert_eq!(offset_of!(UIElement, children), 352);
    assert_eq!(offset_of!(UIElement, child_count), 360);
    assert_eq!(offset_of!(UIElement, visible), 368);
    assert_eq!(offset_of!(UIElement, z_index), 372);
    assert_eq!(size_of::<LayoutResult>(), 40);
    assert_eq!(size_of::<GridPlacement>(), 176);
    assert_eq!(size_of::<LayoutSolverStats>(), 16);
    assert_eq!(size_of::<LayoutSolver>(), 32);
    assert_eq!(offset_of!(LayoutSolver, debug_mode), 24);
}

#[test]
fn null_arguments_are_ignored() {
    let _g = SERIAL.lock().unwrap();
    take_events();
    unsafe {
        layout_solver_destroy(ptr::null_mut());
        layout_solver_set_invalidation_system(ptr::null_mut(), ptr::null_mut());
        layout_solver_set_debug(ptr::null_mut(), true);
        layout_solver_solve(ptr::null_mut(), ptr::null_mut(), 1.0, 1.0);
        layout_solver_update(ptr::null_mut(), ptr::null_mut());
        layout_solver_reset_stats(ptr::null_mut());
        assert_eq!(
            layout_solver_get_stats(ptr::null()),
            LayoutSolverStats::default()
        );
        let s = layout_solver_create();
        assert!(!s.is_null());
        layout_solver_solve(s, ptr::null_mut(), 1.0, 1.0);
        layout_solver_update(s, ptr::null_mut());
        assert_eq!(layout_solver_get_stats(s), LayoutSolverStats::default());
        layout_solver_destroy(s);
    }
    assert!(take_events().is_empty());
}

#[test]
fn create_is_zeroed_and_setters_store() {
    unsafe {
        let s = layout_solver_create();
        assert!((*s).invalidation_system.is_null());
        assert!(!(*s).debug_mode);
        let fake = ptr::dangling_mut::<LayoutInvalidationSystem>();
        layout_solver_set_invalidation_system(s, fake);
        layout_solver_set_debug(s, true);
        assert_eq!((*s).invalidation_system, fake);
        assert!((*s).debug_mode);
        layout_solver_set_invalidation_system(s, ptr::null_mut());
        assert!((*s).invalidation_system.is_null());
        layout_solver_destroy(s);
    }
}

#[test]
fn walks_the_tree_in_c_order_with_parent_given_sizes() {
    let _g = SERIAL.lock().unwrap();
    take_events();
    set_clock(1_000, 250_000);
    let mut leaf_a = element(3, LAYOUT_TYPE_NONE);
    let mut leaf_b = element(4, LAYOUT_TYPE_CONSTRAINT);
    let mut hidden = element(5, LAYOUT_TYPE_FLEX);
    hidden.el.visible = false;
    let mut grid = element(2, LAYOUT_TYPE_GRID);
    grid.set_children(vec![leaf_a.ptr(), ptr::null_mut(), leaf_b.ptr()]);
    let mut odd = element(6, 99);
    let mut root = element(1, LAYOUT_TYPE_FLEX);
    root.set_children(vec![grid.ptr(), hidden.ptr(), odd.ptr()]);
    root.el.layout.position = Position { x: 7.0, y: 8.0 };

    let fake = ptr::dangling_mut::<LayoutInvalidationSystem>();
    unsafe {
        let s = layout_solver_create();
        layout_solver_set_invalidation_system(s, fake);
        layout_solver_solve(s, root.ptr(), 200.0, 80.0);
        let st = layout_solver_get_stats(s);
        assert_eq!(st.total_elements_processed, 5);
        assert_eq!(st.total_layouts_computed, 2);
        assert_eq!(st.cache_hits, 0);
        layout_solver_reset_stats(s);
        assert_eq!(layout_solver_get_stats(s), LayoutSolverStats::default());
        layout_solver_destroy(s);
    }
    let b = |v: f32| v.to_bits();
    // Root flex gives children (100, 20); the grid gives its children (25, 10).
    let expected = vec![
        Ev::Register(1),
        Ev::Time,
        Ev::Flex(1, b(200.0), b(80.0)),
        Ev::Register(2),
        Ev::Time,
        Ev::Grid(2, b(100.0), b(20.0)),
        Ev::Register(3),
        Ev::Time,
        Ev::Cache(3, [0, 0, b(25.0), b(10.0)]),
        Ev::Time,
        Ev::Register(4),
        Ev::Time,
        Ev::Cache(4, [0, 0, b(25.0), b(10.0)]),
        Ev::Time,
        Ev::Cache(2, [0, 0, b(100.0), b(20.0)]),
        Ev::Time,
        Ev::Register(6),
        Ev::Time,
        Ev::Cache(6, [0, 0, b(100.0), b(20.0)]),
        Ev::Time,
        Ev::Cache(1, [b(7.0), b(8.0), 0, 0]),
        Ev::Time,
    ];
    assert_eq!(take_events(), expected);
}

#[test]
fn time_sum_matches_the_c_float_arithmetic() {
    let _g = SERIAL.lock().unwrap();
    take_events();
    // Steps above 2^24 so the u64 -> f32 conversion rounds.
    let step = 123_456_789_013u64;
    set_clock(5, step);
    let mut root = element(1, LAYOUT_TYPE_NONE);
    let mut kid = element(2, LAYOUT_TYPE_NONE);
    root.set_children(vec![kid.ptr()]);
    unsafe {
        let s = layout_solver_create();
        layout_solver_solve(s, root.ptr(), 1.0, 1.0);
        // Clock reads: root start (t0), kid start (t1), kid end (t2), root end (t3).
        let kid_ms = step as f32 / 1_000_000.0f32;
        let root_ms = (3 * step) as f32 / 1_000_000.0f32;
        let expected = 0.0f32 + kid_ms + root_ms;
        assert_eq!(
            layout_solver_get_stats(s).total_time_ms.to_bits(),
            expected.to_bits()
        );
        layout_solver_destroy(s);
    }
    take_events();
}

#[test]
fn clock_going_backwards_wraps_like_c() {
    let _g = SERIAL.lock().unwrap();
    take_events();
    set_clock(10, u64::MAX); // every read is one less than the previous
    let mut root = element(1, LAYOUT_TYPE_NONE);
    unsafe {
        let s = layout_solver_create();
        layout_solver_solve(s, root.ptr(), 1.0, 1.0);
        let expected = 0.0f32 + u64::MAX as f32 / 1_000_000.0f32;
        assert_eq!(
            layout_solver_get_stats(s).total_time_ms.to_bits(),
            expected.to_bits()
        );
        layout_solver_destroy(s);
    }
    take_events();
}

#[test]
fn update_uses_the_root_size_and_debug_logs_twice() {
    let _g = SERIAL.lock().unwrap();
    take_events();
    set_clock(0, 1);
    let mut root = element(9, LAYOUT_TYPE_GRID);
    root.el.layout.size = Size {
        width: -3.5,
        height: f32::INFINITY,
    };
    unsafe {
        let s = layout_solver_create();
        layout_solver_set_debug(s, true);
        layout_solver_update(s, root.ptr());
        layout_solver_destroy(s);
    }
    assert_eq!(
        take_events(),
        vec![
            Ev::Log(2),
            Ev::Time,
            Ev::Grid(9, (-3.5f32).to_bits(), f32::INFINITY.to_bits()),
            Ev::Time,
            Ev::Log(2),
        ]
    );
}

#[test]
fn hidden_root_does_nothing_but_still_logs() {
    let _g = SERIAL.lock().unwrap();
    take_events();
    let mut root = element(1, LAYOUT_TYPE_FLEX);
    root.el.visible = false;
    unsafe {
        let s = layout_solver_create();
        layout_solver_set_debug(s, true);
        layout_solver_solve(s, root.ptr(), 1.0, 1.0);
        assert_eq!(layout_solver_get_stats(s), LayoutSolverStats::default());
        layout_solver_destroy(s);
    }
    assert_eq!(take_events(), vec![Ev::Log(2), Ev::Log(2)]);
}
