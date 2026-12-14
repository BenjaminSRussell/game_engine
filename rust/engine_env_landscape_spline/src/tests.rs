//! Unit tests for the port. Bit-for-bit agreement with the C code is checked
//! by `tests/parity/landscape_spline_parity_test.c`.

use super::*;

fn v(x: f32, y: f32, z: f32, w: f32) -> Vec3 {
    Vec3 { e: [x, y, z, w] }
}

fn lanes(v: Vec3) -> [f32; 4] {
    // SAFETY: every lane of the union is a plain f32.
    unsafe { v.e }
}

fn xyz(v: Vec3) -> [f32; 3] {
    let e = lanes(v);
    [e[0], e[1], e[2]]
}

#[test]
fn null_and_short_splines() {
    // SAFETY: NULL is accepted by every export; the spline is live until
    // destroyed.
    unsafe {
        landscape_spline_destroy(ptr::null_mut());
        landscape_spline_add_point(ptr::null_mut(), v(1.0, 2.0, 3.0, 0.0), 4.0);
        landscape_spline_generate_mesh(ptr::null_mut(), None);
        assert_eq!(
            lanes(landscape_spline_eval_position(ptr::null_mut(), 0.5)),
            [0.0; 4]
        );
        assert_eq!(
            lanes(landscape_spline_eval_tangent(ptr::null_mut(), 0.5)),
            [0.0, 1.0, 0.0, 0.0]
        );

        let s = landscape_spline_create();
        assert!(!s.is_null());
        assert_eq!((*s).point_count, 0);
        assert_eq!((*s).segment_length, 1.0);
        assert!(!(*s).closed_loop);
        landscape_spline_add_point(s, v(4.0, 5.0, 6.0, 7.0), 1.5);
        assert_eq!(lanes((*s).points[0].position), [4.0, 5.0, 6.0, 7.0]);
        assert_eq!((*s).points[0].width, 1.5);
        assert_eq!(lanes((*s).points[0].tangent_in), [0.0; 4]);
        assert_eq!(xyz(landscape_spline_eval_position(s, 0.5)), [0.0; 3]);
        assert_eq!(
            lanes(landscape_spline_eval_tangent(s, 0.5)),
            [0.0, 1.0, 0.0, 0.0]
        );
        landscape_spline_destroy(s);
    }
}

#[test]
fn linear_evaluation() {
    // SAFETY: the spline is live until destroyed.
    unsafe {
        let s = landscape_spline_create();
        landscape_spline_add_point(s, v(1.0, 2.0, 3.0, 0.0), 2.0);
        landscape_spline_add_point(s, v(5.0, 6.0, 9.0, 0.0), 4.0);
        assert_eq!(xyz(landscape_spline_eval_position(s, 0.0)), [1.0, 2.0, 3.0]);
        assert_eq!(xyz(landscape_spline_eval_position(s, 1.0)), [5.0, 6.0, 9.0]);
        assert_eq!(xyz(landscape_spline_eval_position(s, 0.5)), [3.0, 4.0, 6.0]);
        assert_eq!(
            xyz(landscape_spline_eval_position(s, 0.25)),
            [2.0, 3.0, 4.5]
        );
        assert_eq!(xyz(landscape_spline_eval_position(s, 1.5)), [5.0, 6.0, 9.0]);
        assert_eq!(
            lanes(landscape_spline_eval_tangent(s, 2.0)),
            [1.0, 0.0, 0.0, 0.0]
        );

        landscape_spline_add_point(s, v(6.0, 4.0, 2.0, 0.0), 1.0);
        assert_eq!(
            xyz(landscape_spline_eval_position(s, 0.75)),
            [5.5, 5.0, 5.5]
        );
        // Slightly negative t extrapolates from the first segment.
        assert_eq!(
            xyz(landscape_spline_eval_position(s, -0.25)),
            [-1.0, 0.0, 0.0]
        );
        // NaN selects segment 0 and yields NaN.
        assert!(
            xyz(landscape_spline_eval_position(s, f32::NAN))
                .iter()
                .all(|f| f.is_nan())
        );
        landscape_spline_destroy(s);
    }
}

#[test]
fn capacity_and_mesh_stub() {
    unsafe extern "C" fn cb(_: Vec3, _: Vec3, _: Vec3, _: Vec3) {
        panic!("generate_mesh must not call the callback");
    }
    // SAFETY: the spline is live until destroyed.
    unsafe {
        let s = landscape_spline_create();
        for i in 0..SPLINE_MAX_POINTS {
            landscape_spline_add_point(s, v(i as f32, 1.0, -1.0, 0.0), 0.5);
        }
        landscape_spline_add_point(s, v(999.0, 999.0, 999.0, 0.0), 9.0);
        assert_eq!((*s).point_count as usize, SPLINE_MAX_POINTS);
        assert_eq!(lanes((*s).points[SPLINE_MAX_POINTS - 1].position)[0], 127.0);
        assert_eq!(
            xyz(landscape_spline_eval_position(s, 1.0)),
            [127.0, 1.0, -1.0]
        );
        landscape_spline_generate_mesh(s, Some(cb));
        landscape_spline_destroy(s);
    }
}
