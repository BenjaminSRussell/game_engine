//! Unit tests for the port. Bit-for-bit agreement with the C code is checked
//! by `tests/parity/ui_layout_engine_parity_test.c`.

use core::ffi::CStr;
use core::ptr;

use crate::*;

fn bp(min: f32, max: f32, name: &CStr) -> UIBreakpoint {
    let mut b = UIBreakpoint {
        type_: BREAKPOINT_CUSTOM,
        min_width: min,
        max_width: max,
        scale_factor: 1.0,
        name: [0; 32],
    };
    for (d, s) in b.name.iter_mut().zip(name.to_bytes()) {
        *d = *s as core::ffi::c_char;
    }
    b
}

#[test]
fn create_defaults() {
    unsafe {
        let e = ui_layout_element_create(ptr::null());
        assert_eq!(CStr::from_ptr((*e).name), c"UIElement");
        assert_eq!((*e).child_capacity, 4);
        assert_eq!((*e).max_width, f32::INFINITY);
        assert_eq!((*e).preferred_width, -1.0);
        assert!(ui_element_needs_layout(e));
        let f = ui_layout_element_create(c"named".as_ptr());
        assert_eq!(CStr::from_ptr((*f).name), c"named");
        assert!((*f).id > (*e).id);
        ui_layout_element_destroy(e);
        ui_layout_element_destroy(f);

        let g = ui_layout_engine_create(800.0, 600.0);
        assert!((*g).initialized && (*g).enable_caching);
        assert_eq!((*g).breakpoint_capacity, 8);
        assert_eq!((*g).viewport_dpi_scale, 1.0);
        ui_layout_engine_destroy(g);
        ui_layout_engine_destroy(ptr::null_mut());
        ui_layout_element_destroy(ptr::null_mut());
    }
}

#[test]
fn children_grow_and_remove() {
    unsafe {
        let p = ui_layout_element_create(c"p".as_ptr());
        let mut kids = Vec::new();
        for _ in 0..9 {
            let c = ui_layout_element_create(c"c".as_ptr());
            ui_layout_element_add_child(p, c);
            kids.push(c);
        }
        assert_eq!((*p).child_count, 9);
        assert_eq!((*p).child_capacity, 16);
        assert_eq!((*kids[3]).parent, p);
        ui_layout_element_remove_child(p, kids[3]);
        assert_eq!((*p).child_count, 8);
        assert!((*kids[3]).parent.is_null());
        assert_eq!(*(*p).children.add(3), kids[4]);
        // Not a child: nothing happens.
        ui_layout_element_remove_child(p, kids[3]);
        assert_eq!((*p).child_count, 8);
        ui_layout_element_destroy(kids[3]);
        ui_layout_element_destroy(p);
    }
}

#[test]
fn measure_and_arrange_stack() {
    unsafe {
        let eng = ui_layout_engine_create(800.0, 600.0);
        let root = ui_layout_element_create(c"root".as_ptr());
        let a = ui_layout_element_create(c"a".as_ptr());
        let b = ui_layout_element_create(c"b".as_ptr());
        (*a).preferred_width = 100.0;
        (*a).preferred_height = 20.0;
        (*a).margin.top = 5.0;
        (*b).preferred_width = 50.0;
        (*b).preferred_height = 30.0;
        (*b).padding.left = 2.0;
        ui_layout_element_add_child(root, a);
        ui_layout_element_add_child(root, b);
        (*eng).root = root;

        ui_layout_measure(eng, root, 800.0, 600.0);
        assert_eq!((*b).measure_result.desired_width, 52.0);
        assert_eq!((*root).measure_result.desired_width, 100.0);
        assert_eq!((*root).measure_result.desired_height, 55.0);
        assert_eq!((*eng).total_measure_passes, 3);
        assert_eq!((*eng).measure_cache_misses, 3);

        // Cached now.
        ui_layout_measure(eng, root, 800.0, 600.0);
        assert_eq!((*eng).measure_cache_hits, 1);

        let r = UIRect {
            x: 0.0,
            y: 0.0,
            width: 800.0,
            height: 600.0,
        };
        ui_layout_arrange(eng, root, r);
        assert_eq!((*root).arrange_result.final_rect, r);
        assert!((*root).arrange_result.is_visible);
        // Root has no grandparent, so children are not arranged.
        assert_eq!((*eng).total_arrange_passes, 1);
        assert_eq!((*a).arrange_result.final_rect, UIRect::default());

        let mut mp = 0;
        let mut avg = -1.0;
        ui_layout_engine_get_stats(
            eng,
            &mut mp,
            ptr::null_mut(),
            &mut avg,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
        );
        assert_eq!(mp, 3);
        assert_eq!(avg, 0.0);

        ui_layout_engine_set_caching(eng, false);
        assert!((*a).needs_measure && !(*a).measure_result.is_cached);
        ui_layout_engine_destroy(eng);
    }
}

#[test]
fn grandchildren_arranged_through_dummy_engine() {
    unsafe {
        let eng = ui_layout_engine_create(100.0, 100.0);
        let g = ui_layout_element_create(c"g".as_ptr());
        let p = ui_layout_element_create(c"p".as_ptr());
        let e = ui_layout_element_create(c"e".as_ptr());
        let c = ui_layout_element_create(c"c".as_ptr());
        ui_layout_element_add_child(g, p);
        ui_layout_element_add_child(p, e);
        ui_layout_element_add_child(e, c);
        (*c).preferred_width = 10.0;
        (*c).preferred_height = 7.0;
        ui_layout_measure(eng, g, 100.0, 100.0);
        let r = UIRect {
            x: 1.0,
            y: 2.0,
            width: 50.0,
            height: 40.0,
        };
        ui_element_arrange_children(e, r);
        assert_eq!(
            (*c).arrange_result.final_rect,
            UIRect {
                x: 1.0,
                y: 2.0,
                width: 10.0,
                height: 7.0
            }
        );
        assert_eq!((*eng).total_arrange_passes, 0);
        ui_layout_element_destroy(g);
        ui_layout_engine_destroy(eng);
    }
}

#[test]
fn anchors_and_docks() {
    let a = ui_get_anchor_preset_config(ANCHOR_STRETCH_HORIZONTAL);
    assert_eq!((a.min_x, a.max_x, a.min_y, a.max_y), (0.0, 1.0, 0.5, 0.5));
    assert_eq!(ui_get_anchor_preset_config(99), UIAnchor::default());
    unsafe {
        let e = ui_layout_element_create(c"e".as_ptr());
        (*e).measure_result.desired_width = 10.0;
        (*e).measure_result.desired_height = 20.0;
        let pr = UIRect {
            x: 0.0,
            y: 0.0,
            width: 100.0,
            height: 50.0,
        };
        ui_element_set_anchor_preset(e, ANCHOR_BOTTOM_RIGHT);
        let r = ui_element_apply_anchor_layout(e, pr);
        assert_eq!(
            r,
            UIRect {
                x: 90.0,
                y: 30.0,
                width: 10.0,
                height: 20.0
            }
        );
        let mut custom = ui_get_anchor_preset_config(ANCHOR_STRETCH_BOTH);
        custom.offset_x = 5.0;
        ui_element_set_anchor(e, custom);
        assert_eq!((*e).anchor_preset, ANCHOR_CUSTOM);
        let r = ui_element_apply_anchor_layout(e, pr);
        assert_eq!(
            r,
            UIRect {
                x: 5.0,
                y: 0.0,
                width: 90.0,
                height: 50.0
            }
        );

        ui_element_set_dock(e, DOCK_RIGHT);
        let r = ui_element_apply_dock_layout(e, pr);
        assert_eq!(
            r,
            UIRect {
                x: 90.0,
                y: 0.0,
                width: 10.0,
                height: 50.0
            }
        );
        ui_element_set_dock(e, 77);
        assert_eq!(ui_element_apply_dock_layout(e, pr), pr);
        ui_layout_element_destroy(e);
    }
}

#[test]
fn box_model_and_clamp() {
    unsafe {
        let e = ui_layout_element_create(c"e".as_ptr());
        (*e).padding = UIBoxEdges {
            top: 1.0,
            right: 2.0,
            bottom: 3.0,
            left: 4.0,
        };
        (*e).border = UIBoxEdges {
            top: 1.0,
            right: 1.0,
            bottom: 1.0,
            left: 1.0,
        };
        (*e).margin = UIBoxEdges {
            top: 10.0,
            right: 10.0,
            bottom: 10.0,
            left: 10.0,
        };
        let s = ui_calculate_content_size(
            e,
            UISize {
                width: 5.0,
                height: 100.0,
            },
        );
        assert_eq!(
            s,
            UISize {
                width: 0.0,
                height: 94.0
            }
        );
        assert_eq!(s.width.to_bits(), 0);
        // The sign of this zero depends on which fmaxf the binary links (glibc
        // in the parity test, possibly a Rust builtin here), so only the value
        // is checked; the C/Rust parity test checks the bits against C.
        let z = ui_layout_element_create(c"z".as_ptr());
        let s = ui_calculate_content_size(
            z,
            UISize {
                width: -0.0,
                height: -0.0,
            },
        );
        assert!(s.width == 0.0 && s.height == 0.0);
        ui_layout_element_destroy(z);
        let b = ui_calculate_border_box_size(
            e,
            UISize {
                width: 1.0,
                height: 1.0,
            },
        );
        assert_eq!(
            b,
            UISize {
                width: 9.0,
                height: 7.0
            }
        );
        assert_eq!(ui_get_horizontal_spacing(e), 28.0);
        assert_eq!(ui_get_vertical_spacing(e), 26.0);
        (*e).min_width = 3.0;
        (*e).max_height = 4.0;
        let c = ui_clamp_size(
            e,
            UISize {
                width: 1.0,
                height: 9.0,
            },
        );
        assert_eq!(
            c,
            UISize {
                width: 3.0,
                height: 4.0
            }
        );
        let n = ui_clamp_size(
            e,
            UISize {
                width: f32::NAN,
                height: 0.0,
            },
        );
        assert!(n.width.is_nan());
        assert_eq!(ui_calculate_content_size(ptr::null(), b), UISize::default());
        ui_layout_element_destroy(e);
    }
}

#[test]
fn breakpoints() {
    unsafe {
        let eng = ui_layout_engine_create(700.0, 400.0);
        assert!(ui_layout_engine_get_active_breakpoint(eng).is_null());
        ui_layout_engine_add_breakpoint(eng, bp(0.0, 599.0, c"mobile"));
        ui_layout_engine_add_breakpoint(eng, bp(600.0, 1023.0, c"tablet"));
        assert_eq!((*eng).active_breakpoint_index, 1);
        for i in 0..8 {
            ui_layout_engine_add_breakpoint(eng, bp(2000.0 + i as f32, 3000.0, c"x"));
        }
        assert_eq!((*eng).breakpoint_capacity, 16);
        ui_layout_engine_set_viewport(eng, 100.0, 100.0);
        assert_eq!((*eng).active_breakpoint_index, 0);
        // No range holds 1500: the index stays.
        ui_layout_engine_set_viewport(eng, 1500.0, 100.0);
        assert_eq!((*eng).active_breakpoint_index, 0);
        let a = ui_layout_engine_get_active_breakpoint(eng);
        assert_eq!(CStr::from_ptr((*a).name.as_ptr()), c"mobile");
        ui_layout_engine_destroy(eng);
    }
}
