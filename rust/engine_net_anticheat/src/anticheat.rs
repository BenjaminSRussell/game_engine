//! Port of the anti-cheat in `src/engine/network/security/authentication.c`.
//!
//! The arithmetic follows the C expressions in the same order and in `f32`
//! (`sqrtf(dx * dx + dy * dy + dz * dz)`, `distance / (dt / 1000.0f)`, ...),
//! so speeds and the decisions taken on them match the C code bit for bit.
//!
//! Behaviour kept from the C code:
//! - Before `anticheat_init` (and after `anticheat_shutdown`) the system is
//!   disabled: every check passes and no profile is made.
//! - Profiles are made on first sight by any check and are never removed;
//!   the first profile with a player id wins.
//! - Time deltas are unsigned and wrap when time goes backwards.
//! - A violation that reaches the threshold bans the player and fails the
//!   check at once, skipping the remaining checks and the position update.
//! - The expected client hash is never set, so client checks always pass.
//! - The ban duration and the per-profile statistics are kept but never
//!   read, as in C.

// `CVec3` carries the C union's SIMD member so the calling convention
// matches; rustc calls that "not FFI-safe", but it mirrors the C type.
#![allow(improper_ctypes_definitions)]

use crate::c::{self, clog};
use core::ffi::{c_char, c_double, c_uint, c_ulonglong};
use engine_math::ffi::CVec3;
use std::sync::{Mutex, MutexGuard, PoisonError};

/// `MAX_VIOLATIONS_BEFORE_BAN`.
const MAX_VIOLATIONS_BEFORE_BAN: u32 = 10;
/// `SPEED_HACK_THRESHOLD`.
const SPEED_HACK_THRESHOLD: f32 = 2.5;
/// `FLY_HACK_DETECTION_TIME`, in ms.
const FLY_HACK_DETECTION_TIME: u64 = 3000;
/// `COMBAT_HACK_WINDOW`, in ms.
const COMBAT_HACK_WINDOW: u64 = 1000;

/// `PlayerSecurityProfile`.
#[derive(Clone, Copy)]
struct Profile {
    player_id: u64,
    username: [c_char; 64],
    last_position: [f32; 3],
    last_velocity: [f32; 3],
    last_move_time: u64,
    move_distance_total: f32,
    move_count: u32,
    average_speed: f32,
    max_speed: f32,
    speed_violations: u32,
    last_attack_time: u64,
    attacks_in_window: u32,
    combat_violations: u32,
    total_violations: u32,
    last_violation_time: u64,
    is_suspicious: bool,
    is_banned: bool,
    client_hash: u32,
    expected_client_hash: u32,
    client_validated: bool,
}

/// `AntiCheatSystem`.
struct System {
    players: Vec<Profile>,
    enabled: bool,
    max_allowed_speed: f32,
    max_vertical_speed: f32,
    max_attacks_per_second: u32,
    teleport_distance_threshold: f32,
    violation_threshold: u32,
    ban_duration_ms: u64,
    total_bans: u32,
    total_kicks: u32,
    speed_hacks_detected: u32,
    fly_hacks_detected: u32,
    combat_hacks_detected: u32,
}

/// The zeroed `static AntiCheatSystem g_anti_cheat = {0}`.
const OFF: System = System {
    players: Vec::new(),
    enabled: false,
    max_allowed_speed: 0.0,
    max_vertical_speed: 0.0,
    max_attacks_per_second: 0,
    teleport_distance_threshold: 0.0,
    violation_threshold: 0,
    ban_duration_ms: 0,
    total_bans: 0,
    total_kicks: 0,
    speed_hacks_detected: 0,
    fly_hacks_detected: 0,
    combat_hacks_detected: 0,
};

static SYSTEM: Mutex<System> = Mutex::new(OFF);

fn system() -> MutexGuard<'static, System> {
    SYSTEM.lock().unwrap_or_else(PoisonError::into_inner)
}

fn now_ms() -> u64 {
    // SAFETY: the engine clock takes no arguments.
    unsafe { c::get_current_time_ms() }
}

/// The x, y, z lanes of a C `Vec3`.
fn lanes(v: CVec3) -> [f32; 3] {
    // SAFETY: every bit pattern is a valid `[f32; 4]`.
    let e = unsafe { v.e };
    [e[0], e[1], e[2]]
}

/// `calculate_distance(a, b)`.
fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    let dx = a[0] - b[0];
    let dy = a[1] - b[1];
    let dz = a[2] - b[2];
    (dx * dx + dy * dy + dz * dz).sqrt()
}

impl System {
    /// Index of the first profile with this id.
    fn find(&self, player_id: u64) -> Option<usize> {
        self.players.iter().position(|p| p.player_id == player_id)
    }

    /// `find_or_create_profile`.
    ///
    /// # Safety
    /// `username` is null or a C string.
    unsafe fn find_or_create(&mut self, player_id: u64, username: *const c_char) -> usize {
        if let Some(i) = self.find(player_id) {
            return i;
        }
        let mut name = [0 as c_char; 64];
        if !username.is_null() {
            // strncpy(name, username, 63): stops at the terminator.
            for (i, slot) in name.iter_mut().take(63).enumerate() {
                // SAFETY: reads stop at the terminator.
                let ch = unsafe { *username.add(i) };
                if ch == 0 {
                    break;
                }
                *slot = ch;
            }
        }
        self.players.push(Profile {
            player_id,
            username: name,
            last_position: [0.0; 3],
            last_velocity: [0.0; 3],
            last_move_time: now_ms(),
            move_distance_total: 0.0,
            move_count: 0,
            average_speed: 0.0,
            max_speed: 0.0,
            speed_violations: 0,
            last_attack_time: 0,
            attacks_in_window: 0,
            combat_violations: 0,
            total_violations: 0,
            last_violation_time: 0,
            is_suspicious: false,
            is_banned: false,
            client_hash: 0,
            expected_client_hash: 0,
            client_validated: false,
        });
        self.players.len() - 1
    }

    /// Counts a violation on profile `i` at `timestamp`; true when it
    /// reaches the ban threshold.
    fn violation(&mut self, i: usize, timestamp: u64) -> bool {
        let p = &mut self.players[i];
        p.total_violations = p.total_violations.wrapping_add(1);
        p.last_violation_time = timestamp;
        p.is_suspicious = true;
        p.total_violations >= self.violation_threshold
    }

    /// `anticheat_ban_player`.
    fn ban(&mut self, player_id: u64, reason: *const c_char) {
        let Some(i) = self.find(player_id) else {
            return;
        };
        let now = now_ms();
        let p = &mut self.players[i];
        p.is_banned = true;
        p.last_violation_time = now;
        self.total_bans = self.total_bans.wrapping_add(1);
        let p = &self.players[i];
        clog!(
            ERROR,
            c"Player banned: %s (player_id=%llu) reason=%s violations=%u",
            p.username.as_ptr(),
            player_id as c_ulonglong,
            reason,
            p.total_violations as c_uint
        );
    }
}

/// `bool anticheat_init(uint32_t max_players)`.
#[unsafe(no_mangle)]
pub extern "C" fn anticheat_init(max_players: u32) -> bool {
    let mut s = system();
    *s = OFF;
    s.players = Vec::with_capacity(max_players as usize);
    s.enabled = true;
    s.max_allowed_speed = 10.0;
    s.max_vertical_speed = 5.0;
    s.max_attacks_per_second = 5;
    s.teleport_distance_threshold = 50.0;
    s.violation_threshold = MAX_VIOLATIONS_BEFORE_BAN;
    s.ban_duration_ms = 3_600_000;
    clog!(
        INFO,
        c"Anti-cheat system initialized for %u players",
        max_players as c_uint
    );
    true
}

/// `void anticheat_shutdown(void)`.
#[unsafe(no_mangle)]
pub extern "C" fn anticheat_shutdown() {
    *system() = OFF;
    clog!(INFO, c"Anti-cheat system shutdown");
}

/// `bool anticheat_validate_movement(uint64_t player_id, const char *username,
/// Vec3 new_position, Vec3 new_velocity, uint64_t timestamp)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn anticheat_validate_movement(
    player_id: u64,
    username: *const c_char,
    new_position: CVec3,
    new_velocity: CVec3,
    timestamp: u64,
) -> bool {
    let mut s = system();
    if !s.enabled {
        return true;
    }
    // SAFETY: `username` is null or a C string.
    let i = unsafe { s.find_or_create(player_id, username) };
    if s.players[i].is_banned {
        return false;
    }
    let position = lanes(new_position);
    let velocity = lanes(new_velocity);

    let time_delta = timestamp.wrapping_sub(s.players[i].last_move_time);
    if time_delta == 0 {
        return true;
    }
    let seconds = time_delta as f32 / 1000.0;
    let dist = distance(s.players[i].last_position, position);
    let speed = dist / seconds;
    let vertical_speed = velocity[1].abs();

    {
        let p = &mut s.players[i];
        p.move_distance_total += dist;
        p.move_count = p.move_count.wrapping_add(1);
        p.average_speed = p.move_distance_total / (p.move_count as f32 * seconds);
        if speed > p.max_speed {
            p.max_speed = speed;
        }
    }

    if speed > s.max_allowed_speed * SPEED_HACK_THRESHOLD {
        let p = &mut s.players[i];
        p.speed_violations = p.speed_violations.wrapping_add(1);
        let banned = s.violation(i, timestamp);
        s.speed_hacks_detected = s.speed_hacks_detected.wrapping_add(1);
        clog!(
            WARN,
            c"Speed hack detected: %s (player_id=%llu) speed=%.2f",
            username,
            player_id as c_ulonglong,
            speed as c_double
        );
        if banned {
            s.ban(player_id, c"Speed hacking".as_ptr());
            return false;
        }
    }

    if vertical_speed > s.max_vertical_speed && time_delta < FLY_HACK_DETECTION_TIME {
        let banned = s.violation(i, timestamp);
        s.fly_hacks_detected = s.fly_hacks_detected.wrapping_add(1);
        clog!(
            WARN,
            c"Fly hack detected: %s (player_id=%llu) vertical_speed=%.2f",
            username,
            player_id as c_ulonglong,
            vertical_speed as c_double
        );
        if banned {
            s.ban(player_id, c"Fly hacking".as_ptr());
            return false;
        }
    }

    if dist > s.teleport_distance_threshold && time_delta < 1000 {
        let banned = s.violation(i, timestamp);
        clog!(
            WARN,
            c"Teleportation detected: %s (player_id=%llu) distance=%.2f in %llums",
            username,
            player_id as c_ulonglong,
            dist as c_double,
            time_delta as c_ulonglong
        );
        if banned {
            s.ban(player_id, c"Teleportation hacking".as_ptr());
            return false;
        }
    }

    let p = &mut s.players[i];
    p.last_position = position;
    p.last_velocity = velocity;
    p.last_move_time = timestamp;
    true
}

/// `bool anticheat_validate_combat(uint64_t player_id, const char *username,
/// uint64_t timestamp, bool hit_registered)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn anticheat_validate_combat(
    player_id: u64,
    username: *const c_char,
    timestamp: u64,
    hit_registered: bool,
) -> bool {
    let mut s = system();
    if !s.enabled || !hit_registered {
        return true;
    }
    // SAFETY: `username` is null or a C string.
    let i = unsafe { s.find_or_create(player_id, username) };
    if s.players[i].is_banned {
        return false;
    }
    let max_attacks = s.max_attacks_per_second;
    let p = &mut s.players[i];
    if timestamp.wrapping_sub(p.last_attack_time) > COMBAT_HACK_WINDOW {
        p.attacks_in_window = 0;
    }
    p.attacks_in_window = p.attacks_in_window.wrapping_add(1);
    p.last_attack_time = timestamp;

    if p.attacks_in_window > max_attacks {
        p.combat_violations = p.combat_violations.wrapping_add(1);
        let attacks = p.attacks_in_window;
        let banned = s.violation(i, timestamp);
        s.combat_hacks_detected = s.combat_hacks_detected.wrapping_add(1);
        clog!(
            WARN,
            c"Combat hack detected: %s (player_id=%llu) attacks=%u in window",
            username,
            player_id as c_ulonglong,
            attacks as c_uint
        );
        if banned {
            s.ban(player_id, c"Combat hacking".as_ptr());
            return false;
        }
    }
    true
}

/// `bool anticheat_validate_client(uint64_t player_id, const char *username,
/// uint64_t timestamp, uint32_t client_hash)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn anticheat_validate_client(
    player_id: u64,
    username: *const c_char,
    timestamp: u64,
    client_hash: u32,
) -> bool {
    let mut s = system();
    if !s.enabled {
        return true;
    }
    // SAFETY: `username` is null or a C string.
    let i = unsafe { s.find_or_create(player_id, username) };
    if s.players[i].is_banned {
        return false;
    }
    s.players[i].client_hash = client_hash;
    let expected = s.players[i].expected_client_hash;
    if expected != 0 && client_hash != expected {
        s.violation(i, timestamp);
        clog!(
            WARN,
            c"Client hash mismatch: %s (player_id=%llu) expected=%08x got=%08x",
            username,
            player_id as c_ulonglong,
            expected as c_uint,
            client_hash as c_uint
        );
        return false;
    }
    s.players[i].client_validated = true;
    true
}

/// `void anticheat_ban_player(uint64_t player_id, const char *reason)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn anticheat_ban_player(player_id: u64, reason: *const c_char) {
    system().ban(player_id, reason);
}

/// `void anticheat_kick_player(uint64_t player_id, const char *reason)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn anticheat_kick_player(player_id: u64, reason: *const c_char) {
    let mut s = system();
    let Some(i) = s.find(player_id) else {
        return;
    };
    s.total_kicks = s.total_kicks.wrapping_add(1);
    clog!(
        WARN,
        c"Player kicked: %s (player_id=%llu) reason=%s",
        s.players[i].username.as_ptr(),
        player_id as c_ulonglong,
        reason
    );
}

/// `bool anticheat_is_player_banned(uint64_t player_id)`.
#[unsafe(no_mangle)]
pub extern "C" fn anticheat_is_player_banned(player_id: u64) -> bool {
    let s = system();
    s.find(player_id).is_some_and(|i| s.players[i].is_banned)
}

/// `void anticheat_get_statistics(uint32_t *total_bans, uint32_t *total_kicks,
/// uint32_t *speed_hacks, uint32_t *fly_hacks, uint32_t *combat_hacks)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn anticheat_get_statistics(
    total_bans: *mut u32,
    total_kicks: *mut u32,
    speed_hacks: *mut u32,
    fly_hacks: *mut u32,
    combat_hacks: *mut u32,
) {
    let s = system();
    let values = [
        (total_bans, s.total_bans),
        (total_kicks, s.total_kicks),
        (speed_hacks, s.speed_hacks_detected),
        (fly_hacks, s.fly_hacks_detected),
        (combat_hacks, s.combat_hacks_detected),
    ];
    for (out, value) in values {
        if !out.is_null() {
            // SAFETY: a non-null pointer is a writable `uint32_t`.
            unsafe { *out = value };
        }
    }
}

/// `void anticheat_update_settings(float max_speed, float max_vertical_speed,
/// uint32_t max_attacks_per_second, uint32_t violation_threshold)`.
#[unsafe(no_mangle)]
pub extern "C" fn anticheat_update_settings(
    max_speed: f32,
    max_vertical_speed: f32,
    max_attacks_per_second: u32,
    violation_threshold: u32,
) {
    let mut s = system();
    s.max_allowed_speed = max_speed;
    s.max_vertical_speed = max_vertical_speed;
    s.max_attacks_per_second = max_attacks_per_second;
    s.violation_threshold = violation_threshold;
    clog!(
        INFO,
        c"Anti-cheat settings updated: max_speed=%.2f, max_vertical_speed=%.2f, max_attacks=%u, threshold=%u",
        max_speed as c_double,
        max_vertical_speed as c_double,
        max_attacks_per_second as c_uint,
        violation_threshold as c_uint
    );
}

#[cfg(test)]
mod tests;
