//! The cinematic sequence table, its playback and the camera queries.
//!
//! The C file keeps 64 sequences in a static table and one playing sequence.
//! This port keeps the same table on the heap, allocated once and then reused
//! in place, so a pointer from `cinematic_get_current_sequence` stays valid
//! until shutdown, as a pointer into the C table does.
//!
//! The struct layouts mirror the C definitions field for field. A `Vec3` is
//! the 16-byte `CVec3` from `engine_math`.

use core::ffi::CStr;
use core::ffi::{c_char, c_int};
use core::ptr::null_mut;
use std::sync::{Mutex, MutexGuard, PoisonError};

use engine_math::Vec3;
use engine_math::ffi::{CVec3, CVec4};

use crate::c::clog;

const MAX_SEQUENCES: usize = 64;
const MAX_SHOTS: usize = 256;
const MAX_ACTORS: usize = 32;
/// Triggers and actions share this limit, as in the C file.
const MAX_TRIGGERS: usize = 128;

const NAME_LEN: usize = 64;
const ANIMATION_LEN: usize = 64;
const CONDITION_LEN: usize = 128;
const STRING_LEN: usize = 256;

/// `CinematicShotType`.
const SHOT_PAN: c_int = 1;
const SHOT_TRACK: c_int = 2;
const SHOT_ORBIT: c_int = 4;
const SHOT_FOLLOW: c_int = 6;

/// `CinematicTriggerType`: only `TIME` does anything.
const TRIGGER_TIME: c_int = 0;

/// `CinematicActionType`.
const ACTION_CAMERA_MOVE: c_int = 0;
const ACTION_CAMERA_FOV: c_int = 1;
const ACTION_ACTOR_MOVE: c_int = 2;
const ACTION_ACTOR_ANIM: c_int = 3;
const ACTION_PLAY_SOUND: c_int = 4;
const ACTION_SHOW_TEXT: c_int = 5;
const ACTION_FADE: c_int = 6;
const ACTION_CUSTOM: c_int = 7;

/// `PI` from `common.h` (`3.14159265359f`). Both literals round to the same
/// `f32`, so this is bit-identical to the C constant.
const PI: f32 = core::f32::consts::PI;

/// `CinematicShot`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct CinematicShot {
    position: CVec3,
    rotation: CVec3,
    fov: f32,
    duration: f32,
    kind: c_int,
    target_position: CVec3,
    control_point: CVec3,
    speed: f32,
    look_at_target: bool,
}

/// `CinematicActor`.
#[repr(C)]
pub struct CinematicActor {
    entity_id: u32,
    start_position: CVec3,
    end_position: CVec3,
    start_rotation: CVec3,
    end_rotation: CVec3,
    animation: [c_char; ANIMATION_LEN],
    start_time: f32,
    duration: f32,
    is_active: bool,
}

/// `CinematicTrigger`.
#[repr(C)]
pub struct CinematicTrigger {
    kind: c_int,
    trigger_time: f32,
    trigger_position: CVec3,
    trigger_event: u32,
    condition: [c_char; CONDITION_LEN],
    triggered: bool,
}

/// `CinematicAction`.
#[repr(C)]
pub struct CinematicAction {
    kind: c_int,
    execution_time: f32,
    target_id: u32,
    vector_data: CVec3,
    float_data: f32,
    string_data: [c_char; STRING_LEN],
    executed: bool,
}

/// `CinematicSequence`.
#[repr(C)]
pub struct CinematicSequence {
    name: [c_char; NAME_LEN],
    shots: [CinematicShot; MAX_SHOTS],
    actors: [CinematicActor; MAX_ACTORS],
    triggers: [CinematicTrigger; MAX_TRIGGERS],
    actions: [CinematicAction; MAX_TRIGGERS],

    shot_count: u32,
    actor_count: u32,
    trigger_count: u32,
    action_count: u32,

    total_duration: f32,
    is_playing: bool,
    current_time: f32,
    current_shot: u32,
    can_skip: bool,
    skippable: bool,
}

/// The sequence table and the playing sequence (an index into the table).
struct State {
    /// Allocated on first use and then reused in place; never reallocated, so
    /// pointers into it stay valid until shutdown.
    sequences: Vec<CinematicSequence>,
    count: u32,
    current: Option<usize>,
}

static STATE: Mutex<State> = Mutex::new(State {
    sequences: Vec::new(),
    count: 0,
    current: None,
});

fn lock() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// An all-zero value. Every C field of these types is an integer, a float,
/// a `bool` or a union of those, and all-zero bytes are valid for each.
fn zeroed<T>() -> T {
    // SAFETY: see the function comment; no field is a reference or a niche.
    unsafe { core::mem::zeroed() }
}

/// Makes sure the table is allocated, zeroing its entries in place. Matches
/// the C `memset` of the static table.
fn reset_table(st: &mut State) {
    if st.sequences.is_empty() {
        st.sequences = (0..MAX_SEQUENCES).map(|_| zeroed()).collect();
    } else {
        for seq in &mut st.sequences {
            *seq = zeroed();
        }
    }
}

/// The bytes of a NUL-terminated buffer, without the NUL.
fn buffer_bytes(buf: &[c_char]) -> &[u8] {
    let len = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    // SAFETY: `c_char` and `u8` have the same size and alignment.
    unsafe { core::slice::from_raw_parts(buf.as_ptr().cast::<u8>(), len) }
}

/// `strncpy(dst, src, dst.len())`: copies up to the end of `src` or
/// `dst.len()` bytes, then pads `dst` with zeros.
fn copy_c_string(dst: &mut [c_char], src: &[u8]) {
    let len = src.len().min(dst.len());
    for (d, s) in dst[..len].iter_mut().zip(src) {
        *d = *s as c_char;
    }
    dst[len..].fill(0);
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

/// The three floats of a `Vec3`, without its padding lane.
fn lanes(v: CVec3) -> [f32; 3] {
    // SAFETY: `e` is a valid view of the union: every writer here stores `e`,
    // and every bit pattern of the four floats is a valid `f32`.
    let e = unsafe { v.e };
    [e[0], e[1], e[2]]
}

/// A `Vec3` from its components. The padding lane is zero.
fn vec3(x: f32, y: f32, z: f32) -> CVec3 {
    CVec4 { e: [x, y, z, 0.0] }
}

/// `vec3_distance(a, b)`.
fn distance(a: CVec3, b: CVec3) -> f32 {
    (Vec3::from(a) - Vec3::from(b)).length()
}

/// Whether `id` names a sequence in the table: `1..=count`.
fn valid_id(st: &State, id: u32) -> bool {
    id != 0 && id <= st.count
}

/// The index of a valid 1-based sequence id.
fn index_of(id: u32) -> usize {
    id as usize - 1
}

/// Stops the playing sequence, if there is one.
fn stop_locked(st: &mut State) {
    let Some(idx) = st.current else {
        return;
    };
    let seq = &mut st.sequences[idx];
    seq.is_playing = false;
    seq.current_time = 0.0;
    seq.current_shot = 0;
    let actors = seq.actor_count as usize;
    for actor in &mut seq.actors[..actors] {
        actor.is_active = false;
    }
    clog!(INFO, c"Stopped cinematic sequence: %s", seq.name.as_ptr());
    st.current = None;
}

/// `cinematic_update_actor` for an actor at sequence time `now`.
fn update_actor_at(now: f32, actor: &mut CinematicActor) {
    if !actor.is_active {
        return;
    }

    let elapsed = now - actor.start_time;
    let mut t = elapsed / actor.duration;

    if t >= 1.0 {
        actor.is_active = false;
        return;
    }

    // Smooth interpolation.
    t = t * t * (3.0 - 2.0 * t);

    let start = lanes(actor.start_position);
    let end = lanes(actor.end_position);
    let pos = [
        start[0] + (end[0] - start[0]) * t,
        start[1] + (end[1] - start[1]) * t,
        start[2] + (end[2] - start[2]) * t,
    ];

    let start_rot = lanes(actor.start_rotation);
    let end_rot = lanes(actor.end_rotation);
    let rot = [
        start_rot[0] + (end_rot[0] - start_rot[0]) * t,
        start_rot[1] + (end_rot[1] - start_rot[1]) * t,
        start_rot[2] + (end_rot[2] - start_rot[2]) * t,
    ];

    clog!(
        DEBUG,
        c"Cinematic actor %d: pos(%.2f, %.2f, %.2f) rot(%.2f, %.2f, %.2f)",
        actor.entity_id as c_int,
        pos[0] as f64,
        pos[1] as f64,
        pos[2] as f64,
        rot[0] as f64,
        rot[1] as f64,
        rot[2] as f64
    );
}

/// `cinematic_check_trigger` for a trigger at sequence time `now`.
fn check_trigger_at(now: f32, trigger: &mut CinematicTrigger) {
    if trigger.triggered {
        return;
    }

    let should_trigger = match trigger.kind {
        TRIGGER_TIME => now >= trigger.trigger_time,
        _ => false,
    };

    if should_trigger {
        trigger.triggered = true;
        clog!(
            DEBUG,
            c"Cinematic trigger activated at time %.2f",
            now as f64
        );
    }
}

/// `cinematic_execute_action` for an action at sequence time `now`.
fn execute_action_at(now: f32, action: &mut CinematicAction) {
    if action.executed {
        return;
    }

    if now < action.execution_time {
        return;
    }

    let v = lanes(action.vector_data);
    match action.kind {
        ACTION_CAMERA_MOVE => clog!(
            DEBUG,
            c"Cinematic camera move to (%.2f, %.2f, %.2f)",
            v[0] as f64,
            v[1] as f64,
            v[2] as f64
        ),
        ACTION_CAMERA_FOV => clog!(
            DEBUG,
            c"Cinematic camera FOV: %.2f",
            action.float_data as f64
        ),
        ACTION_ACTOR_MOVE => clog!(
            DEBUG,
            c"Cinematic actor %d move to (%.2f, %.2f, %.2f)",
            action.target_id as c_int,
            v[0] as f64,
            v[1] as f64,
            v[2] as f64
        ),
        ACTION_ACTOR_ANIM => clog!(
            DEBUG,
            c"Cinematic actor %d play animation: %s",
            action.target_id as c_int,
            action.string_data.as_ptr()
        ),
        ACTION_PLAY_SOUND => clog!(
            DEBUG,
            c"Cinematic play sound: %s",
            action.string_data.as_ptr()
        ),
        ACTION_SHOW_TEXT => clog!(
            DEBUG,
            c"Cinematic show text: %s",
            action.string_data.as_ptr()
        ),
        ACTION_FADE => clog!(DEBUG, c"Cinematic fade: %.2f", action.float_data as f64),
        ACTION_CUSTOM => clog!(
            DEBUG,
            c"Cinematic custom action: %s",
            action.string_data.as_ptr()
        ),
        _ => {}
    }

    action.executed = true;
}

/// `cinematic_get_progress` for a sequence that is playing.
fn progress_of(seq: &CinematicSequence) -> f32 {
    seq.current_time / seq.total_duration
}

// On Windows MSVC, snprintf is an inline function in the UCRT headers; the
// linkable symbol lives in legacy_stdio_definitions.lib.
#[cfg_attr(
    all(windows, target_env = "msvc"),
    link(name = "legacy_stdio_definitions")
)]
unsafe extern "C" {
    fn snprintf(buf: *mut c_char, n: usize, format: *const c_char, ...) -> c_int;
}

/// `printf("%.<prec>f")` for a double, using the platform's own `snprintf`
/// so the spelling of NaN and infinity matches the C side exactly (glibc
/// prints `-nan` for a negative NaN, Apple's libc prints `nan`). `prec` is 1
/// or 2 at every call site.
fn c_fixed(v: f64, prec: usize) -> String {
    let fmt: &core::ffi::CStr = if prec == 1 { c"%.1f" } else { c"%.2f" };
    let mut buf = [0u8; 64];
    // SAFETY: `buf` is writable for `buf.len()` bytes, `fmt` is NUL-terminated,
    // and `%f` takes one double, which `v` is.
    let n = unsafe { snprintf(buf.as_mut_ptr().cast(), buf.len(), fmt.as_ptr(), v) };
    let n = (n.max(0) as usize).min(buf.len() - 1);
    String::from_utf8_lossy(&buf[..n]).into_owned()
}

/// Sets up the cinematic system: an empty table and no playing sequence.
#[unsafe(no_mangle)]
pub extern "C" fn cinematic_init() -> bool {
    let mut st = lock();
    reset_table(&mut st);
    st.count = 0;
    st.current = None;
    clog!(INFO, c"Cinematics system initialized");
    true
}

/// Stops any playing sequence and clears the table.
#[unsafe(no_mangle)]
pub extern "C" fn cinematic_shutdown() {
    let mut st = lock();
    stop_locked(&mut st);
    reset_table(&mut st);
    st.count = 0;
    st.current = None;
    clog!(INFO, c"Cinematics system shutdown");
}

/// Creates an empty sequence named `name`. Returns its 1-based id, or 0 when
/// the table is full or the name is NULL.
///
/// # Safety
///
/// `name` must be a NUL-terminated string when it is not NULL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cinematic_create_sequence(name: *const c_char) -> u32 {
    let mut st = lock();
    if name.is_null() || st.count as usize >= MAX_SEQUENCES {
        return 0;
    }
    if st.sequences.is_empty() {
        reset_table(&mut st);
    }
    // SAFETY: the caller guarantees a NUL-terminated string.
    let bytes = unsafe { c_bytes(name) };
    let slot = st.count as usize;
    let seq = &mut st.sequences[slot];
    *seq = zeroed();
    copy_c_string(&mut seq.name[..NAME_LEN - 1], bytes);
    seq.can_skip = true;
    seq.skippable = true;
    st.count += 1;
    st.count
}

/// Appends a shot to a sequence and adds its duration to the total.
///
/// # Safety
///
/// `shot` must point to a readable `CinematicShot` when it is not NULL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cinematic_add_shot(sequence_id: u32, shot: *const CinematicShot) -> bool {
    let mut st = lock();
    if !valid_id(&st, sequence_id) || shot.is_null() {
        return false;
    }
    // SAFETY: the caller guarantees a readable shot.
    let shot = unsafe { *shot };
    let seq = &mut st.sequences[index_of(sequence_id)];
    if seq.shot_count as usize >= MAX_SHOTS {
        return false;
    }
    seq.shots[seq.shot_count as usize] = shot;
    seq.total_duration += shot.duration;
    seq.shot_count += 1;
    true
}

/// Adds an actor to a sequence. The positions are copied when not NULL.
///
/// # Safety
///
/// `start_pos` and `end_pos` must each point to a `Vec3` when not NULL, and
/// `animation` must be NUL-terminated when not NULL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cinematic_add_actor(
    sequence_id: u32,
    entity_id: u32,
    start_pos: *const CVec3,
    end_pos: *const CVec3,
    animation: *const c_char,
    duration: f32,
) -> bool {
    let mut st = lock();
    if !valid_id(&st, sequence_id) {
        return false;
    }
    let seq = &mut st.sequences[index_of(sequence_id)];
    if seq.actor_count as usize >= MAX_ACTORS {
        return false;
    }

    let mut actor: CinematicActor = zeroed();
    actor.entity_id = entity_id;
    if !start_pos.is_null() {
        // SAFETY: the caller guarantees a readable vector.
        actor.start_position = unsafe { *start_pos };
    }
    if !end_pos.is_null() {
        // SAFETY: the caller guarantees a readable vector.
        actor.end_position = unsafe { *end_pos };
    }
    if !animation.is_null() {
        // SAFETY: the caller guarantees a NUL-terminated string.
        let bytes = unsafe { c_bytes(animation) };
        copy_c_string(&mut actor.animation[..ANIMATION_LEN - 1], bytes);
    }
    actor.duration = duration;
    actor.is_active = false;

    seq.actors[seq.actor_count as usize] = actor;
    seq.actor_count += 1;
    true
}

/// Adds a trigger to a sequence. The position is copied when not NULL.
///
/// # Safety
///
/// `position` must point to a `Vec3` when it is not NULL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cinematic_add_trigger(
    sequence_id: u32,
    kind: c_int,
    trigger_time: f32,
    position: *const CVec3,
) -> bool {
    let mut st = lock();
    if !valid_id(&st, sequence_id) {
        return false;
    }
    let seq = &mut st.sequences[index_of(sequence_id)];
    if seq.trigger_count as usize >= MAX_TRIGGERS {
        return false;
    }

    let mut trigger: CinematicTrigger = zeroed();
    trigger.kind = kind;
    trigger.trigger_time = trigger_time;
    if !position.is_null() {
        // SAFETY: the caller guarantees a readable vector.
        trigger.trigger_position = unsafe { *position };
    }
    trigger.triggered = false;

    seq.triggers[seq.trigger_count as usize] = trigger;
    seq.trigger_count += 1;
    true
}

/// Adds an action to a sequence.
#[unsafe(no_mangle)]
pub extern "C" fn cinematic_add_action(
    sequence_id: u32,
    kind: c_int,
    execution_time: f32,
    target_id: u32,
) -> bool {
    let mut st = lock();
    if !valid_id(&st, sequence_id) {
        return false;
    }
    let seq = &mut st.sequences[index_of(sequence_id)];
    if seq.action_count as usize >= MAX_TRIGGERS {
        return false;
    }

    let mut action: CinematicAction = zeroed();
    action.kind = kind;
    action.execution_time = execution_time;
    action.target_id = target_id;
    action.executed = false;

    seq.actions[seq.action_count as usize] = action;
    seq.action_count += 1;
    true
}

/// Starts a sequence, stopping any sequence that is playing.
#[unsafe(no_mangle)]
pub extern "C" fn cinematic_play_sequence(sequence_id: u32) -> bool {
    let mut st = lock();
    if !valid_id(&st, sequence_id) {
        clog!(
            ERROR,
            c"Invalid cinematic sequence ID: %d",
            sequence_id as c_int
        );
        return false;
    }

    stop_locked(&mut st);

    let idx = index_of(sequence_id);
    st.current = Some(idx);
    let seq = &mut st.sequences[idx];
    seq.is_playing = true;
    seq.current_time = 0.0;
    seq.current_shot = 0;

    let actors = seq.actor_count as usize;
    for actor in &mut seq.actors[..actors] {
        actor.is_active = true;
        actor.start_time = 0.0;
    }

    let triggers = seq.trigger_count as usize;
    for trigger in &mut seq.triggers[..triggers] {
        trigger.triggered = false;
    }

    let actions = seq.action_count as usize;
    for action in &mut seq.actions[..actions] {
        action.executed = false;
    }

    clog!(INFO, c"Started cinematic sequence: %s", seq.name.as_ptr());
    true
}

/// Stops the playing sequence, if there is one.
#[unsafe(no_mangle)]
pub extern "C" fn cinematic_stop_sequence() {
    let mut st = lock();
    stop_locked(&mut st);
}

/// Whether a sequence is playing.
#[unsafe(no_mangle)]
pub extern "C" fn cinematic_is_playing() -> bool {
    let st = lock();
    match st.current {
        Some(idx) => st.sequences[idx].is_playing,
        None => false,
    }
}

/// Advances the playing sequence by `delta_time` seconds: the current shot,
/// the actors, the triggers and the actions. Stops the sequence at its end.
#[unsafe(no_mangle)]
pub extern "C" fn cinematic_update(delta_time: f32) {
    let mut st = lock();
    let Some(idx) = st.current else {
        return;
    };
    if !st.sequences[idx].is_playing {
        return;
    }

    let seq = &mut st.sequences[idx];
    seq.current_time += delta_time;
    if seq.current_time >= seq.total_duration {
        stop_locked(&mut st);
        return;
    }

    let seq = &mut st.sequences[idx];
    let mut shot_time = 0.0f32;
    let shots = seq.shot_count as usize;
    for (i, shot) in seq.shots[..shots].iter().enumerate() {
        if shot_time + shot.duration > seq.current_time {
            seq.current_shot = i as u32;
            break;
        }
        shot_time += shot.duration;
    }

    let now = seq.current_time;
    let actors = seq.actor_count as usize;
    for actor in &mut seq.actors[..actors] {
        update_actor_at(now, actor);
    }
    let triggers = seq.trigger_count as usize;
    for trigger in &mut seq.triggers[..triggers] {
        check_trigger_at(now, trigger);
    }
    let actions = seq.action_count as usize;
    for action in &mut seq.actions[..actions] {
        execute_action_at(now, action);
    }
}

/// `cinematic_update_actor`. Uses the playing sequence's time; does nothing
/// when no sequence is playing.
///
/// # Safety
///
/// `actor` must point to a valid `CinematicActor` when it is not NULL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cinematic_update_actor(actor: *mut CinematicActor, _delta_time: f32) {
    if actor.is_null() {
        return;
    }
    let st = lock();
    let Some(idx) = st.current else {
        return;
    };
    let now = st.sequences[idx].current_time;
    // SAFETY: the caller guarantees a valid actor.
    unsafe { update_actor_at(now, &mut *actor) };
}

/// `cinematic_check_trigger`. Uses the playing sequence's time.
///
/// # Safety
///
/// `trigger` must point to a valid `CinematicTrigger` when it is not NULL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cinematic_check_trigger(trigger: *mut CinematicTrigger) {
    if trigger.is_null() {
        return;
    }
    let st = lock();
    let Some(idx) = st.current else {
        return;
    };
    let now = st.sequences[idx].current_time;
    // SAFETY: the caller guarantees a valid trigger.
    unsafe { check_trigger_at(now, &mut *trigger) };
}

/// `cinematic_execute_action`. Uses the playing sequence's time.
///
/// # Safety
///
/// `action` must point to a valid `CinematicAction` when it is not NULL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cinematic_execute_action(action: *mut CinematicAction) {
    if action.is_null() {
        return;
    }
    let st = lock();
    let Some(idx) = st.current else {
        return;
    };
    let now = st.sequences[idx].current_time;
    // SAFETY: the caller guarantees a valid action.
    unsafe { execute_action_at(now, &mut *action) };
}

/// Stops the playing sequence if it is skippable. Returns whether it stopped.
#[unsafe(no_mangle)]
pub extern "C" fn cinematic_skip_sequence() -> bool {
    let mut st = lock();
    let Some(idx) = st.current else {
        return false;
    };
    let seq = &st.sequences[idx];
    if !seq.is_playing || !seq.skippable {
        return false;
    }
    clog!(INFO, c"Skipped cinematic sequence: %s", seq.name.as_ptr());
    stop_locked(&mut st);
    true
}

/// Sets whether a sequence can be skipped.
#[unsafe(no_mangle)]
pub extern "C" fn cinematic_set_skippable(sequence_id: u32, skippable: bool) {
    let mut st = lock();
    if !valid_id(&st, sequence_id) {
        return;
    }
    st.sequences[index_of(sequence_id)].skippable = skippable;
}

/// The playing sequence, or NULL. The pointer is valid until shutdown.
#[unsafe(no_mangle)]
pub extern "C" fn cinematic_get_current_sequence() -> *mut CinematicSequence {
    let mut st = lock();
    match st.current {
        Some(idx) => st.sequences.as_mut_ptr().wrapping_add(idx),
        None => null_mut(),
    }
}

/// The 1-based id of the sequence named `name`, or 0.
///
/// # Safety
///
/// `name` must be a NUL-terminated string when it is not NULL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cinematic_find_sequence(name: *const c_char) -> u32 {
    if name.is_null() {
        return 0;
    }
    // SAFETY: the caller guarantees a NUL-terminated string.
    let wanted = unsafe { c_bytes(name) };
    let st = lock();
    st.sequences[..st.count as usize]
        .iter()
        .position(|seq| buffer_bytes(&seq.name) == wanted)
        .map_or(0, |i| i as u32 + 1)
}

/// The camera of the current shot of the playing sequence. Writes the
/// position, rotation and field of view that are not NULL; writes nothing
/// when no sequence is playing.
///
/// # Safety
///
/// Each output pointer must be writable when it is not NULL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cinematic_get_current_camera(
    out_position: *mut CVec3,
    out_rotation: *mut CVec3,
    out_fov: *mut f32,
) {
    let st = lock();
    let Some(idx) = st.current else {
        return;
    };
    let seq = &st.sequences[idx];
    if !seq.is_playing {
        return;
    }
    let current = seq.current_shot as usize;
    if current >= seq.shot_count as usize {
        return;
    }
    let shot = &seq.shots[current];

    // Time before this shot starts.
    let mut shot_time = 0.0f32;
    for prior in &seq.shots[..current] {
        shot_time += prior.duration;
    }

    let mut progress = (seq.current_time - shot_time) / shot.duration;
    progress = 0.0f32.max(1.0f32.min(progress));
    progress = progress * progress * (3.0 - 2.0 * progress);

    let position = lanes(shot.position);
    let target = lanes(shot.target_position);
    let control = lanes(shot.control_point);

    let mut camera_pos = shot.position;
    let camera_rot = shot.rotation;

    match shot.kind {
        SHOT_PAN => {
            camera_pos = vec3(
                position[0] + (target[0] - position[0]) * progress,
                position[1] + (target[1] - position[1]) * progress,
                position[2] + (target[2] - position[2]) * progress,
            );
        }
        SHOT_TRACK => {
            camera_pos = vec3(
                position[0] + control[0] * progress,
                position[1] + control[1] * progress,
                position[2] + control[2] * progress,
            );
        }
        SHOT_ORBIT => {
            let angle = progress * PI * 2.0;
            let radius = distance(shot.position, shot.target_position);
            camera_pos = vec3(
                target[0] + angle.cos() * radius,
                position[1],
                target[2] + angle.sin() * radius,
            );
        }
        SHOT_FOLLOW => {
            camera_pos = vec3(
                target[0] + position[0],
                target[1] + position[1],
                target[2] + position[2],
            );
        }
        _ => {}
    }

    // SAFETY: each output pointer, when not NULL, is writable per the caller.
    unsafe {
        if !out_position.is_null() {
            *out_position = camera_pos;
        }
        if !out_rotation.is_null() {
            *out_rotation = camera_rot;
        }
        if !out_fov.is_null() {
            *out_fov = shot.fov;
        }
    }
}

/// Progress of the playing sequence in `0..=1` (may exceed the range before
/// it stops), or 0 when none is playing.
#[unsafe(no_mangle)]
pub extern "C" fn cinematic_get_progress() -> f32 {
    let st = lock();
    match st.current {
        Some(idx) if st.sequences[idx].is_playing => progress_of(&st.sequences[idx]),
        _ => 0.0,
    }
}

/// Writes a one-line description of the playing sequence into `out_info`,
/// at most `max_length - 1` bytes and then a NUL.
///
/// # Safety
///
/// `out_info` must be writable for `max_length` bytes when it is not NULL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cinematic_get_info(out_info: *mut c_char, max_length: u32) {
    if out_info.is_null() || max_length == 0 {
        return;
    }

    let text: Vec<u8> = {
        let st = lock();
        match st.current {
            None => b"No cinematic playing".to_vec(),
            Some(idx) => {
                let seq = &st.sequences[idx];
                // C's cinematic_get_progress: 0 unless the sequence is playing.
                // A stopped sequence with no shots would otherwise be 0/0 (NaN).
                let fraction = if seq.is_playing {
                    progress_of(seq)
                } else {
                    0.0f32
                };
                let progress = fraction * 100.0f32;
                let mut out = b"Cinematic: ".to_vec();
                out.extend_from_slice(buffer_bytes(&seq.name));
                out.extend_from_slice(
                    format!(
                        ", Shot {}/{}, {}% complete, {}s/{}s",
                        seq.current_shot + 1,
                        seq.shot_count,
                        c_fixed(progress as f64, 1),
                        c_fixed(seq.current_time as f64, 2),
                        c_fixed(seq.total_duration as f64, 2),
                    )
                    .as_bytes(),
                );
                out
            }
        }
    };

    // snprintf: at most `max_length - 1` bytes, then a NUL.
    let room = max_length as usize - 1;
    let n = text.len().min(room);
    // SAFETY: the caller guarantees `max_length` writable bytes.
    let out =
        unsafe { core::slice::from_raw_parts_mut(out_info.cast::<u8>(), max_length as usize) };
    out[..n].copy_from_slice(&text[..n]);
    out[n] = 0;
}

/// One lock for every test module that touches the global sequence table.
#[cfg(test)]
static TEST_SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
#[path = "lifecycle_tests.rs"]
mod lifecycle_tests;

#[cfg(test)]
#[path = "golden_tests.rs"]
mod golden_tests;
