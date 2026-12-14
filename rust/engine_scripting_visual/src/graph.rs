//! The graph API of `scripting/visual_scripting.c`.

use core::ffi::{c_char, c_int};
use core::mem::size_of;
use core::ptr;
use std::io::Write as _;

use crate::c;
use crate::types::{
    VS_INVALID_NODE, VS_NODE_ENTRY, VS_NODE_PRINT, VS_PIN_FLOW, VS_PIN_INPUT, VS_PIN_OUTPUT,
    VS_PIN_STRING, VSGraph, VSLink, VSNode, VSNodeID, VSPin, VSPinDefault, VSPinID, Vec3Storage,
};

/// Initial node slots (`node_capacity`); the arrays never grow.
const NODE_CAPACITY: u32 = 64;
/// Initial link slots (`link_capacity`).
const LINK_CAPACITY: u32 = 128;
/// Length of `VSNode::inputs` / `outputs`.
const MAX_PINS: u32 = 8;
/// Bytes `strncpy` writes into `VSNode::title` (the last byte is left alone).
const TITLE_COPY: usize = 63;

/// A pin as the C compound literal `(VSPin){.id, .type, .direction}` builds
/// it: every other field zero.
fn pin(id: VSPinID, type_: u32, direction: u32) -> VSPin {
    VSPin {
        id,
        node_id: 0,
        name: [0; 32],
        type_,
        direction,
        default_value: VSPinDefault {
            v3_val: Vec3Storage { f: [0.0; 4] },
        },
        is_connected: false,
    }
}

/// A pin count as an index bound. C trusts the stored count; a count above
/// 8 (only possible if a caller wrote one) would index past the array, so
/// the port stops at 8.
fn pin_bound(count: u32) -> usize {
    count.min(MAX_PINS) as usize
}

/// `get_node`: the node with this id, or null for a null graph or an id at
/// or past `node_count`.
unsafe fn get_node(graph: *mut VSGraph, id: VSNodeID) -> *mut VSNode {
    if graph.is_null() {
        return ptr::null_mut();
    }
    // SAFETY: the caller passes a live graph.
    let g = unsafe { &*graph };
    if id >= g.node_count || g.nodes.is_null() {
        return ptr::null_mut();
    }
    // SAFETY: id < node_count <= node_capacity, the length of `nodes`.
    unsafe { g.nodes.add(id as usize) }
}

/// `get_pin`: the first pin with this id, searching the nodes in order and
/// each node's inputs before its outputs. Null if none matches.
unsafe fn get_pin(graph: *mut VSGraph, id: VSPinID) -> *mut VSPin {
    // SAFETY: the caller passes a live graph.
    let g = unsafe { &*graph };
    if g.nodes.is_null() {
        return ptr::null_mut();
    }
    for i in 0..g.node_count as usize {
        // SAFETY: i < node_count <= node_capacity.
        let node = unsafe { &mut *g.nodes.add(i) };
        for p in &mut node.inputs[..pin_bound(node.input_count)] {
            if p.id == id {
                return p;
            }
        }
        for p in &mut node.outputs[..pin_bound(node.output_count)] {
            if p.id == id {
                return p;
            }
        }
    }
    ptr::null_mut()
}

/// `vs_graph_create`: a graph with room for 64 nodes and 128 links.
///
/// C dereferences the `MALLOC` result unchecked; the port returns null when
/// the allocator fails. A failed `CALLOC` leaves that array null, as in C.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn vs_graph_create() -> *mut VSGraph {
    // SAFETY: allocator calls; the graph block is checked before use.
    unsafe {
        let graph = c::malloc(size_of::<VSGraph>(), c"vs_graph_create").cast::<VSGraph>();
        if graph.is_null() {
            return ptr::null_mut();
        }
        ptr::write_bytes(graph, 0, 1);
        let g = &mut *graph;

        g.node_capacity = NODE_CAPACITY;
        g.nodes = c::calloc(
            g.node_capacity as usize,
            size_of::<VSNode>(),
            c"vs_graph_create",
        )
        .cast();

        g.link_capacity = LINK_CAPACITY;
        g.links = c::calloc(
            g.link_capacity as usize,
            size_of::<VSLink>(),
            c"vs_graph_create",
        )
        .cast();

        graph
    }
}

/// `vs_graph_destroy`: frees the node and link arrays (when non-null), then
/// the graph. Null is ignored.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn vs_graph_destroy(graph: *mut VSGraph) {
    if graph.is_null() {
        return;
    }
    // SAFETY: the caller passes a graph from vs_graph_create.
    unsafe {
        let g = &*graph;
        if !g.nodes.is_null() {
            c::free(g.nodes.cast(), c"vs_graph_destroy");
        }
        if !g.links.is_null() {
            c::free(g.links.cast(), c"vs_graph_destroy");
        }
        c::free(graph.cast(), c"vs_graph_destroy");
    }
}

/// `vs_graph_add_node`: takes the next node slot, copies the title
/// (`strncpy` of 63 bytes: zero-padded, the 64th byte untouched) and
/// generates the pins for the entry and print node types. Returns the new
/// id, or `0xFFFFFFFF` when the graph is full.
///
/// Fields the call does not set (position, and the pin arrays and counts of
/// other node types) keep whatever the slot held. C crashes on a null graph,
/// node array or title; the port returns `0xFFFFFFFF` for the first two and
/// leaves the title as it was for the third.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn vs_graph_add_node(
    graph: *mut VSGraph,
    title: *const c_char,
    type_id: u32,
) -> VSNodeID {
    if graph.is_null() {
        return VS_INVALID_NODE;
    }
    // SAFETY: the caller passes a live graph.
    let g = unsafe { &mut *graph };
    if g.node_count >= g.node_capacity || g.nodes.is_null() {
        return VS_INVALID_NODE;
    }

    let id = g.node_count;
    g.node_count += 1;
    // SAFETY: id < node_capacity, the length of `nodes`.
    let node = unsafe { &mut *g.nodes.add(id as usize) };
    node.id = id;
    node.type_id = type_id;
    if !title.is_null() {
        let mut ended = false;
        for (i, slot) in node.title[..TITLE_COPY].iter_mut().enumerate() {
            // SAFETY: reads stop at the title's terminator.
            let ch = if ended { 0 } else { unsafe { *title.add(i) } };
            ended = ch == 0;
            *slot = ch;
        }
    }

    // Auto-generate pins based on type (the C "mock" registry).
    if type_id == VS_NODE_PRINT {
        // [In Flow] [In String] -> [Out Flow]
        node.inputs[0] = pin((id << 16) | 1, VS_PIN_FLOW, VS_PIN_INPUT);
        node.inputs[1] = pin((id << 16) | 2, VS_PIN_STRING, VS_PIN_INPUT);
        node.input_count = 2;

        node.outputs[0] = pin((id << 16) | 3, VS_PIN_FLOW, VS_PIN_OUTPUT);
        node.output_count = 1;
    } else if type_id == VS_NODE_ENTRY {
        // -> [Out Flow]
        node.outputs[0] = pin((id << 16) | 1, VS_PIN_FLOW, VS_PIN_OUTPUT);
        node.output_count = 1;
    }

    // Pins record their owner so follow_flow can reach the node a link targets.
    let inputs = pin_bound(node.input_count);
    for p in &mut node.inputs[..inputs] {
        p.node_id = id;
    }
    let outputs = pin_bound(node.output_count);
    for p in &mut node.outputs[..outputs] {
        p.node_id = id;
    }

    id
}

/// `vs_graph_connect`: appends the link `from -> to` (unchecked: any ids,
/// duplicates allowed) and marks the first pin found with each id as
/// connected. Ignored when the link array is full. C crashes on a null
/// graph or link array; the port ignores the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn vs_graph_connect(graph: *mut VSGraph, from: VSPinID, to: VSPinID) {
    if graph.is_null() {
        return;
    }
    // SAFETY: the caller passes a live graph.
    unsafe {
        let g = &mut *graph;
        if g.link_count >= g.link_capacity || g.links.is_null() {
            return;
        }

        let link = &mut *g.links.add(g.link_count as usize);
        g.link_count += 1;
        link.from_pin = from; // Output
        link.to_pin = to; // Input

        let p1 = get_pin(graph, from);
        let p2 = get_pin(graph, to);
        if !p1.is_null() {
            (*p1).is_connected = true;
        }
        if !p2.is_null() {
            (*p2).is_connected = true;
        }
    }
}

/// `follow_flow`: the node owning the input pin of the first link that
/// leaves output `flow_output_idx`, or null at the end of the flow.
unsafe fn follow_flow(
    graph: *mut VSGraph,
    current: *mut VSNode,
    flow_output_idx: u32,
) -> *mut VSNode {
    // SAFETY: the caller passes a live graph and one of its nodes.
    unsafe {
        let node = &*current;
        if flow_output_idx >= node.output_count || flow_output_idx >= MAX_PINS {
            return ptr::null_mut();
        }
        let out_pin_id = node.outputs[flow_output_idx as usize].id;

        let g = &*graph;
        for i in 0..g.link_count as usize {
            let link = &*g.links.add(i);
            if link.from_pin == out_pin_id {
                // Found the execution link; find the target node.
                let target_pin = get_pin(graph, link.to_pin);
                if !target_pin.is_null() {
                    return get_node(graph, (*target_pin).node_id);
                }
            }
        }
        ptr::null_mut()
    }
}

/// `vs_graph_execute`: walks the flow from `entry_node_id`, following
/// output 0 of each node while it is a flow pin, and records each visited
/// node in `current_node`. Prints a start and a finish line to `stdout`, or
/// an error line to `stderr` for a null graph or an unknown entry node.
///
/// As in C, a flow cycle loops forever.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn vs_graph_execute(graph: *mut VSGraph, entry_node_id: VSNodeID) {
    // SAFETY: the caller passes a live graph (or null, which get_node
    // handles).
    unsafe {
        let mut current = get_node(graph, entry_node_id);
        // get_node returns null for a null graph or an out-of-range id.
        if current.is_null() {
            // fprintf(stderr, ...): stderr is unbuffered, as here.
            let _ = std::io::stderr()
                .write_all(format!("VS: Invalid entry node {entry_node_id}\n").as_bytes());
            return;
        }

        c::printf(
            c"VS: Start execution at node %d (%s)\n".as_ptr(),
            entry_node_id as c_int,
            (*current).title.as_ptr(),
        );

        // Simple interpreter loop.
        while !current.is_null() {
            (*graph).current_node = (*current).id;
            // VS_NODE_PRINT would pull its inputs here; C does nothing yet.

            // Output 0 is the execution flow when it is a flow pin.
            let node = &*current;
            current = if node.output_count > 0 && node.outputs[0].type_ == VS_PIN_FLOW {
                follow_flow(graph, current, 0)
            } else {
                ptr::null_mut()
            };
        }

        c::printf(c"VS: Execution finished\n".as_ptr());
    }
}
