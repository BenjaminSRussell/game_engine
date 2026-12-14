//! Unit tests for the port. The parity test in
//! `tests/parity/constraint_layout_parity_test.c` compares it with the C code.

use super::*;
use core::ptr;

/// Reads the value of the layouter variable (`type_`, element id).
unsafe fn var_value(l: *const ConstraintLayouter, e: *const ConstraintElement, t: u32) -> f32 {
    // SAFETY: valid layouter and element.
    unsafe {
        for i in 0..(*l).variable_count as usize {
            let v = *(*l).variables.add(i);
            if (*v).type_ == t && (*v).element_id == (*e).id {
                return (*v).current_value;
            }
        }
    }
    panic!("variable not found");
}

#[test]
fn create_sets_defaults_and_capacities() {
    // SAFETY: the test owns every object it creates.
    unsafe {
        let l = constraint_layouter_create();
        assert_eq!((*l).variable_capacity, 32);
        assert_eq!((*l).constraint_capacity, 32);
        assert_eq!((*l).element_capacity, 16);
        assert_eq!((*(*l).layout_cache).entry_capacity, 32);
        assert_eq!((*l).epsilon.to_bits(), 1e-6f32.to_bits());
        assert_eq!((*l).max_iterations, 1000);

        let e = constraint_element_create(l, c"root".as_ptr());
        assert_eq!(constraint_layouter_get_variable_count(l), 8);
        assert_eq!(constraint_layouter_get_element_count(l), 1);
        assert_eq!(constraint_layouter_get_constraint_count(l), 0);
        assert_eq!((*e).constraint_count, 2);
        assert_eq!((*e).child_capacity, 8);
        assert_eq!((*e).max_width, 10000.0);
        assert!((*e).is_visible && (*e).is_dirty && (*e).needs_layout);
        assert_eq!((*e).var_x.element_id, (*e).id);
        assert_eq!((*e).var_center_y.type_, VAR_CENTER_Y);
        assert_eq!(
            core::ffi::CStr::from_ptr((*e).name).to_bytes(),
            b"root".as_slice()
        );
        // Variable ids are distinct and the copies carry the layouter's ids.
        assert_ne!((*e).var_x.id, (*e).var_y.id);
        assert_eq!((**(*l).variables).id, (*e).var_x.id);
        constraint_layouter_destroy(l);
    }
}

#[test]
fn solve_assigns_root_variables_but_not_the_element_copies() {
    // SAFETY: the test owns every object it creates.
    unsafe {
        let l = constraint_layouter_create();
        let root = constraint_element_create(l, ptr::null());
        let child = constraint_element_create(l, c"c".as_ptr());
        constraint_element_add_child(root, child);
        constraint_add_constant_equal(l, child, VAR_WIDTH, 50.0, CONSTRAINT_STRENGTH_STRONG);
        assert!(constraint_layout_solve(l, 800.0, 600.0));
        assert_eq!(constraint_layouter_get_constraint_count(l), 5);
        assert_eq!(var_value(l, root, VAR_WIDTH), 800.0);
        assert_eq!(var_value(l, root, VAR_HEIGHT), 600.0);
        assert_eq!(var_value(l, child, VAR_WIDTH), 50.0);
        let (mut x, mut y, mut w, mut h) = (1.0, 1.0, 1.0, 1.0);
        constraint_element_get_layout(root, &mut x, &mut y, &mut w, &mut h);
        assert_eq!((x, y, w, h), (0.0, 0.0, 0.0, 0.0));
        assert_eq!((*l).iteration_count, 0);
        assert_eq!((*l).current_generation, 1);

        // A second solve appends four more root constraints; the first win.
        assert!(constraint_layout_solve(l, 10.0, 20.0));
        assert_eq!(constraint_layouter_get_constraint_count(l), 9);
        assert_eq!(var_value(l, root, VAR_WIDTH), 800.0);
        constraint_layouter_destroy(l);
    }
}

#[test]
fn violated_inequality_runs_to_max_iterations() {
    // SAFETY: the test owns every object it creates.
    unsafe {
        let l = constraint_layouter_create();
        constraint_layouter_set_max_iterations(l, 7);
        let e = constraint_element_create(l, ptr::null());
        // x <= -5: constant -5 - 0 is not > epsilon, so it converges.
        constraint_add_constant_less_than_or_equal(l, e, VAR_X, -5.0, CONSTRAINT_STRENGTH_WEAK);
        constraint_element_set_visible(e, false);
        assert!(constraint_layout_solve(l, 1.0, 1.0));
        assert_eq!((*l).iteration_count, 0);
        // x >= -5: the constant -5 is below -epsilon, so C counts it as
        // unconverged whatever x is, and the loop runs to the limit.
        constraint_add_constant_greater_than_or_equal(l, e, VAR_X, -5.0, CONSTRAINT_STRENGTH_WEAK);
        assert!(constraint_layout_solve(l, 1.0, 1.0));
        assert_eq!((*l).iteration_count, 7);
        let (mut it, mut ms) = (0u32, 1.0f32);
        constraint_layouter_get_stats(l, &mut it, &mut ms);
        assert_eq!((it, ms), (7, 0.0));
        constraint_layouter_destroy(l);
    }
}

#[test]
fn linear_constraint_normalises_by_its_coefficient() {
    // SAFETY: the test owns every object it creates.
    unsafe {
        let l = constraint_layouter_create();
        let e = constraint_element_create(l, ptr::null());
        constraint_element_set_visible(e, false);
        let vars = [&raw const (*e).var_height];
        let coeffs = [4.0f32];
        let c = constraint_add_linear(
            l,
            vars.as_ptr(),
            coeffs.as_ptr(),
            1,
            CONSTRAINT_EQ,
            10.0,
            CONSTRAINT_STRENGTH_MEDIUM,
        );
        assert!(!c.is_null());
        assert!(constraint_layout_solve(l, 1.0, 1.0));
        assert_eq!(var_value(l, e, VAR_HEIGHT), 2.5);
        constraint_remove(l, c);
        assert_eq!(constraint_layouter_get_constraint_count(l), 0);
        assert!((*l).needs_rebuild);
        constraint_layouter_destroy(l);
    }
}

#[test]
fn hierarchy_invalidation_and_destroy() {
    // SAFETY: the test owns every object it creates.
    unsafe {
        let l = constraint_layouter_create();
        let a = constraint_element_create(l, ptr::null());
        let b = constraint_element_create(l, ptr::null());
        let c = constraint_element_create(l, ptr::null());
        constraint_element_add_child(a, b);
        constraint_element_add_child(b, c);
        constraint_layouter_invalidate_all(l);
        assert_eq!((*a).generation, 1);
        assert_eq!((*b).generation, 2);
        assert_eq!((*c).generation, 3);
        assert!(!constraint_layout_is_cached(l, a));
        constraint_layout_cache_clear(l);
        constraint_element_remove_child(a, b);
        assert_eq!((*a).child_count, 0);
        assert!((*b).parent.is_null());
        constraint_element_destroy(l, a);
        assert_eq!(constraint_layouter_get_element_count(l), 2);
        assert_eq!(*(*l).elements, c);
        constraint_element_set_bounds(b, 1.0, 2.0, 3.0, 4.0);
        constraint_element_set_margin(b, 1.0, 2.0, 3.0, 4.0);
        constraint_element_set_padding(b, 5.0, 6.0, 7.0, 8.0);
        constraint_element_set_intrinsic_size(b, 9.0, 10.0);
        assert_eq!((*b).max_height, 4.0);
        assert_eq!((*b).margin_left, 4.0);
        assert_eq!((*b).padding_top, 5.0);
        assert_eq!((*b).intrinsic_height, 10.0);
        constraint_layouter_destroy(l);
    }
}

#[test]
fn null_arguments_are_safe() {
    // SAFETY: NULL everywhere.
    unsafe {
        let n = ptr::null_mut();
        assert_eq!(constraint_layouter_get_constraint_count(n), 0);
        assert_eq!(constraint_layouter_get_variable_count(n), 0);
        assert_eq!(constraint_layouter_get_element_count(n), 0);
        constraint_layouter_destroy(n);
        constraint_layouter_set_epsilon(n, 1.0);
        constraint_layouter_enable_debug(n, true);
        constraint_layouter_print_state(n);
        constraint_element_print_layout(ptr::null());
        constraint_element_destroy(n, ptr::null_mut());
        assert!(constraint_element_create(n, ptr::null()).is_null());
        assert!(!constraint_layout_solve(n, 1.0, 1.0));
        assert!(constraint_add_equal(n, ptr::null_mut(), 0, ptr::null_mut(), 0, 1).is_null());
    }
}

#[test]
fn debug_output_and_print_functions_run() {
    // SAFETY: the test owns every object it creates.
    unsafe {
        let l = constraint_layouter_create();
        constraint_layouter_enable_debug(l, true);
        constraint_layouter_set_epsilon(l, 0.5);
        let e = constraint_element_create(l, c"named".as_ptr());
        assert!(constraint_layout_solve(l, 3.0, 4.0));
        constraint_layouter_print_state(l);
        constraint_element_print_layout(e);
        assert_eq!((*l).epsilon, 0.5);
        constraint_layouter_destroy(l);
    }
}
