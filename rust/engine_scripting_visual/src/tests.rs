//! Unit tests for the graph port. The C comparison lives in
//! `tests/parity/visual_scripting_parity_test.c`.

use core::ffi::{CStr, c_char};
use core::ptr;
use std::sync::{Mutex, MutexGuard};

use crate::test_stubs::{ALLOCS, FAIL_SIZE};
use crate::*;

/// The allocator log and failure switch are process-wide.
static SERIAL: Mutex<()> = Mutex::new(());

fn serial() -> MutexGuard<'static, ()> {
    let guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    ALLOCS.lock().unwrap().clear();
    *FAIL_SIZE.lock().unwrap() = None;
    guard
}

unsafe fn node<'a>(g: *mut VSGraph, id: u32) -> &'a mut VSNode {
    // SAFETY: the tests only ask for ids below node_capacity.
    unsafe { &mut *(*g).nodes.add(id as usize) }
}

fn title(n: &VSNode) -> &CStr {
    // SAFETY: title is NUL-terminated within the array in these tests.
    unsafe { CStr::from_ptr(n.title.as_ptr()) }
}

#[test]
fn create_allocates_like_c_and_destroy_tolerates_null() {
    let _g = serial();
    // SAFETY: plain create/destroy.
    unsafe {
        let g = vs_graph_create();
        assert!(!g.is_null());
        assert_eq!(
            *ALLOCS.lock().unwrap(),
            vec![(40, 4, 8), (64 * 1408, 4, 9), (128 * 8, 4, 9)]
        );
        assert_eq!(((*g).node_count, (*g).node_capacity), (0, 64));
        assert_eq!(((*g).link_count, (*g).link_capacity), (0, 128));
        assert_eq!((*g).current_node, 0);
        vs_graph_destroy(g);
        vs_graph_destroy(ptr::null_mut());
    }
}

#[test]
fn failed_graph_allocation_returns_null() {
    let _g = serial();
    *FAIL_SIZE.lock().unwrap() = Some(40);
    // SAFETY: create returns null instead of writing through it.
    unsafe { assert!(vs_graph_create().is_null()) };
}

#[test]
fn failed_node_array_leaves_it_null_and_add_node_refuses() {
    let _g = serial();
    *FAIL_SIZE.lock().unwrap() = Some(64 * 1408);
    // SAFETY: graph with a null node array.
    unsafe {
        let g = vs_graph_create();
        assert!((*g).nodes.is_null() && !(*g).links.is_null());
        assert_eq!(vs_graph_add_node(g, c"x".as_ptr(), 0), VS_INVALID_NODE);
        vs_graph_destroy(g);
    }
}

#[test]
fn pins_are_generated_per_type() {
    let _g = serial();
    // SAFETY: a fresh graph.
    unsafe {
        let g = vs_graph_create();
        assert_eq!(
            vs_graph_add_node(g, c"Event: Start".as_ptr(), VS_NODE_ENTRY),
            0
        );
        assert_eq!(
            vs_graph_add_node(g, c"Print String".as_ptr(), VS_NODE_PRINT),
            1
        );
        assert_eq!(vs_graph_add_node(g, c"Add".as_ptr(), VS_NODE_ADD_FLOAT), 2);

        let entry = node(g, 0);
        assert_eq!((entry.input_count, entry.output_count), (0, 1));
        assert_eq!(entry.outputs[0].id, 1);
        assert_eq!(entry.outputs[0].direction, VS_PIN_OUTPUT);
        assert_eq!(title(entry), c"Event: Start");

        let print = node(g, 1);
        assert_eq!((print.input_count, print.output_count), (2, 1));
        let ids: Vec<u32> = [print.inputs[0], print.inputs[1], print.outputs[0]]
            .iter()
            .map(|p| p.id)
            .collect();
        assert_eq!(ids, vec![0x1_0001, 0x1_0002, 0x1_0003]);
        assert_eq!(print.inputs[1].type_, VS_PIN_STRING);
        assert!(print.inputs.iter().take(2).all(|p| p.node_id == 1));

        let add = node(g, 2);
        assert_eq!((add.input_count, add.output_count, add.type_id), (0, 0, 2));
        vs_graph_destroy(g);
    }
}

#[test]
fn title_is_strncpy_63() {
    let _g = serial();
    // SAFETY: a fresh graph; the slot is poisoned before the add.
    unsafe {
        let g = vs_graph_create();
        node(g, 0).title = [b'Z' as c_char; 64];
        let long = [b'a'; 80];
        let mut s = long.to_vec();
        s.push(0);
        vs_graph_add_node(g, s.as_ptr().cast(), 9);
        let n = node(g, 0);
        assert!(n.title[..63].iter().all(|&c| c == b'a' as c_char));
        assert_eq!(n.title[63], b'Z' as c_char, "byte 63 is not written");

        node(g, 1).title = [b'Z' as c_char; 64];
        vs_graph_add_node(g, c"hi".as_ptr(), 9);
        let n1 = node(g, 1);
        assert_eq!(&n1.title[..3], &[b'h' as c_char, b'i' as c_char, 0]);
        assert!(n1.title[3..63].iter().all(|&c| c == 0), "zero padded");
        assert_eq!(n1.title[63], b'Z' as c_char);
        vs_graph_destroy(g);
    }
}

#[test]
fn full_graph_returns_invalid() {
    let _g = serial();
    // SAFETY: a fresh graph.
    unsafe {
        let g = vs_graph_create();
        for i in 0..64 {
            assert_eq!(vs_graph_add_node(g, c"n".as_ptr(), VS_NODE_PRINT), i);
        }
        assert_eq!(
            vs_graph_add_node(g, c"n".as_ptr(), VS_NODE_PRINT),
            VS_INVALID_NODE
        );
        assert_eq!((*g).node_count, 64);
        vs_graph_destroy(g);
        assert_eq!(
            vs_graph_add_node(ptr::null_mut(), c"n".as_ptr(), 0),
            VS_INVALID_NODE
        );
    }
}

#[test]
fn connect_marks_pins_and_stops_at_capacity() {
    let _g = serial();
    // SAFETY: a fresh graph.
    unsafe {
        let g = vs_graph_create();
        vs_graph_add_node(g, c"e".as_ptr(), VS_NODE_ENTRY);
        vs_graph_add_node(g, c"p".as_ptr(), VS_NODE_PRINT);
        vs_graph_connect(g, 1, 0x1_0001);
        assert!(node(g, 0).outputs[0].is_connected);
        assert!(node(g, 1).inputs[0].is_connected);
        assert!(!node(g, 1).inputs[1].is_connected);
        // Unknown pins still make a link.
        vs_graph_connect(g, 0xDEAD, 0xBEEF);
        assert_eq!((*g).link_count, 2);
        for _ in 2..200 {
            vs_graph_connect(g, 7, 8);
        }
        assert_eq!((*g).link_count, 128);
        vs_graph_destroy(g);
        vs_graph_connect(ptr::null_mut(), 1, 2);
    }
}

#[test]
fn execute_follows_first_link_and_records_current_node() {
    let _g = serial();
    // SAFETY: a fresh graph.
    unsafe {
        let g = vs_graph_create();
        let e = vs_graph_add_node(g, c"Entry".as_ptr(), VS_NODE_ENTRY);
        let a = vs_graph_add_node(g, c"A".as_ptr(), VS_NODE_PRINT);
        let b = vs_graph_add_node(g, c"B".as_ptr(), VS_NODE_PRINT);
        // Two links from the entry: the first one wins.
        vs_graph_connect(g, node(g, e).outputs[0].id, node(g, b).inputs[0].id);
        vs_graph_connect(g, node(g, e).outputs[0].id, node(g, a).inputs[0].id);
        vs_graph_execute(g, e);
        assert_eq!((*g).current_node, b);

        // Unknown entry: no walk, current_node unchanged.
        (*g).current_node = 77;
        vs_graph_execute(g, 3);
        assert_eq!((*g).current_node, 77);
        vs_graph_execute(ptr::null_mut(), 0);

        // A link into a pin that does not exist ends the flow.
        vs_graph_connect(g, node(g, a).outputs[0].id, 0xABCD);
        vs_graph_execute(g, a);
        assert_eq!((*g).current_node, a);
        vs_graph_destroy(g);
    }
}
