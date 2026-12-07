//! Dialogue trees and the single active conversation session.

use core::ffi::c_char;
use std::ffi::{CStr, CString};
use std::fs::File;
use std::io::Write;
use std::sync::{Mutex, MutexGuard};

use crate::c::clog;

const MAX_TREES: usize = 512;
const MAX_NODES: usize = 512;
const MAX_CHOICES: usize = 8;
const MAX_TEXT: usize = 1024;
const MAX_CONDITIONS: usize = 4;
const ID_LEN: usize = 64;
const SPEAKER_LEN: usize = 64;
/// Condition kinds 0..=5 are known; any other kind never passes.
const KNOWN_CONDITION_KINDS: u32 = 6;

#[derive(Clone, Copy)]
#[allow(dead_code, reason = "C stores the parameters and no check reads them")]
struct Condition {
    kind: u32,
    parameter1: u32,
    parameter2: u32,
    required: bool,
}

const ZERO_CONDITION: Condition = Condition {
    kind: 0,
    parameter1: 0,
    parameter2: 0,
    required: false,
};

#[derive(Clone, Copy)]
struct Node {
    text: [u8; MAX_TEXT],
    speaker: [u8; SPEAKER_LEN],
    choice_count: u32,
    choice_indices: [u32; MAX_CHOICES],
    condition_count: u32,
    conditions: [Condition; MAX_CONDITIONS],
    next_node_default: u32,
    is_end_node: bool,
}

/// What C reads past the last node: zeroed memory.
const ZERO_NODE: Node = Node {
    text: [0; MAX_TEXT],
    speaker: [0; SPEAKER_LEN],
    choice_count: 0,
    choice_indices: [0; MAX_CHOICES],
    condition_count: 0,
    conditions: [ZERO_CONDITION; MAX_CONDITIONS],
    next_node_default: 0,
    is_end_node: false,
};

struct Tree {
    dialogue_id: [u8; ID_LEN],
    npc_id: u32,
    start_node: u32,
    /// The node count is the length. The capacity is reserved up front, so a
    /// text pointer handed out by `dialogue_get_current_text` stays valid.
    nodes: Vec<Node>,
}

impl Tree {
    const EMPTY: Tree = Tree {
        dialogue_id: [0; ID_LEN],
        npc_id: 0,
        start_node: 0,
        nodes: Vec::new(),
    };
}

#[derive(Clone, Copy)]
struct Session {
    tree: Option<usize>,
    current_node: u32,
    is_active: bool,
    participant_entity: u32,
}

const SESSION_EMPTY: Session = Session {
    tree: None,
    current_node: 0,
    is_active: false,
    participant_entity: 0,
};

struct State {
    /// Allocated by `dialogue_init` (or on the first create). Empty after shutdown.
    trees: Vec<Tree>,
    count: u32,
    session: Session,
}

static STATE: Mutex<State> = Mutex::new(State {
    trees: Vec::new(),
    count: 0,
    session: SESSION_EMPTY,
});

fn lock() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

fn allocate_trees() -> Vec<Tree> {
    (0..MAX_TREES).map(|_| Tree::EMPTY).collect()
}

/// `strncpy(dst, src, dst.len())`: copies the bytes of `src` up to its end or
/// `dst.len()`, then pads `dst` with zeros.
fn copy_c_string(dst: &mut [u8], src: &[u8]) {
    let len = src.len().min(dst.len());
    dst[..len].copy_from_slice(&src[..len]);
    dst[len..].fill(0);
}

/// The bytes of a NUL-terminated buffer, without the NUL.
fn buffer_bytes(buf: &[u8]) -> &[u8] {
    let len = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    &buf[..len]
}

/// The bytes of a caller's C string.
///
/// # Safety
///
/// `ptr` must be a non-null, NUL-terminated string.
unsafe fn c_bytes<'a>(ptr: *const c_char) -> &'a [u8] {
    // SAFETY: the caller guarantees a NUL-terminated string.
    unsafe { CStr::from_ptr(ptr) }.to_bytes()
}

fn log_string(bytes: &[u8]) -> CString {
    CString::new(bytes).unwrap_or_default()
}

fn tree_index(st: &State, dialogue_index: u32) -> Option<usize> {
    (dialogue_index != 0 && dialogue_index <= st.count).then(|| (dialogue_index - 1) as usize)
}

fn active_tree(st: &State) -> Option<usize> {
    if st.session.is_active {
        st.session.tree
    } else {
        None
    }
}

/// The node at `index`, or zeroed memory past the end, as C reads it.
fn node_at(tree: &Tree, index: u32) -> &Node {
    tree.nodes.get(index as usize).unwrap_or(&ZERO_NODE)
}

/// Whether a node's conditions all pass. A node index past the end fails.
fn node_conditions_pass(tree: &Tree, node_index: u32) -> bool {
    let Some(node) = tree.nodes.get(node_index as usize) else {
        return false;
    };
    node.conditions[..node.condition_count as usize]
        .iter()
        .all(|cond| !cond.required || cond.kind < KNOWN_CONDITION_KINDS)
}

/// The `n`th choice of the current node whose conditions pass.
fn nth_valid_choice(tree: &Tree, current: u32, n: u32) -> Option<u32> {
    let node = node_at(tree, current);
    let mut valid = 0;
    for &choice in &node.choice_indices[..node.choice_count as usize] {
        if node_conditions_pass(tree, choice) {
            if valid == n {
                return Some(choice);
            }
            valid += 1;
        }
    }
    None
}

fn count_valid_choices(tree: &Tree, current: u32) -> u32 {
    let node = node_at(tree, current);
    node.choice_indices[..node.choice_count as usize]
        .iter()
        .filter(|&&choice| node_conditions_pass(tree, choice))
        .count() as u32
}

fn end_session(st: &mut State) {
    st.session = SESSION_EMPTY;
    clog!(INFO, c"Ended dialogue conversation");
}

/// Clears the database and the session, and allocates the tree table.
#[unsafe(no_mangle)]
pub extern "C" fn dialogue_init() -> bool {
    let mut st = lock();
    st.trees = allocate_trees();
    st.count = 0;
    st.session = SESSION_EMPTY;
    clog!(INFO, c"Dialogue system initialized");
    true
}

/// Frees the tree table and clears the session.
#[unsafe(no_mangle)]
pub extern "C" fn dialogue_shutdown() {
    let mut st = lock();
    st.trees = Vec::new();
    st.count = 0;
    st.session = SESSION_EMPTY;
    clog!(INFO, c"Dialogue system shutdown");
}

/// Creates an empty tree for `dialogue_id`. Returns its 1-based index, or 0
/// when the table is full or the id is NULL.
///
/// # Safety
///
/// `dialogue_id` must be a NUL-terminated string when it is not NULL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dialogue_create_tree(dialogue_id: *const c_char, npc_id: u32) -> u32 {
    if dialogue_id.is_null() {
        return 0;
    }
    let mut st = lock();
    if st.count as usize >= MAX_TREES {
        return 0;
    }
    if st.trees.len() < MAX_TREES {
        st.trees = allocate_trees();
    }
    // SAFETY: the caller guarantees a NUL-terminated string.
    let id = unsafe { c_bytes(dialogue_id) };
    let mut tree = Tree {
        dialogue_id: [0; ID_LEN],
        npc_id,
        start_node: 0,
        nodes: Vec::with_capacity(MAX_NODES),
    };
    copy_c_string(&mut tree.dialogue_id[..ID_LEN - 1], id);
    let slot = st.count as usize;
    st.trees[slot] = tree;
    st.count += 1;
    st.count
}

/// Appends a node to a tree. Its next node is the one after it.
///
/// # Safety
///
/// `text` and `speaker` must each be NUL-terminated when not NULL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dialogue_add_node(
    dialogue_index: u32,
    text: *const c_char,
    speaker: *const c_char,
) -> bool {
    let mut st = lock();
    let Some(ti) = tree_index(&st, dialogue_index) else {
        return false;
    };
    let tree = &mut st.trees[ti];
    if tree.nodes.len() >= MAX_NODES {
        return false;
    }
    let mut node = ZERO_NODE;
    if !text.is_null() {
        // SAFETY: the caller guarantees a NUL-terminated string.
        let bytes = unsafe { c_bytes(text) };
        copy_c_string(&mut node.text[..MAX_TEXT - 1], bytes);
    }
    if !speaker.is_null() {
        // SAFETY: the caller guarantees a NUL-terminated string.
        let bytes = unsafe { c_bytes(speaker) };
        copy_c_string(&mut node.speaker[..SPEAKER_LEN - 1], bytes);
    }
    node.next_node_default = tree.nodes.len() as u32 + 1;
    tree.nodes.push(node);
    true
}

/// Adds `choice_node_index` as a choice of `node_index`.
#[unsafe(no_mangle)]
pub extern "C" fn dialogue_add_choice(
    dialogue_index: u32,
    node_index: u32,
    choice_node_index: u32,
) -> bool {
    let mut st = lock();
    let Some(ti) = tree_index(&st, dialogue_index) else {
        return false;
    };
    let nodes = &mut st.trees[ti].nodes;
    if node_index as usize >= nodes.len() || choice_node_index as usize >= nodes.len() {
        return false;
    }
    let node = &mut nodes[node_index as usize];
    if node.choice_count as usize >= MAX_CHOICES {
        return false;
    }
    node.choice_indices[node.choice_count as usize] = choice_node_index;
    node.choice_count += 1;
    true
}

/// Adds a required condition of `kind` to `node_index`.
#[unsafe(no_mangle)]
pub extern "C" fn dialogue_add_condition(
    dialogue_index: u32,
    node_index: u32,
    kind: u32,
    param1: u32,
    param2: u32,
) -> bool {
    let mut st = lock();
    let Some(ti) = tree_index(&st, dialogue_index) else {
        return false;
    };
    let nodes = &mut st.trees[ti].nodes;
    if node_index as usize >= nodes.len() {
        return false;
    }
    let node = &mut nodes[node_index as usize];
    if node.condition_count as usize >= MAX_CONDITIONS {
        return false;
    }
    node.conditions[node.condition_count as usize] = Condition {
        kind,
        parameter1: param1,
        parameter2: param2,
        required: true,
    };
    node.condition_count += 1;
    true
}

/// Starts a conversation on a tree that has at least one node.
#[unsafe(no_mangle)]
pub extern "C" fn dialogue_start_conversation(
    dialogue_index: u32,
    participant_entity: u32,
) -> bool {
    let mut st = lock();
    let Some(ti) = tree_index(&st, dialogue_index) else {
        clog!(
            ERROR,
            c"Invalid dialogue index: %d",
            dialogue_index as core::ffi::c_int
        );
        return false;
    };
    if st.trees[ti].nodes.is_empty() {
        clog!(ERROR, c"Dialogue tree has no nodes");
        return false;
    }
    let tree = &st.trees[ti];
    let name = log_string(buffer_bytes(&tree.dialogue_id));
    st.session = Session {
        tree: Some(ti),
        current_node: tree.start_node,
        is_active: true,
        participant_entity,
    };
    clog!(INFO, c"Started dialogue conversation: %s", name.as_ptr());
    true
}

/// Ends the conversation and clears the session.
#[unsafe(no_mangle)]
pub extern "C" fn dialogue_end_conversation() {
    let mut st = lock();
    end_session(&mut st);
}

/// Whether a conversation is running.
#[unsafe(no_mangle)]
pub extern "C" fn dialogue_is_active() -> bool {
    lock().session.is_active
}

/// The current node's text, or NULL with no conversation.
#[unsafe(no_mangle)]
pub extern "C" fn dialogue_get_current_text() -> *const c_char {
    let st = lock();
    let Some(ti) = active_tree(&st) else {
        return core::ptr::null();
    };
    node_at(&st.trees[ti], st.session.current_node)
        .text
        .as_ptr()
        .cast()
}

/// The current node's speaker, or NULL with no conversation.
#[unsafe(no_mangle)]
pub extern "C" fn dialogue_get_current_speaker() -> *const c_char {
    let st = lock();
    let Some(ti) = active_tree(&st) else {
        return core::ptr::null();
    };
    node_at(&st.trees[ti], st.session.current_node)
        .speaker
        .as_ptr()
        .cast()
}

/// The number of choices of the current node whose conditions pass.
#[unsafe(no_mangle)]
pub extern "C" fn dialogue_get_choice_count() -> u32 {
    let st = lock();
    match active_tree(&st) {
        Some(ti) => count_valid_choices(&st.trees[ti], st.session.current_node),
        None => 0,
    }
}

/// Copies the text of the `choice_index`th valid choice into `out_text`, which
/// holds `max_length` bytes.
///
/// # Safety
///
/// `out_text` must be writable for `max_length` bytes when it is not NULL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dialogue_get_choice_text(
    choice_index: u32,
    out_text: *mut c_char,
    max_length: u32,
) -> bool {
    if out_text.is_null() {
        return false;
    }
    let st = lock();
    let Some(ti) = active_tree(&st) else {
        return false;
    };
    // C would write `max_length - 1` bytes and index `out[max_length - 1]`,
    // which is out of bounds for 0. This port writes nothing and reports false.
    if max_length == 0 {
        return false;
    }
    let tree = &st.trees[ti];
    let Some(choice) = nth_valid_choice(tree, st.session.current_node, choice_index) else {
        return false;
    };
    let text = buffer_bytes(&node_at(tree, choice).text);
    // SAFETY: the caller guarantees `max_length` writable bytes at `out_text`.
    let out =
        unsafe { core::slice::from_raw_parts_mut(out_text.cast::<u8>(), max_length as usize) };
    let last = out.len() - 1;
    copy_c_string(&mut out[..last], text);
    out[last] = 0;
    true
}

/// Chooses the `choice_index`th valid choice. Choosing an end node ends the
/// conversation.
#[unsafe(no_mangle)]
pub extern "C" fn dialogue_select_choice(choice_index: u32) -> bool {
    let mut st = lock();
    let Some(ti) = active_tree(&st) else {
        return false;
    };
    let Some(choice) = nth_valid_choice(&st.trees[ti], st.session.current_node, choice_index)
    else {
        return false;
    };
    st.session.current_node = choice;
    if node_at(&st.trees[ti], choice).is_end_node {
        end_session(&mut st);
    }
    true
}

/// Moves to the default next node when the current node has no choices.
#[unsafe(no_mangle)]
pub extern "C" fn dialogue_advance_to_next() -> bool {
    let mut st = lock();
    let Some(ti) = active_tree(&st) else {
        return false;
    };
    let node = *node_at(&st.trees[ti], st.session.current_node);
    if node.is_end_node {
        end_session(&mut st);
        return false;
    }
    if node.choice_count > 0 {
        return false;
    }
    st.session.current_node = node.next_node_default;
    if node_at(&st.trees[ti], node.next_node_default).is_end_node {
        end_session(&mut st);
    }
    true
}

/// The 1-based index of the first tree for `npc_id`, or 0.
#[unsafe(no_mangle)]
pub extern "C" fn dialogue_find_by_npc(npc_id: u32) -> u32 {
    let st = lock();
    st.trees[..st.count as usize]
        .iter()
        .position(|tree| tree.npc_id == npc_id)
        .map_or(0, |i| i as u32 + 1)
}

/// The 1-based index of the tree with `dialogue_id`, or 0.
///
/// # Safety
///
/// `dialogue_id` must be a NUL-terminated string when it is not NULL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dialogue_find_by_id(dialogue_id: *const c_char) -> u32 {
    if dialogue_id.is_null() {
        return 0;
    }
    // SAFETY: the caller guarantees a NUL-terminated string.
    let wanted = unsafe { c_bytes(dialogue_id) };
    let st = lock();
    st.trees[..st.count as usize]
        .iter()
        .position(|tree| buffer_bytes(&tree.dialogue_id) == wanted)
        .map_or(0, |i| i as u32 + 1)
}

/// Sets the node a conversation starts on.
#[unsafe(no_mangle)]
pub extern "C" fn dialogue_set_start_node(dialogue_index: u32, node_index: u32) -> bool {
    let mut st = lock();
    let Some(ti) = tree_index(&st, dialogue_index) else {
        return false;
    };
    let tree = &mut st.trees[ti];
    if node_index as usize >= tree.nodes.len() {
        return false;
    }
    tree.start_node = node_index;
    true
}

/// Marks a node as an end node.
#[unsafe(no_mangle)]
pub extern "C" fn dialogue_set_end_node(dialogue_index: u32, node_index: u32) -> bool {
    let mut st = lock();
    let Some(ti) = tree_index(&st, dialogue_index) else {
        return false;
    };
    let tree = &mut st.trees[ti];
    if node_index as usize >= tree.nodes.len() {
        return false;
    }
    tree.nodes[node_index as usize].is_end_node = true;
    true
}

/// A one-line description of the session, written with `snprintf` semantics.
///
/// # Safety
///
/// `out_info` must be writable for `max_length` bytes when it is not NULL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dialogue_get_session_info(out_info: *mut c_char, max_length: u32) {
    if out_info.is_null() || max_length == 0 {
        return;
    }
    // SAFETY: the caller guarantees `max_length` writable bytes at `out_info`.
    let out =
        unsafe { core::slice::from_raw_parts_mut(out_info.cast::<u8>(), max_length as usize) };
    let st = lock();
    let mut text = Vec::new();
    match active_tree(&st) {
        None => text.extend_from_slice(b"No active dialogue"),
        Some(ti) => {
            let tree = &st.trees[ti];
            text.extend_from_slice(b"Dialogue: ");
            text.extend_from_slice(buffer_bytes(&tree.dialogue_id));
            text.extend_from_slice(
                format!(
                    ", Node: {}/{}, Participant: {}",
                    st.session.current_node + 1,
                    tree.nodes.len(),
                    // C prints the u32 with %d, so values >= 2^31 are negative.
                    st.session.participant_entity as i32
                )
                .as_bytes(),
            );
        }
    }
    // snprintf: at most `len - 1` bytes, then a NUL.
    let n = text.len().min(out.len() - 1);
    out[..n].copy_from_slice(&text[..n]);
    out[n] = 0;
}

/// Writes a readable description of a tree to `filename`.
///
/// # Safety
///
/// `filename` must be a NUL-terminated string when it is not NULL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dialogue_export_tree(
    dialogue_index: u32,
    filename: *const c_char,
) -> bool {
    if filename.is_null() {
        return false;
    }
    let st = lock();
    let Some(ti) = tree_index(&st, dialogue_index) else {
        return false;
    };
    // SAFETY: the caller guarantees a NUL-terminated string.
    let path = unsafe { c_bytes(filename) };
    let tree = &st.trees[ti];
    let mut file = match File::create(String::from_utf8_lossy(path).as_ref()) {
        Ok(file) => file,
        Err(_) => {
            let shown = log_string(path);
            clog!(
                ERROR,
                c"Failed to open dialogue export file: %s",
                shown.as_ptr()
            );
            return false;
        }
    };

    let mut out = Vec::new();
    out.extend_from_slice(b"Dialogue Tree: ");
    out.extend_from_slice(buffer_bytes(&tree.dialogue_id));
    out.push(b'\n');
    let _ = writeln!(out, "NPC ID: {}", tree.npc_id);
    let _ = writeln!(out, "Start Node: {}", tree.start_node);
    let _ = writeln!(out, "Node Count: {}\n", tree.nodes.len());
    for (i, node) in tree.nodes.iter().enumerate() {
        let _ = writeln!(out, "Node {i}:");
        out.extend_from_slice(b"  Speaker: ");
        out.extend_from_slice(buffer_bytes(&node.speaker));
        out.push(b'\n');
        out.extend_from_slice(b"  Text: ");
        out.extend_from_slice(buffer_bytes(&node.text));
        out.push(b'\n');
        let _ = writeln!(out, "  Choices: {}", node.choice_count);
        let _ = writeln!(
            out,
            "  End Node: {}",
            if node.is_end_node { "Yes" } else { "No" }
        );
        out.push(b'\n');
    }
    // C ignores write errors here too.
    let _ = file.write_all(&out);

    let shown = log_string(path);
    clog!(INFO, c"Dialogue tree exported to: %s", shown.as_ptr());
    true
}
