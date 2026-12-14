//! The C structs of `include/scripting/visual_scripting.h`, with the same
//! layout. Callers (the node editor, the tests) read and write these fields
//! directly, so the layout is part of the ABI.

use core::ffi::{c_char, c_int};
use core::mem::{offset_of, size_of};

/// `VSNodeID`.
pub type VSNodeID = u32;
/// `VSPinID`.
pub type VSPinID = u32;

/// The value `vs_graph_add_node` returns when the graph is full.
pub const VS_INVALID_NODE: VSNodeID = 0xFFFF_FFFF;

/// `VS_NODE_ENTRY`: one flow output.
pub const VS_NODE_ENTRY: u32 = 0;
/// `VS_NODE_PRINT`: flow and string inputs, one flow output.
pub const VS_NODE_PRINT: u32 = 1;
/// `VS_NODE_ADD_FLOAT` (no pins are generated for it).
pub const VS_NODE_ADD_FLOAT: u32 = 2;
/// `VS_NODE_SET_TRANSFORM` (no pins are generated for it).
pub const VS_NODE_SET_TRANSFORM: u32 = 3;

/// `VSPinType` `VS_PIN_FLOW`.
pub const VS_PIN_FLOW: u32 = 0;
/// `VSPinType` `VS_PIN_STRING`.
pub const VS_PIN_STRING: u32 = 6;
/// `VSPinDirection` `VS_PIN_INPUT`.
pub const VS_PIN_INPUT: u32 = 0;
/// `VSPinDirection` `VS_PIN_OUTPUT`.
pub const VS_PIN_OUTPUT: u32 = 1;

/// The C `vec3` union (`core/math/types.h`): four floats, 16-byte aligned.
/// Only stored here, never passed by value, so the SIMD member is not needed.
#[repr(C, align(16))]
#[derive(Clone, Copy)]
pub struct Vec3Storage {
    /// x, y, z and the padding lane.
    pub f: [f32; 4],
}

/// The anonymous `default_value` union of `VSPin`.
#[repr(C)]
#[derive(Clone, Copy)]
pub union VSPinDefault {
    /// `b_val`.
    pub b_val: bool,
    /// `i_val`.
    pub i_val: c_int,
    /// `f_val`.
    pub f_val: f32,
    /// `v3_val`.
    pub v3_val: Vec3Storage,
}

/// `VSPin`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct VSPin {
    /// `id`.
    pub id: VSPinID,
    /// `node_id`: the node that owns the pin.
    pub node_id: VSNodeID,
    /// `name`.
    pub name: [c_char; 32],
    /// `type` (`VSPinType`).
    pub type_: u32,
    /// `direction` (`VSPinDirection`).
    pub direction: u32,
    /// `default_value`.
    pub default_value: VSPinDefault,
    /// `is_connected`.
    pub is_connected: bool,
}

/// `VSNode`.
#[repr(C)]
pub struct VSNode {
    /// `id`.
    pub id: VSNodeID,
    /// `title`.
    pub title: [c_char; 64],
    /// `position` (editor canvas position).
    pub position: Vec3Storage,
    /// `inputs`.
    pub inputs: [VSPin; 8],
    /// `input_count`.
    pub input_count: u32,
    /// `outputs`.
    pub outputs: [VSPin; 8],
    /// `output_count`.
    pub output_count: u32,
    /// `type_id`.
    pub type_id: u32,
}

/// `VSLink`.
#[repr(C)]
pub struct VSLink {
    /// `from_pin` (an output).
    pub from_pin: VSPinID,
    /// `to_pin` (an input).
    pub to_pin: VSPinID,
}

/// `VSGraph`.
#[repr(C)]
pub struct VSGraph {
    /// `nodes`.
    pub nodes: *mut VSNode,
    /// `node_count`.
    pub node_count: u32,
    /// `node_capacity`.
    pub node_capacity: u32,
    /// `links`.
    pub links: *mut VSLink,
    /// `link_count`.
    pub link_count: u32,
    /// `link_capacity`.
    pub link_capacity: u32,
    /// `current_node`.
    pub current_node: VSNodeID,
}

// The layout gcc gives the C structs.
const _: () = assert!(size_of::<VSPinDefault>() == 16);
const _: () = assert!(offset_of!(VSPin, name) == 8);
const _: () = assert!(offset_of!(VSPin, type_) == 40);
const _: () = assert!(offset_of!(VSPin, default_value) == 48);
const _: () = assert!(offset_of!(VSPin, is_connected) == 64);
const _: () = assert!(size_of::<VSPin>() == 80);
const _: () = assert!(offset_of!(VSNode, title) == 4);
const _: () = assert!(offset_of!(VSNode, position) == 80);
const _: () = assert!(offset_of!(VSNode, inputs) == 96);
const _: () = assert!(offset_of!(VSNode, input_count) == 736);
const _: () = assert!(offset_of!(VSNode, outputs) == 752);
const _: () = assert!(offset_of!(VSNode, output_count) == 1392);
const _: () = assert!(offset_of!(VSNode, type_id) == 1396);
const _: () = assert!(size_of::<VSNode>() == 1408);
const _: () = assert!(size_of::<VSLink>() == 8);
#[cfg(target_pointer_width = "64")]
const _: () = assert!(size_of::<VSGraph>() == 40 && offset_of!(VSGraph, current_node) == 32);
