//! Replays `tests/golden/gameplay_dialogue_golden.c` in Rust. The C driver
//! includes `src/engine/gameplay/dialogue_system.c`, runs one scenario and
//! prints every observation; this module runs the same calls in the same
//! order and must print the same bytes.

use core::ffi::{CStr, c_char};
use core::fmt::{Display, Write};
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::{
    dialogue_add_choice, dialogue_add_condition, dialogue_add_node, dialogue_advance_to_next,
    dialogue_create_tree, dialogue_end_conversation, dialogue_find_by_id, dialogue_find_by_npc,
    dialogue_get_choice_count, dialogue_get_choice_text, dialogue_get_current_speaker,
    dialogue_get_current_text, dialogue_get_session_info, dialogue_init, dialogue_is_active,
    dialogue_select_choice, dialogue_set_end_node, dialogue_set_start_node, dialogue_shutdown,
    dialogue_start_conversation,
};

/// The C golden: `tests/golden/gameplay_dialogue.golden`, produced by the C driver.
const GOLDEN: &str = include_str!("../../../tests/golden/gameplay_dialogue.golden");

/// `DIALOGUE_CONDITION_QUEST_ACTIVE` in the C source's enum (the second value).
const CONDITION_QUEST_ACTIVE: u32 = 1;

/// Serialises the golden test: the dialogue tables are process-wide.
static SERIAL: Mutex<()> = Mutex::new(());

fn serial() -> MutexGuard<'static, ()> {
    SERIAL.lock().unwrap_or_else(PoisonError::into_inner)
}

fn kv(out: &mut String, key: &str, value: impl Display) {
    writeln!(out, "{key} {value}").unwrap();
}

fn kb(out: &mut String, key: &str, value: bool) {
    kv(out, key, u8::from(value));
}

/// A C string as the driver prints it: the text, or `(null)`.
fn ks(out: &mut String, key: &str, ptr: *const c_char) {
    let text = if ptr.is_null() {
        "(null)".to_owned()
    } else {
        // SAFETY: the getters return NUL-terminated strings that stay valid until the next call.
        unsafe { CStr::from_ptr(ptr) }
            .to_string_lossy()
            .into_owned()
    };
    kv(out, key, text);
}

fn run_scenario() -> String {
    let mut out = String::new();

    kb(&mut out, "init", dialogue_init());

    // SAFETY: the id is a NUL-terminated literal, alive for the call.
    let d = unsafe { dialogue_create_tree(c"elder".as_ptr(), 3) };
    kv(&mut out, "tree_id", d);
    // SAFETY: text and speaker are NUL-terminated literals, alive for each call.
    unsafe {
        kb(
            &mut out,
            "node_welcome",
            dialogue_add_node(d, c"Welcome, traveller.".as_ptr(), c"Elder".as_ptr()),
        );
        kb(
            &mut out,
            "node_pick",
            dialogue_add_node(d, c"Pick one.".as_ptr(), c"Elder".as_ptr()),
        );
        kb(
            &mut out,
            "node_bye",
            dialogue_add_node(d, c"Bye.".as_ptr(), c"Elder".as_ptr()),
        );
    }
    kb(&mut out, "choice_pick", dialogue_add_choice(d, 0, 1));
    kb(&mut out, "choice_bye", dialogue_add_choice(d, 0, 2));
    kb(
        &mut out,
        "condition_add",
        dialogue_add_condition(d, 0, CONDITION_QUEST_ACTIVE, 5, 1),
    );
    kb(&mut out, "start_node", dialogue_set_start_node(d, 0));
    kb(&mut out, "end_node", dialogue_set_end_node(d, 2));
    kv(&mut out, "find_npc", dialogue_find_by_npc(3));
    kv(&mut out, "find_missing_npc", dialogue_find_by_npc(99));
    // SAFETY: the id is a NUL-terminated literal, alive for the call.
    kv(&mut out, "find_id", unsafe {
        dialogue_find_by_id(c"elder".as_ptr())
    });

    kb(&mut out, "start", dialogue_start_conversation(d, 42));
    kb(&mut out, "active_after_start", dialogue_is_active());
    ks(&mut out, "text", dialogue_get_current_text());
    ks(&mut out, "speaker", dialogue_get_current_speaker());
    kv(&mut out, "choice_count", dialogue_get_choice_count());

    let mut buf = [0 as c_char; 128];
    // SAFETY: the buffer is writable for its full length.
    let choice_ok = unsafe { dialogue_get_choice_text(0, buf.as_mut_ptr(), buf.len() as u32) };
    kb(&mut out, "choice_text_ok", choice_ok);
    ks(&mut out, "choice_text", buf.as_ptr());

    kb(&mut out, "select", dialogue_select_choice(0));
    ks(&mut out, "text_after_select", dialogue_get_current_text());
    kb(&mut out, "advance", dialogue_advance_to_next());
    ks(&mut out, "text_after_advance", dialogue_get_current_text());

    buf = [0 as c_char; 128];
    // SAFETY: the buffer is writable for its full length.
    unsafe { dialogue_get_session_info(buf.as_mut_ptr(), buf.len() as u32) };
    ks(&mut out, "session_info", buf.as_ptr());

    dialogue_end_conversation();
    kb(&mut out, "active_after_end", dialogue_is_active());
    buf = [0 as c_char; 128];
    // SAFETY: the buffer is writable for its full length.
    unsafe { dialogue_get_session_info(buf.as_mut_ptr(), buf.len() as u32) };
    ks(&mut out, "session_info_idle", buf.as_ptr());

    dialogue_shutdown();
    writeln!(out, "end 0").unwrap();
    out
}

#[test]
fn golden_matches_c_driver() {
    let _guard = serial();
    let actual = run_scenario();
    if actual != GOLDEN {
        let first = actual
            .lines()
            .zip(GOLDEN.lines())
            .enumerate()
            .find(|(_, (a, g))| a != g);
        match first {
            Some((i, (a, g))) => panic!("golden line {} differs: rust `{a}` vs C `{g}`", i + 1),
            None => panic!(
                "golden length differs: rust {} lines, C {} lines",
                actual.lines().count(),
                GOLDEN.lines().count()
            ),
        }
    }
}
