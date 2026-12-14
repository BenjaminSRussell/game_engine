//! The visual scripting node graph (`src/engine/scripting/visual_scripting.c`),
//! ported to Rust: fixed-capacity node and link arrays, pins generated per
//! node type, and a flow interpreter that walks output 0 from an entry node.
//! Every exported function keeps its C name and ABI
//! (`include/scripting/visual_scripting.h`), and the structs keep the C
//! layout, because callers read and write their fields directly.
//!
//! The crate calls back into C for the unified allocator and `printf`. Both
//! are stubbed (allocator) or taken from the C library (`printf`) for
//! `cargo test`.
//!
//! # Intentional divergence from C
//!
//! * `vs_graph_create` returns null when the graph allocation fails; C
//!   writes through the null pointer.
//! * `vs_graph_add_node` and `vs_graph_connect` crash in C on a null graph
//!   (or a null node / link array); the port returns `0xFFFFFFFF` / ignores
//!   the call. A null title leaves the slot's title unchanged.
//! * A pin count above 8 (only possible if a caller writes one) is treated
//!   as 8 instead of indexing past the pin array.
//! * The invalid-entry message goes to `stderr` through Rust's unbuffered
//!   stderr rather than C's; the bytes are the same.

#![allow(
    clippy::missing_safety_doc,
    reason = "every export mirrors a C function; the C source is the contract"
)]

mod c;
mod graph;
mod types;

pub use graph::{
    vs_graph_add_node, vs_graph_connect, vs_graph_create, vs_graph_destroy, vs_graph_execute,
};
pub use types::{
    VS_INVALID_NODE, VS_NODE_ADD_FLOAT, VS_NODE_ENTRY, VS_NODE_PRINT, VS_NODE_SET_TRANSFORM,
    VS_PIN_FLOW, VS_PIN_INPUT, VS_PIN_OUTPUT, VS_PIN_STRING, VSGraph, VSLink, VSNode, VSNodeID,
    VSPin, VSPinDefault, VSPinID, Vec3Storage,
};

#[cfg(test)]
mod tests;

/// The allocator the crate calls, for `cargo test`.
#[cfg(test)]
mod test_stubs {
    use core::ffi::{c_char, c_int, c_void};
    use std::sync::Mutex;

    /// `(size, strategy, flags)` of every allocation.
    pub(crate) static ALLOCS: Mutex<Vec<(usize, c_int, c_int)>> = Mutex::new(Vec::new());
    /// Makes the next allocations of this size fail.
    pub(crate) static FAIL_SIZE: Mutex<Option<usize>> = Mutex::new(None);

    #[unsafe(no_mangle)]
    extern "C" fn unified_memory_alloc(
        size: usize,
        strategy: c_int,
        flags: c_int,
        _file: *const c_char,
        _line: c_int,
        _function: *const c_char,
    ) -> *mut c_void {
        ALLOCS.lock().unwrap().push((size, strategy, flags));
        if *FAIL_SIZE.lock().unwrap() == Some(size) {
            return core::ptr::null_mut();
        }
        // SAFETY: libc allocation; garbage-filled unless zeroing was asked for.
        unsafe {
            let p = libc_malloc(size.max(1));
            let fill = if flags & 1 != 0 { 0 } else { 0xA5 };
            core::ptr::write_bytes(p.cast::<u8>(), fill, size);
            p
        }
    }

    #[unsafe(no_mangle)]
    extern "C" fn unified_memory_free(
        ptr: *mut c_void,
        _file: *const c_char,
        _line: c_int,
        _function: *const c_char,
    ) {
        // SAFETY: the block came from unified_memory_alloc above.
        unsafe { libc_free(ptr) }
    }

    unsafe extern "C" {
        #[link_name = "malloc"]
        fn libc_malloc(size: usize) -> *mut c_void;
        #[link_name = "free"]
        fn libc_free(ptr: *mut c_void);
    }
}
