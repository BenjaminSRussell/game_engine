use super::*;

/// A synchronizer that frees itself.
struct Sync(*mut StateSynchronizer);

impl Drop for Sync {
    fn drop(&mut self) {
        // SAFETY: created by state_sync_create.
        unsafe { state_sync_destroy(self.0) };
    }
}

fn sync(max: u32) -> Sync {
    Sync(state_sync_create(max))
}

fn v(x: f32, y: f32, z: f32) -> Vec3 {
    Vec3 { x, y, z }
}

fn snapshot(s: &Sync, mask: u32) -> (*mut StateSnapshot, Vec<EntityState>) {
    let mut snap = ptr::null_mut();
    // SAFETY: a live synchronizer and out pointer.
    assert_eq!(
        unsafe { state_sync_create_snapshot(s.0, &mut snap, mask as c_int) },
        0
    );
    // SAFETY: a fresh snapshot.
    let states = unsafe {
        (0..(*snap).state_count as usize)
            .map(|i| *(*snap).states.add(i))
            .collect()
    };
    (snap, states)
}

fn ids(s: &Sync) -> Vec<EntityId> {
    let (snap, states) = snapshot(s, 0);
    // SAFETY: from create_snapshot.
    unsafe { state_sync_free_snapshot(snap) };
    states.iter().map(|st| st.entity_id).collect()
}

#[test]
fn null_arguments_and_capacity() {
    let s = sync(2);
    let p = v(1.0, 2.0, 3.0);
    let null = ptr::null_mut();
    // SAFETY: null pointers where the API allows them.
    unsafe {
        assert_eq!(state_sync_register_entity(null, 1), -1);
        assert_eq!(state_sync_register_entity(s.0, 0), -1);
        assert_eq!(state_sync_register_entity(s.0, 7), 0);
        assert_eq!(state_sync_register_entity(s.0, 7), -2);
        assert_eq!(state_sync_register_entity(s.0, 8), 0);
        assert_eq!(state_sync_register_entity(s.0, 9), -3);
        assert_eq!(state_sync_unregister_entity(null, 7), -1);
        assert_eq!(state_sync_unregister_entity(s.0, 99), -2);
        assert_eq!(state_sync_update_position(s.0, 7, ptr::null()), -1);
        assert_eq!(state_sync_update_position(s.0, 99, &p), -2);
        assert_eq!(state_sync_update_animation(null, 7, 1, 0.5), -1);
        assert_eq!(
            state_sync_update_property(s.0, 7, 32, [1u8].as_ptr().cast(), 1),
            -1
        );
        assert_eq!(state_sync_update_property(s.0, 7, 0, ptr::null(), 1), -1);
        assert_eq!(
            state_sync_update_property(s.0, 7, 0, [0u8; 300].as_ptr().cast(), 257),
            -2
        );
        assert_eq!(
            state_sync_update_property(s.0, 99, 0, [1u8].as_ptr().cast(), 1),
            -3
        );
        assert_eq!(
            state_sync_update_property(s.0, 7, 31, [1u8; 256].as_ptr().cast(), 256),
            0
        );
        assert_eq!(state_sync_create_snapshot(s.0, ptr::null_mut(), 0), -1);
        assert_eq!(state_sync_apply_state(s.0, ptr::null()), -1);
        assert_eq!(state_sync_apply_snapshot(null, ptr::null()), -1);
        let mut out = InterpolatedState::default();
        assert_eq!(state_sync_get_interpolated_state(s.0, 7, 1.5, &mut out), -1);
        assert_eq!(
            state_sync_get_interpolated_state(s.0, 7, -0.1, &mut out),
            -1
        );
        assert_eq!(
            state_sync_get_interpolated_state(s.0, 99, 0.5, &mut out),
            -2
        );
        let mut pp = Vec3::default();
        assert_eq!(state_sync_predict_state(s.0, 7, -1.0, &mut pp), -1);
        assert_eq!(state_sync_predict_state(s.0, 99, 1.0, &mut pp), -2);
        assert_eq!(state_sync_get_statistics(s.0, ptr::null_mut()), -1);
        assert_eq!(state_sync_set_update_rate(s.0, 0), -1);
        assert_eq!(state_sync_set_update_rate(s.0, 60), 0);
        assert_eq!(state_sync_set_interpolation_enabled(null, true), -1);
        assert_eq!(state_sync_set_prediction_enabled(null, true), -1);
        state_sync_destroy(null);
        state_sync_free_snapshot(ptr::null_mut());
        state_sync_free_delta_compressed(ptr::null_mut());
    }
    let mut stats = SyncStatistics::default();
    // SAFETY: a live synchronizer.
    assert_eq!(unsafe { state_sync_get_statistics(s.0, &mut stats) }, 0);
    assert_eq!(stats.synchronized_entities, 2);
}

#[test]
fn unregister_moves_the_last_entity() {
    let s = sync(0);
    for id in 1..=4 {
        // SAFETY: a live synchronizer.
        assert_eq!(unsafe { state_sync_register_entity(s.0, id) }, 0);
    }
    // SAFETY: a live synchronizer.
    assert_eq!(unsafe { state_sync_unregister_entity(s.0, 2) }, 0);
    assert_eq!(ids(&s), [1, 4, 3]);
    // SAFETY: a live synchronizer.
    assert_eq!(unsafe { state_sync_register_entity(s.0, 2) }, 0);
    assert_eq!(ids(&s), [1, 4, 3, 2]);
}

#[test]
fn snapshot_apply_and_delta_round_trip() {
    let s = sync(8);
    // SAFETY: live synchronizer and values.
    unsafe {
        state_sync_register_entity(s.0, 5);
        state_sync_update_position(s.0, 5, &v(1.0, 2.0, 3.0));
        state_sync_update_velocity(s.0, 5, &v(0.5, 0.0, -1.0));
        state_sync_update_rotation(
            s.0,
            5,
            &Quat {
                x: 0.0,
                y: 1.0,
                z: 0.0,
                w: 0.0,
            },
        );
        state_sync_update_animation(s.0, 5, 3, 0.25);
    }
    let (snap, states) = snapshot(&s, STATE_CHANGE_POSITION | STATE_CHANGE_SCALE);
    let st = states[0];
    assert_eq!((st.entity_id, st.change_flags), (5, 5));
    assert_eq!(
        (st.position, st.scale, st.velocity),
        (v(1.0, 2.0, 3.0), v(1.0, 1.0, 1.0), v(0.5, 0.0, -1.0))
    );
    assert_eq!((st.animation_id, st.animation_time), (3, 0.25));
    assert_eq!(
        (st.property_count, st.property_data, st.angular_velocity),
        (0, ptr::null_mut(), Vec3::default())
    );

    // Delta: a raw copy of the state array.
    let mut c = ptr::null_mut();
    let mut back = ptr::null_mut();
    // SAFETY: live synchronizer, snapshot and out pointers.
    unsafe {
        assert_eq!(state_sync_delta_compress_snapshot(s.0, snap, &mut c), 0);
        assert_eq!(((*c).size, (*c).entity_count), (112, 1));
        assert_eq!(state_sync_delta_decompress(s.0, c, &mut back), 0);
        assert_eq!((*back).state_count, 1);
        let a = core::slice::from_raw_parts((*snap).states.cast::<u8>(), 112);
        let b = core::slice::from_raw_parts((*back).states.cast::<u8>(), 112);
        assert_eq!(a, b);
        state_sync_free_delta_compressed(c);
        state_sync_free_snapshot(back);
    }

    // Applying takes only the flagged fields.
    let mut remote = st;
    remote.position = v(9.0, 9.0, 9.0);
    remote.scale = v(2.0, 2.0, 2.0);
    remote.velocity = v(7.0, 7.0, 7.0);
    remote.change_flags = STATE_CHANGE_SCALE;
    // SAFETY: live synchronizer and state.
    assert_eq!(unsafe { state_sync_apply_state(s.0, &remote) }, 0);
    let (snap2, states) = snapshot(&s, 0);
    assert_eq!(
        (states[0].position, states[0].scale, states[0].velocity),
        (v(1.0, 2.0, 3.0), v(2.0, 2.0, 2.0), v(0.5, 0.0, -1.0))
    );
    // SAFETY: from create_snapshot.
    unsafe {
        assert_eq!(state_sync_apply_snapshot(s.0, snap), 0);
        state_sync_free_snapshot(snap);
        state_sync_free_snapshot(snap2);
    }

    let mut stats = SyncStatistics::default();
    // SAFETY: a live synchronizer.
    unsafe { state_sync_get_statistics(s.0, &mut stats) };
    assert_eq!(
        (
            stats.snapshots_created,
            stats.snapshots_applied,
            stats.bytes_transmitted
        ),
        (2, 2, 112)
    );
    assert_eq!(stats.avg_delta_compression_ratio, 0.0);
}

#[test]
fn interpolation_and_prediction() {
    let s = sync(1);
    let mut out = InterpolatedState::default();
    let mut p = Vec3::default();
    // SAFETY: live synchronizer and values.
    unsafe {
        state_sync_register_entity(s.0, 3);
        state_sync_update_position(s.0, 3, &v(10.0, 0.0, 0.0));
        state_sync_update_velocity(s.0, 3, &v(2.0, 4.0, 0.0));
        // Nothing applied yet: the current state.
        assert_eq!(state_sync_get_interpolated_state(s.0, 3, 0.5, &mut out), 0);
        assert_eq!(
            (out.position, out.interpolation_factor),
            (v(10.0, 0.0, 0.0), 0.5)
        );

        let mut remote = ZERO_STATE;
        remote.entity_id = 3;
        remote.rotation.w = 1.0;
        state_sync_apply_state(s.0, &remote);
        state_sync_update_rotation(
            s.0,
            3,
            &Quat {
                x: 1.0,
                y: 0.0,
                z: 0.0,
                w: 0.0,
            },
        );
        assert_eq!(state_sync_get_interpolated_state(s.0, 3, 0.5, &mut out), 0);
        // last_state position/scale are zero; rotation is an nlerp.
        assert_eq!(
            (out.position, out.scale),
            (v(5.0, 0.0, 0.0), v(0.5, 0.5, 0.5))
        );
        let h = 0.5f32 / (0.5f32 * 0.5 + 0.5 * 0.5).sqrt();
        assert_eq!((out.rotation.x, out.rotation.w), (h, h));
        assert_eq!(out.velocity, v(2.0, 4.0, 0.0));

        state_sync_set_interpolation_enabled(s.0, false);
        state_sync_get_interpolated_state(s.0, 3, 0.5, &mut out);
        assert_eq!(out.position, v(10.0, 0.0, 0.0));

        // Prediction is off by default.
        assert_eq!(state_sync_predict_state(s.0, 3, 0.5, &mut p), 0);
        assert_eq!(p, v(10.0, 0.0, 0.0));
        state_sync_set_prediction_enabled(s.0, true);
        state_sync_predict_state(s.0, 3, 0.5, &mut p);
        assert_eq!(p, v(11.0, 2.0, 0.0));
    }
}

#[test]
fn timestamps_are_monotonic_milliseconds() {
    let s = sync(1);
    // SAFETY: a live synchronizer.
    unsafe { state_sync_register_entity(s.0, 1) };
    let (snap, states) = snapshot(&s, 0);
    // SAFETY: from create_snapshot.
    let snap_time = unsafe { (*snap).snapshot_time };
    assert!(states[0].timestamp <= snap_time);
    assert!(snap_time > 0);
    // SAFETY: from create_snapshot.
    unsafe { state_sync_free_snapshot(snap) };
}

#[test]
fn delta_with_mismatched_entity_count_is_rejected() {
    let s = sync(4);
    let mut buf = [0u8; 112];
    for (count, size) in [(2u32, 112usize), (0, 112), (1, 111), (1, 0)] {
        let c = DeltaCompressed {
            data: buf.as_mut_ptr(),
            size,
            entity_count: count,
        };
        let mut back: *mut StateSnapshot = ptr::dangling_mut();
        // SAFETY: live synchronizer; `c.data` holds at least `c.size` bytes.
        let rc = unsafe { state_sync_delta_decompress(s.0, &c, &mut back) };
        assert_eq!((count, size, rc), (count, size, -4));
        assert!(back.is_null());
    }
}
