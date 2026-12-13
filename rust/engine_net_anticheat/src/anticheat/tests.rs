use super::*;
use crate::test_stubs::{logs, serial, set_now};
use core::ptr;

fn v(x: f32, y: f32, z: f32) -> CVec3 {
    CVec3 { e: [x, y, z, 0.0] }
}

fn stats() -> [u32; 5] {
    let mut out = [0u32; 5];
    let [a, b, c, d, e] = &mut out;
    // SAFETY: five writable counters.
    unsafe { anticheat_get_statistics(a, b, c, d, e) };
    out
}

fn mv(id: u64, pos: CVec3, vel: CVec3, t: u64) -> bool {
    // SAFETY: a C string.
    unsafe { anticheat_validate_movement(id, c"tester".as_ptr(), pos, vel, t) }
}

fn hit(id: u64, t: u64) -> bool {
    // SAFETY: a C string.
    unsafe { anticheat_validate_combat(id, c"tester".as_ptr(), t, true) }
}

#[test]
fn disabled_until_init() {
    let _g = serial();
    anticheat_shutdown();
    assert!(mv(1, v(1e9, 0.0, 0.0), v(0.0, 99.0, 0.0), 5));
    assert!(hit(1, 5));
    assert!(!anticheat_is_player_banned(1));
    // No profile was made, so nothing to ban or kick.
    // SAFETY: a C string.
    unsafe {
        anticheat_ban_player(1, c"x".as_ptr());
        anticheat_kick_player(1, c"x".as_ptr());
    }
    assert_eq!(stats(), [0; 5]);
}

#[test]
fn speed_fly_and_teleport() {
    let _g = serial();
    set_now(1000);
    assert!(anticheat_init(4));
    // Profile made at t=1000 at the origin; 20 units in 1 s is allowed.
    assert!(mv(7, v(20.0, 0.0, 0.0), v(0.0, 0.0, 0.0), 2000));
    // Same timestamp: ignored.
    assert!(mv(7, v(9e9, 0.0, 0.0), v(0.0, 0.0, 0.0), 2000));
    let warns = logs(3);
    // 30 units in 1 s > 25: speed hack (not a teleport: under 50 units).
    assert!(mv(7, v(50.0, 0.0, 0.0), v(0.0, 0.0, 0.0), 3000));
    assert_eq!(stats(), [0, 0, 1, 0, 0]);
    // Vertical speed 6 > 5 within 3 s: fly hack; 60 units in 0.5 s: speed
    // and teleport too.
    assert!(mv(7, v(110.0, 0.0, 0.0), v(0.0, -6.0, 0.0), 3500));
    assert_eq!(stats(), [0, 0, 2, 1, 0]);
    assert_eq!(logs(3), warns + 4);
}

#[test]
fn threshold_bans_and_stops() {
    let _g = serial();
    set_now(0);
    anticheat_init(0);
    anticheat_update_settings(1.0, 100.0, 5, 2);
    // 5 units in 1 s > 2.5: violation 1.
    assert!(mv(3, v(5.0, 0.0, 0.0), v(0.0, 0.0, 0.0), 1000));
    let errors = logs(4);
    // Violation 2 reaches the threshold: banned, position not updated.
    assert!(!mv(3, v(10.0, 0.0, 0.0), v(0.0, 0.0, 0.0), 2000));
    assert!(anticheat_is_player_banned(3));
    assert_eq!(logs(4), errors + 1);
    assert_eq!(stats(), [1, 0, 2, 0, 0]);
    // Every later check fails for a banned player.
    assert!(!mv(3, v(10.0, 0.0, 0.0), v(0.0, 0.0, 0.0), 3000));
    assert!(!hit(3, 3000));
    // SAFETY: a C string.
    assert!(!unsafe { anticheat_validate_client(3, c"tester".as_ptr(), 0, 1) });
    // Banning again counts again.
    // SAFETY: a C string.
    unsafe { anticheat_ban_player(3, c"manual".as_ptr()) };
    assert_eq!(stats()[0], 2);
}

#[test]
fn combat_window() {
    let _g = serial();
    set_now(0);
    anticheat_init(8);
    // First hit at t=5000: more than 1000 ms since 0 resets the window.
    for t in 0..5 {
        assert!(hit(9, 5000 + t));
    }
    assert_eq!(stats()[4], 0);
    // The sixth hit in the window is a combat hack.
    assert!(hit(9, 5005));
    assert_eq!(stats()[4], 1);
    // Exactly 1000 ms later is still the same window.
    assert!(hit(9, 6005));
    assert_eq!(stats()[4], 2);
    // More than 1000 ms resets it.
    assert!(hit(9, 7006));
    assert_eq!(stats()[4], 2);
    // A miss is not counted at all.
    // SAFETY: a C string.
    assert!(unsafe { anticheat_validate_combat(9, c"tester".as_ptr(), 7006, false) });
}

#[test]
fn kicks_clients_and_names() {
    let _g = serial();
    set_now(0);
    anticheat_init(2);
    let long = [b'n'; 100]
        .iter()
        .map(|&b| b as c_char)
        .chain([0])
        .collect::<Vec<_>>();
    // SAFETY: C strings (or null).
    unsafe {
        assert!(anticheat_validate_client(4, long.as_ptr(), 0, 0xDEAD));
        assert!(anticheat_validate_client(5, ptr::null(), 0, 0));
        anticheat_kick_player(4, c"afk".as_ptr());
        anticheat_kick_player(5, ptr::null());
        anticheat_kick_player(6, c"unknown".as_ptr());
    }
    assert_eq!(stats()[1], 2);
    let s = system();
    let name = &s.players[s.find(4).unwrap()].username;
    assert!(name[..63].iter().all(|&c| c == b'n' as c_char));
    assert_eq!(name[63], 0);
    assert!(
        s.players[s.find(5).unwrap()]
            .username
            .iter()
            .all(|&c| c == 0)
    );
}

#[test]
fn time_going_backwards_wraps() {
    let _g = serial();
    set_now(10_000);
    anticheat_init(1);
    // dt wraps to a huge value: the speed is ~0, no fly check (dt >= 3000).
    assert!(mv(2, v(100.0, 0.0, 0.0), v(0.0, 50.0, 0.0), 5_000));
    assert_eq!(stats(), [0; 5]);
    let mut out = 0u32;
    // SAFETY: one writable counter, the rest null.
    unsafe {
        anticheat_get_statistics(
            ptr::null_mut(),
            ptr::null_mut(),
            &mut out,
            ptr::null_mut(),
            ptr::null_mut(),
        );
    }
    assert_eq!(out, 0);
}
