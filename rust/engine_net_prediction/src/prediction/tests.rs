//! Port of `tests/net_prediction_test.c`, plus checks of the C quirks the
//! port keeps. The logger is stubbed as in the C test.

use super::*;
use core::ffi::c_char;

/// Reads only the fixed arguments, so declaring it without the variadic
/// tail is fine.
#[unsafe(no_mangle)]
extern "C" fn unified_logger_log(
    _level: i32,
    _category: i32,
    _file: *const c_char,
    _line: i32,
    _function: *const c_char,
    _format: *const c_char,
) {
}

fn cv(x: f32, y: f32, z: f32) -> CVec3 {
    to_c(v3(x, y, z))
}

fn near_eq(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.001
}

#[track_caller]
fn expect_vec(v: CVec3, x: f32, y: f32, z: f32) {
    let v = from_c(v);
    assert!(
        near_eq(v.x, x) && near_eq(v.y, y) && near_eq(v.z, z),
        "got ({}, {}, {}) expected ({x}, {y}, {z})",
        v.x,
        v.y,
        v.z
    );
}

fn zero_frame() -> PredictionFrame {
    // SAFETY: an all-zero PredictionFrame is valid.
    unsafe { core::mem::zeroed() }
}

#[test]
fn null_and_create() {
    // SAFETY: every call tolerates NULL; the system is created and destroyed here.
    unsafe {
        let pred = prediction_create();
        assert!(!pred.is_null());
        prediction_destroy(pred);

        prediction_destroy(ptr::null_mut());
        let origin = cv(1.0, 2.0, 3.0);
        let predicted = prediction_predict_position(
            ptr::null_mut(),
            1,
            origin,
            cv(0.0, 0.0, 0.0),
            cv(0.0, 0.0, 0.0),
            0.016,
        );
        expect_vec(predicted, 1.0, 2.0, 3.0);
        prediction_reconcile(ptr::null_mut(), 1, 1, origin, cv(0.0, 0.0, 0.0));
        prediction_add_frame(ptr::null_mut(), 1, origin, cv(0.0, 0.0, 0.0));
        prediction_clear_history(ptr::null_mut());
        prediction_clear_old_frames(ptr::null_mut(), 1);
        prediction_enable_components(ptr::null_mut(), STATE_COMPONENT_POSITION);
        assert!(!prediction_was_mispredicted(ptr::null_mut()));
        assert_eq!(prediction_get_last_acknowledged_frame(ptr::null_mut()), 0);
        let mut ignored = zero_frame();
        assert!(!prediction_get_frame(ptr::null_mut(), 1, &raw mut ignored));
        assert_eq!(
            prediction_get_frames_to_resimulate(ptr::null_mut(), &raw mut ignored, 1),
            0
        );
        expect_vec(
            prediction_get_current_position(ptr::null_mut()),
            0.0,
            0.0,
            0.0,
        );
        expect_vec(
            prediction_get_current_velocity(ptr::null_mut()),
            0.0,
            0.0,
            0.0,
        );
    }
}

#[test]
fn frame_history() {
    // SAFETY: system created and destroyed here.
    unsafe {
        let pred = prediction_create();
        let mut frame = zero_frame();
        expect_vec(prediction_get_current_position(pred), 0.0, 0.0, 0.0);
        assert!(!prediction_get_frame(pred, 1, &raw mut frame));

        prediction_add_frame(pred, 1, cv(1.0, 2.0, 3.0), cv(4.0, 0.0, 0.0));
        let mut input = 0xA1B2_C3D4u32;
        prediction_add_frame_with_input(
            pred,
            2,
            cv(5.0, 6.0, 7.0),
            cv(0.0, 1.0, 0.0),
            (&raw mut input).cast(),
            4,
        );
        prediction_add_frame(pred, 3, cv(8.0, 9.0, 10.0), cv(0.0, 0.0, 2.0));

        expect_vec(prediction_get_current_position(pred), 8.0, 9.0, 10.0);
        expect_vec(prediction_get_current_velocity(pred), 0.0, 0.0, 2.0);

        assert!(prediction_get_frame(pred, 1, &raw mut frame));
        expect_vec(to_c(frame.position), 1.0, 2.0, 3.0);
        expect_vec(to_c(frame.velocity), 4.0, 0.0, 0.0);
        assert!(!frame.is_confirmed);

        assert!(prediction_get_frame(pred, 2, &raw mut frame));
        assert!(!frame.input_state.is_null());
        assert_eq!(frame.input_size, 4);
        assert_eq!(*frame.input_state.cast::<u32>(), input);
        assert!(!prediction_get_frame(pred, 99, &raw mut frame));

        let mut replay = [zero_frame(); 8];
        assert_eq!(
            prediction_get_frames_to_resimulate(pred, replay.as_mut_ptr(), 8),
            3
        );
        assert_eq!((replay[0].frame_number, replay[2].frame_number), (1, 3));

        prediction_clear_old_frames(pred, 3);
        assert!(!prediction_get_frame(pred, 1, &raw mut frame));
        assert!(!prediction_get_frame(pred, 2, &raw mut frame));
        assert!(prediction_get_frame(pred, 3, &raw mut frame));
        expect_vec(prediction_get_current_position(pred), 8.0, 9.0, 10.0);

        prediction_clear_history(pred);
        assert!(!prediction_get_frame(pred, 3, &raw mut frame));
        expect_vec(prediction_get_current_position(pred), 0.0, 0.0, 0.0);
        assert!(!prediction_was_mispredicted(pred));

        let last = MAX_PREDICTION_HISTORY as u32 + 1;
        for i in 1..=last {
            prediction_add_frame(pred, i, cv(i as f32, 0.0, 0.0), cv(0.0, 0.0, 0.0));
        }
        assert!(!prediction_get_frame(pred, 1, &raw mut frame));
        assert!(prediction_get_frame(pred, 2, &raw mut frame));
        assert!(prediction_get_frame(pred, last, &raw mut frame));
        expect_vec(prediction_get_current_position(pred), last as f32, 0.0, 0.0);
        prediction_destroy(pred);
    }
}

#[test]
fn predict_position_integration() {
    // SAFETY: system created and destroyed here.
    unsafe {
        let pred = prediction_create();
        let pos = prediction_predict_position(
            pred,
            7,
            cv(0.0, 0.0, 0.0),
            cv(10.0, 0.0, 0.0),
            cv(0.0, 0.0, 0.0),
            0.5,
        );
        expect_vec(pos, 5.0, 0.0, 0.0);
        expect_vec(prediction_get_smoothed_position(pred, 7), 5.0, 0.0, 0.0);
        let pos =
            prediction_predict_position(pred, 7, pos, cv(10.0, 0.0, 0.0), cv(0.0, -20.0, 0.0), 0.5);
        expect_vec(pos, 10.0, -5.0, 0.0);
        let mut pos_error = -1.0f32;
        prediction_get_entity_errors(
            pred,
            7,
            &raw mut pos_error,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
        );
        assert!(near_eq(pos_error, 0.0));
        prediction_destroy(pred);
    }
}

#[test]
fn predict_full_state() {
    // SAFETY: system created and destroyed here.
    unsafe {
        let pred = prediction_create();
        let mut current = zero_frame();
        let mut next = zero_frame();
        current.frame_number = 4;
        current.timestamp = 1.0;
        current.position = v3(0.0, 10.0, 0.0);
        current.physics_state.force = v3(0.0, -20.0, 0.0);
        current.physics_state.mass = 2.0;
        current.animation_state.playback_time = 0.25;
        current.health = 80.0;

        prediction_predict_full_state(pred, 3, &raw const current, 0.5, &raw mut next);
        assert_eq!(next.frame_number, 5);
        assert!(near_eq(next.timestamp, 1.5));
        expect_vec(to_c(next.position), 0.0, 7.5, 0.0);
        expect_vec(to_c(next.velocity), 0.0, -5.0, 0.0);
        assert!(near_eq(next.animation_state.playback_time, 0.75));
        assert!(near_eq(next.health, 80.0));

        prediction_enable_components(pred, 0);
        next = zero_frame();
        prediction_predict_full_state(pred, 3, &raw const current, 0.5, &raw mut next);
        expect_vec(to_c(next.position), 0.0, 10.0, 0.0);
        assert!(near_eq(next.animation_state.playback_time, 0.25));

        prediction_predict_full_state(ptr::null_mut(), 3, &raw const current, 0.5, &raw mut next);
        prediction_predict_full_state(pred, 3, ptr::null(), 0.5, &raw mut next);
        prediction_predict_full_state(pred, 3, &raw const current, 0.5, ptr::null_mut());
        prediction_destroy(pred);
    }
}

#[test]
fn reconcile_and_rollback() {
    // SAFETY: systems created and destroyed here.
    unsafe {
        let pred = prediction_create();
        prediction_enable_components(pred, STATE_COMPONENT_POSITION);
        prediction_set_network_quality(pred, 0.25, 0.2);
        let (mut accuracy, mut rtt, mut loss, mut mispredictions) = (0.0f32, 0.0f32, 0.0f32, 99u32);
        prediction_get_stats(
            pred,
            &raw mut accuracy,
            &raw mut rtt,
            &raw mut loss,
            &raw mut mispredictions,
        );
        assert!(near_eq(accuracy, 1.0) && near_eq(rtt, 0.25) && near_eq(loss, 0.2));
        assert_eq!(mispredictions, 0);

        prediction_predict_position(
            pred,
            1,
            cv(0.0, 0.0, 0.0),
            cv(0.0, 0.0, 0.0),
            cv(0.0, 0.0, 0.0),
            0.016,
        );
        prediction_add_frame(pred, 4, cv(0.0, 0.0, 0.0), cv(0.0, 0.0, 0.0));
        prediction_reconcile(pred, 1, 4, cv(0.2, 0.0, 0.0), cv(0.0, 0.0, 0.0));
        assert!(
            !prediction_was_mispredicted(pred),
            "small error should smooth, not roll back"
        );
        let mut pos_error = -1.0f32;
        prediction_get_entity_errors(
            pred,
            1,
            &raw mut pos_error,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
        );
        assert!(near_eq(pos_error, 0.2));
        assert!(near_eq(prediction_get_entity_accuracy(pred, 1), 0.98));
        prediction_update_smoothing(pred, 0.016);
        expect_vec(prediction_get_smoothed_position(pred, 1), 0.0, 0.0, 0.0);
        prediction_destroy(pred);

        let pred = prediction_create();
        prediction_enable_components(pred, STATE_COMPONENT_POSITION);
        prediction_add_frame(pred, 5, cv(0.0, 0.0, 0.0), cv(0.0, 0.0, 0.0));
        prediction_add_frame(pred, 6, cv(0.0, 0.0, 0.0), cv(100.0, 0.0, 0.0));
        prediction_reconcile(pred, 9, 5, cv(10.0, 0.0, 0.0), cv(1.0, 0.0, 0.0));
        assert!(prediction_was_mispredicted(pred));
        let mut frame = zero_frame();
        assert!(prediction_get_frame(pred, 6, &raw mut frame));
        expect_vec(to_c(frame.position), 1.6, 0.0, 0.0);
        expect_vec(to_c(frame.velocity), 100.0, 0.0, 0.0);
        assert!(prediction_get_frame(pred, 5, &raw mut frame));
        expect_vec(to_c(frame.position), 0.0, 0.0, 0.0);
        prediction_get_stats(
            pred,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            &raw mut mispredictions,
        );
        assert_eq!(mispredictions, 1);
        prediction_update_smoothing(pred, 0.2);
        assert!(!prediction_was_mispredicted(pred));
        prediction_destroy(pred);
    }
}

#[test]
fn defaults_are_identity_rotation_and_unit_mass() {
    let identity = Quat {
        w: 1.0,
        x: 0.0,
        y: 0.0,
        z: 0.0,
    };
    // SAFETY: system created and destroyed here.
    unsafe {
        let pred = prediction_create();
        assert_eq!((*pred).smoothed_rotation, identity);
        assert_eq!((*pred).target_rotation, identity);
        let mut state = zero_frame();
        prediction_get_entity_state(pred, 42, &raw mut state);
        assert_eq!(state.component_mask, 0xFFFF);
        assert_eq!(state.rotation, identity);
        assert_eq!(state.physics_state.mass, 1.0);
        expect_vec(to_c(state.physics_state.torque), 0.0, 0.0, 0.0);
        expect_vec(to_c(state.physics_state.force), 0.0, 0.0, 0.0);
        let e = &(*pred).entities[0];
        assert_eq!(e.predicted_rotation, identity);
        assert_eq!(e.server_rotation, identity);
        assert_eq!(e.predicted_physics.mass, 1.0);
        assert_eq!(e.server_physics.mass, 1.0);
        prediction_destroy(pred);
    }
}

#[test]
fn quaternion_helpers_keep_components_in_place() {
    // Normalising a unit quaternion leaves it unchanged.
    let x_axis = Quat {
        w: 0.0,
        x: 1.0,
        y: 0.0,
        z: 0.0,
    };
    assert_eq!(quat_normalize(&x_axis), x_axis);
    let q = quat_normalize(&Quat {
        w: 2.0,
        x: 0.0,
        y: 0.0,
        z: 0.0,
    });
    assert!(near_eq(q.w, 1.0) && q.x == 0.0 && q.y == 0.0 && q.z == 0.0);
    // A zero angle is the identity; a half turn about z is (0, 0, 1, ~0).
    let none = quat_from_axis_angle(&v3(0.0, 0.0, 1.0), 0.0);
    assert!(near_eq(none.w, 1.0) && none.x == 0.0 && none.y == 0.0 && none.z == 0.0);
    let half = quat_from_axis_angle(&v3(0.0, 0.0, 1.0), core::f32::consts::PI);
    assert!(near_eq(half.z, 1.0) && near_eq(half.w, 0.0));
}

#[test]
fn enhanced_frames_own_their_copies() {
    // SAFETY: system created and destroyed here; the frame's buffers
    // outlive the call and are copied.
    unsafe {
        let pred = prediction_create();
        let mut input = [1u8, 2, 3];
        let mut custom = [9u8; 5];
        let mut f = zero_frame();
        f.frame_number = 11;
        f.input_state = input.as_mut_ptr().cast();
        f.input_size = 3;
        f.custom_data_count = 1;
        f.custom_data[0] = CustomStateData {
            data_type: 7,
            data_size: 5,
            data: custom.as_mut_ptr().cast(),
        };
        f.component_mask = 0b1011;
        prediction_add_enhanced_frame(pred, &raw const f);
        let mut out = zero_frame();
        assert!(prediction_get_frame(pred, 11, &raw mut out));
        assert_ne!(out.input_state, f.input_state);
        assert_ne!(out.custom_data[0].data, f.custom_data[0].data);
        assert_eq!(
            core::slice::from_raw_parts(out.custom_data[0].data.cast::<u8>(), 5),
            &custom
        );
        // Overwriting the slot frees the copies (checked by the allocator
        // under sanitizers; here it must simply not crash).
        for i in 0..MAX_PREDICTION_HISTORY as u32 {
            prediction_add_enhanced_frame(pred, &raw const f);
            prediction_add_frame(pred, 100 + i, cv(0.0, 0.0, 0.0), cv(0.0, 0.0, 0.0));
        }
        prediction_destroy(pred);
    }
}
