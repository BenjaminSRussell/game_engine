//! Unit tests for the food tooltip, against a recording `UIManager`.

use core::ffi::{CStr, c_void};
use std::sync::Mutex;

use engine_gameplay_item::item::{item_database_init, item_database_shutdown};

use crate::food::{food_add_item, food_add_nutrient, food_system_init, food_system_shutdown};
use crate::food_ui::*;
use crate::test_stubs::serial;

/// What the mock saw: ("create", id, text, size.y) or ("destroy", handle).
static LOG: Mutex<Vec<String>> = Mutex::new(Vec::new());

unsafe extern "C" fn mock_create(_ui: *mut UIManager, desc: *const UIElementDesc) -> *mut c_void {
    let desc = unsafe { &*desc };
    let id = unsafe { CStr::from_ptr(desc.id) }
        .to_string_lossy()
        .into_owned();
    let text = if desc.text.is_null() {
        String::new()
    } else {
        unsafe { CStr::from_ptr(desc.text) }
            .to_string_lossy()
            .into_owned()
    };
    let height = unsafe { desc.size.e[1] };
    let mut log = LOG.lock().unwrap();
    log.push(format!("create {id} [{text}] h={height}"));
    log.len() as *mut c_void
}

unsafe extern "C" fn mock_destroy(_ui: *mut UIManager, element: *mut c_void) {
    LOG.lock()
        .unwrap()
        .push(format!("destroy {}", element as usize));
}

fn take_log() -> Vec<String> {
    std::mem::take(&mut *LOG.lock().unwrap())
}

#[test]
fn tooltip_builds_panel_and_labels_then_hides() {
    let _guard = serial();
    item_database_shutdown();
    food_system_shutdown();
    assert!(item_database_init(0));
    assert!(food_system_init());
    let apple =
        unsafe { food_add_item(c"Apple".as_ptr(), c"Crisp".as_ptr(), 5.0, 1.25, 10.0, 0.0) };
    assert!(food_add_nutrient(apple, 0, 2.5, 1.0));
    assert!(food_add_nutrient(apple, 99, 0.25, 1.0));

    let mut ui = UIManager {
        lifecycle: [core::ptr::null(); 4],
        create_element: Some(mock_create),
        destroy_element: Some(mock_destroy),
    };
    take_log();
    let ctx = food_ui_create(&raw mut ui);
    assert!(!ctx.is_null());

    unsafe { food_ui_show_tooltip(ctx, apple, CVec2::new(100.0, 50.0)) };
    let log = take_log();
    assert_eq!(log.len(), 5);
    assert_eq!(log[0], "create food_tooltip_panel [] h=185");
    assert_eq!(log[1], "create food_tooltip_name [Apple] h=25");
    assert!(
        log[3].contains("Health: +5.0  Stamina: +1.2\nHunger: -10.0  Thirst: -0.0"),
        "{}",
        log[3]
    );
    assert_eq!(
        log[4],
        "create food_tooltip_nutr [Nutrients:\n- Protein: 2.5\n- Unknown: 0.2\n] h=60"
    );

    // Unknown food: hides the visible tooltip.
    unsafe { food_ui_show_tooltip(ctx, 999, CVec2::new(0.0, 0.0)) };
    assert_eq!(
        take_log(),
        [
            "destroy 1",
            "destroy 2",
            "destroy 3",
            "destroy 4",
            "destroy 5"
        ]
    );
    unsafe { food_ui_hide_tooltip(ctx) };
    assert!(take_log().is_empty(), "already hidden");

    unsafe { food_ui_destroy(ctx) };
    assert!(take_log().is_empty(), "nothing left to destroy");
    food_system_shutdown();
    item_database_shutdown();
}

#[test]
fn null_inputs_are_ignored() {
    assert!(food_ui_create(core::ptr::null_mut()).is_null());
    unsafe {
        food_ui_destroy(core::ptr::null_mut());
        food_ui_hide_tooltip(core::ptr::null_mut());
        food_ui_show_tooltip(core::ptr::null_mut(), 1, CVec2::new(0.0, 0.0));
    }
}
