//! UI animation from `src/engine/ui/ui_animation.c`, ported to Rust: easing
//! curves (quad, cubic, elastic, bounce, cubic bezier), float/Vec2/Vec4
//! tweens and keyframe tracks applied to widget properties or bound targets,
//! the global active list with sequencing, auto-destroy and completion
//! callbacks, and the screen transitions. Every export keeps its C name and
//! ABI (`ui_animation.h`). The widget base (`widget.c`), the unified
//! allocator and logger, and libm (`powf`, `sinf`) stay in C and are called
//! through [`c`].
//!
//! The arithmetic keeps the C operation order, and the double-precision
//! constants (`(2 * M_PI) / 3` and `(2 * M_PI) / 4.5f`) are computed in `f64`
//! and rounded to `f32` exactly as C does, so every result matches bit for
//! bit.
//!
//! Deliberate differences from the C code (all where C reads uninitialised
//! memory or dereferences NULL):
//! - The Vec2/Vec4 values the interpolation helpers build have their unused
//!   upper lanes set to zero; C leaves them uninitialised (`Vec2 r;`), so
//!   whatever happened to be on the stack reached `widget_set_position` /
//!   `widget_set_size` and bound `Vec2` targets. Only `x`/`y` are meaningful.
//! - `ui_animate_fade(NULL, ...)` returns NULL without allocating; C reads
//!   `widget->opacity` through NULL and crashes.
//! - When `ui_transition_screen` cannot allocate its `TransitionData`, the
//!   port skips the writes into it and the completion callbacks skip the
//!   widget calls for a NULL `user_data` (they still `FREE` it, which is a
//!   no-op for NULL); C writes through the NULL pointer and crashes.
//!
//! Every other behaviour matches C, including the quirks: a positive `delay`
//! swallows the whole frame's `delta_time` (the leftover is not carried into
//! `elapsed`); a completion callback that changes the list head makes
//! `ui_animation_update` restart from the new head (so it can visit an
//! animation twice in one frame); `ui_animation_stop` does not clear
//! `is_finished`; `ui_animation_init` drops the list without freeing it.

#![allow(
    clippy::missing_safety_doc,
    reason = "every export mirrors a C function; the C header is the contract"
)]
#![allow(
    improper_ctypes,
    improper_ctypes_definitions,
    reason = "Vec2 and Vec4 carry a float32x4_t / __m128 member, which rustc calls \
              FFI-unsafe, but they mirror the C unions exactly; that is what fixes \
              the calling convention"
)]

mod c;
mod easing;
#[cfg(test)]
mod tests;
mod types;

pub use types::{
    BoxEdges, KeyframeValue, TweenValues, UIAnimation, UIAnimationCallback, UIKeyframe, Vec2, Vec4,
    Widget, WidgetVfn,
};

use core::ffi::c_void;
use core::ptr;
use core::sync::atomic::{AtomicPtr, Ordering};
use types::TransitionData;

// UIEasingType.
const UI_EASE_LINEAR: u32 = 0;
const UI_EASE_IN_QUAD: u32 = 1;
const UI_EASE_OUT_QUAD: u32 = 2;
const UI_EASE_OUT_CUBIC: u32 = 5;
const UI_EASE_CUSTOM_BEZIER: u32 = 13;

// UIAnimationProperty.
const UI_ANIM_OPACITY: u32 = 0;
const UI_ANIM_POSITION_X: u32 = 1;
const UI_ANIM_POSITION_Y: u32 = 2;
const UI_ANIM_POSITION: u32 = 3;
const UI_ANIM_WIDTH: u32 = 4;
const UI_ANIM_HEIGHT: u32 = 5;
const UI_ANIM_SIZE: u32 = 6;
const UI_ANIM_BACKGROUND_COLOR: u32 = 7;
const UI_ANIM_TEXT_COLOR: u32 = 8;
const UI_ANIM_BORDER_COLOR: u32 = 9;
const UI_ANIM_CUSTOM_FLOAT: u32 = 10;
const UI_ANIM_CUSTOM_VEC2: u32 = 11;
const UI_ANIM_CUSTOM_VEC4: u32 = 12;

// UITransitionType.
const UI_TRANSITION_FADE: u32 = 0;
const UI_TRANSITION_SLIDE_LEFT: u32 = 1;
const UI_TRANSITION_SLIDE_RIGHT: u32 = 2;
const UI_TRANSITION_SLIDE_UP: u32 = 3;
const UI_TRANSITION_SLIDE_DOWN: u32 = 4;
const UI_TRANSITION_ZOOM: u32 = 5;

// UIAnimationMode.
const UI_ANIM_MODE_TWEEN: u32 = 0;
const UI_ANIM_MODE_KEYFRAME: u32 = 1;

/// `g_active_animations`. The module is single-threaded like the C code;
/// the atomic only gives the global a safe home.
static ACTIVE: AtomicPtr<UIAnimation> = AtomicPtr::new(ptr::null_mut());

fn head() -> *mut UIAnimation {
    ACTIVE.load(Ordering::Relaxed)
}

fn set_head(anim: *mut UIAnimation) {
    ACTIVE.store(anim, Ordering::Relaxed);
}

/// `ui_lerp`.
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// `ui_vec2_lerp_custom` on raw lanes (upper lanes zero; see the crate docs).
fn lerp2(a: &[f32], b: &[f32], t: f32) -> Vec2 {
    Vec2::new(lerp(a[0], b[0], t), lerp(a[1], b[1], t))
}

/// `ui_vec4_lerp_custom` on raw lanes.
fn lerp4(a: &[f32], b: &[f32], t: f32) -> Vec4 {
    Vec4::new(
        lerp(a[0], b[0], t),
        lerp(a[1], b[1], t),
        lerp(a[2], b[2], t),
        lerp(a[3], b[3], t),
    )
}

fn lanes_to_vec2(l: &[f32]) -> Vec2 {
    Vec2::from_lanes([l[0], l[1], l[2], l[3]])
}

fn lanes_to_vec4(l: &[f32]) -> Vec4 {
    Vec4::new(l[0], l[1], l[2], l[3])
}

/// `apply_easing`.
unsafe fn apply_easing(t: f32, kind: u32, anim: *const UIAnimation) -> f32 {
    if kind == UI_EASE_CUSTOM_BEZIER {
        if anim.is_null() {
            return t;
        }
        // SAFETY: the caller passes a live animation.
        let a = unsafe { &*anim };
        return easing::evaluate_cubic_bezier(
            t,
            a.bezier_p1_x,
            a.bezier_p1_y,
            a.bezier_p2_x,
            a.bezier_p2_y,
        );
    }
    easing::ease(t, kind)
}

/// `ui_animation_init`: forgets the list (does not free it, as in C).
#[unsafe(no_mangle)]
pub extern "C" fn ui_animation_init() {
    set_head(ptr::null_mut());
}

/// `ui_animation_shutdown`.
#[unsafe(no_mangle)]
pub extern "C" fn ui_animation_shutdown() {
    ui_animation_destroy_all();
}

/// `ui_animation_create`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_animation_create(
    target: *mut Widget,
    property: u32,
    duration: f32,
) -> *mut UIAnimation {
    // SAFETY: a fresh block of the right size, zeroed before use.
    unsafe {
        let anim = c::memory_alloc(size_of::<UIAnimation>()).cast::<UIAnimation>();
        if anim.is_null() {
            c::log_error(c"Failed to allocate UIAnimation");
            return ptr::null_mut();
        }
        ptr::write_bytes(anim.cast::<u8>(), 0, size_of::<UIAnimation>());
        let a = &mut *anim;
        a.target = target;
        a.property = property;
        a.duration = duration;
        a.easing = UI_EASE_LINEAR;
        a.mode = UI_ANIM_MODE_TWEEN;
        a.is_playing = false;
        a.is_finished = false;
        a.auto_destroy = false;
        a.next = head();
        set_head(anim);
        anim
    }
}

/// Unlinks `anim` from the active list if it is there.
unsafe fn unlink(anim: *mut UIAnimation) {
    // SAFETY: the list holds live animations; `anim` is live.
    unsafe {
        if head() == anim {
            set_head((*anim).next);
        } else {
            let mut curr = head();
            while !curr.is_null() && (*curr).next != anim {
                curr = (*curr).next;
            }
            if !curr.is_null() {
                (*curr).next = (*anim).next;
            }
        }
    }
}

/// `ui_animation_chain`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_animation_chain(first: *mut UIAnimation, next: *mut UIAnimation) {
    if first.is_null() || next.is_null() || first == next {
        return;
    }
    // SAFETY: both are live animations.
    unsafe {
        (*first).next_in_sequence = next;
        unlink(next);
        (*next).is_playing = false;
        (*next).elapsed = 0.0;
        (*next).next = ptr::null_mut();
    }
}

/// `ui_animation_destroy`: frees `anim`, its keyframes and (recursively) its
/// sequenced animation.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_animation_destroy(anim: *mut UIAnimation) {
    // SAFETY: NULL or a live animation.
    unsafe {
        if anim.is_null() || (*anim).next_in_sequence == anim {
            return;
        }
        // Sentinel blocks a sequence cycle from freeing this node twice.
        let sequenced = (*anim).next_in_sequence;
        (*anim).next_in_sequence = anim;

        if !(*anim).keyframes.is_null() {
            c::memory_free((*anim).keyframes.cast());
            (*anim).keyframes = ptr::null_mut();
        }

        unlink(anim);

        if !sequenced.is_null() && sequenced != anim {
            ui_animation_destroy(sequenced);
        }

        c::memory_free(anim.cast());
    }
}

/// `ui_animation_destroy_all`.
#[unsafe(no_mangle)]
pub extern "C" fn ui_animation_destroy_all() {
    loop {
        let anim = head();
        if anim.is_null() {
            break;
        }
        // SAFETY: the head of the list is a live animation.
        unsafe { ui_animation_destroy(anim) };
    }
}

/// `ui_animation_set_float`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_animation_set_float(anim: *mut UIAnimation, start: f32, end: f32) {
    // SAFETY: NULL or a live animation.
    if let Some(a) = unsafe { anim.as_mut() } {
        a.mode = UI_ANIM_MODE_TWEEN;
        a.values.lanes[0] = start;
        a.values.lanes[1] = end;
    }
}

/// `ui_animation_set_vec2`: copies both whole 16-byte unions, as C does.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_animation_set_vec2(anim: *mut UIAnimation, start: Vec2, end: Vec2) {
    // SAFETY: NULL or a live animation; every Vec2 lane is a float.
    if let Some(a) = unsafe { anim.as_mut() } {
        a.mode = UI_ANIM_MODE_TWEEN;
        a.values.lanes[0..4].copy_from_slice(&start.to_lanes());
        a.values.lanes[4..8].copy_from_slice(&end.to_lanes());
    }
}

/// `ui_animation_set_vec4`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_animation_set_vec4(anim: *mut UIAnimation, start: Vec4, end: Vec4) {
    // SAFETY: NULL or a live animation.
    if let Some(a) = unsafe { anim.as_mut() } {
        a.mode = UI_ANIM_MODE_TWEEN;
        a.values.lanes[0..4].copy_from_slice(&start.lanes());
        a.values.lanes[4..8].copy_from_slice(&end.lanes());
    }
}

/// `ui_animation_set_easing`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_animation_set_easing(anim: *mut UIAnimation, easing: u32) {
    // SAFETY: NULL or a live animation.
    if let Some(a) = unsafe { anim.as_mut() } {
        a.easing = easing;
    }
}

/// `ui_animation_set_bezier_curve`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_animation_set_bezier_curve(
    anim: *mut UIAnimation,
    p1x: f32,
    p1y: f32,
    p2x: f32,
    p2y: f32,
) {
    // SAFETY: NULL or a live animation.
    if let Some(a) = unsafe { anim.as_mut() } {
        a.easing = UI_EASE_CUSTOM_BEZIER;
        a.bezier_p1_x = p1x;
        a.bezier_p1_y = p1y;
        a.bezier_p2_x = p2x;
        a.bezier_p2_y = p2y;
    }
}

unsafe fn bind(anim: *mut UIAnimation, property: u32, target: *mut c_void) {
    // SAFETY: NULL or a live animation.
    if let Some(a) = unsafe { anim.as_mut() } {
        a.property = property;
        a.custom_target = target;
    }
}

/// `ui_animation_bind_float`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_animation_bind_float(anim: *mut UIAnimation, target: *mut f32) {
    // SAFETY: forwarded.
    unsafe { bind(anim, UI_ANIM_CUSTOM_FLOAT, target.cast()) }
}

/// `ui_animation_bind_vec2`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_animation_bind_vec2(anim: *mut UIAnimation, target: *mut Vec2) {
    // SAFETY: forwarded.
    unsafe { bind(anim, UI_ANIM_CUSTOM_VEC2, target.cast()) }
}

/// `ui_animation_bind_vec4`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_animation_bind_vec4(anim: *mut UIAnimation, target: *mut Vec4) {
    // SAFETY: forwarded.
    unsafe { bind(anim, UI_ANIM_CUSTOM_VEC4, target.cast()) }
}

/// `ensure_keyframes_capacity`.
unsafe fn ensure_keyframes_capacity(a: &mut UIAnimation, needed: u32) -> bool {
    if a.keyframe_capacity >= needed && (!a.keyframes.is_null() || needed == 0) {
        return true;
    }
    let mut new_cap = if a.keyframe_capacity == 0 {
        4
    } else {
        a.keyframe_capacity.wrapping_mul(2)
    };
    if new_cap < needed {
        new_cap = needed;
    }
    // SAFETY: `keyframes` is NULL or from this allocator.
    let grown = unsafe {
        c::memory_realloc(
            a.keyframes.cast(),
            new_cap as usize * size_of::<UIKeyframe>(),
        )
    }
    .cast::<UIKeyframe>();
    if grown.is_null() {
        c::log_error(c"Failed to resize keyframes buffer");
        return false;
    }
    a.keyframes = grown;
    a.keyframe_capacity = new_cap;
    true
}

/// `insert_keyframe`: a stable insertion sort by `time`.
unsafe fn insert_keyframe(anim: *mut UIAnimation, frame: UIKeyframe) {
    // SAFETY: a live animation; `keyframes` has room for `count + 1` frames
    // after a successful `ensure_keyframes_capacity`.
    unsafe {
        let a = &mut *anim;
        if !ensure_keyframes_capacity(a, a.keyframe_count.wrapping_add(1)) {
            return;
        }
        let frames = a.keyframes;
        let mut i = a.keyframe_count as usize;
        while i > 0 && (*frames.add(i - 1)).time > frame.time {
            *frames.add(i) = *frames.add(i - 1);
            i -= 1;
        }
        *frames.add(i) = frame;
        a.keyframe_count = a.keyframe_count.wrapping_add(1);
        a.mode = UI_ANIM_MODE_KEYFRAME;
    }
}

unsafe fn add_keyframe(anim: *mut UIAnimation, time: f32, value: [f32; 4], easing: u32) {
    if anim.is_null() {
        return;
    }
    let frame = UIKeyframe {
        time,
        value: KeyframeValue { lanes: value },
        easing,
    };
    // SAFETY: a live animation.
    unsafe { insert_keyframe(anim, frame) }
}

/// `ui_animation_add_keyframe_float`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_animation_add_keyframe_float(
    anim: *mut UIAnimation,
    time: f32,
    value: f32,
    easing: u32,
) {
    // SAFETY: forwarded.
    unsafe { add_keyframe(anim, time, [value, 0.0, 0.0, 0.0], easing) }
}

/// `ui_animation_add_keyframe_vec2`: stores the whole 16-byte union.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_animation_add_keyframe_vec2(
    anim: *mut UIAnimation,
    time: f32,
    value: Vec2,
    easing: u32,
) {
    // SAFETY: forwarded; every Vec2 lane is a float.
    unsafe { add_keyframe(anim, time, value.to_lanes(), easing) }
}

/// `ui_animation_add_keyframe_vec4`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_animation_add_keyframe_vec4(
    anim: *mut UIAnimation,
    time: f32,
    value: Vec4,
    easing: u32,
) {
    // SAFETY: forwarded.
    unsafe { add_keyframe(anim, time, value.lanes(), easing) }
}

/// `ui_animation_set_delay`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_animation_set_delay(anim: *mut UIAnimation, delay: f32) {
    // SAFETY: NULL or a live animation.
    if let Some(a) = unsafe { anim.as_mut() } {
        a.delay = delay;
    }
}

/// `ui_animation_set_loop`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_animation_set_loop(
    anim: *mut UIAnimation,
    r#loop: bool,
    ping_pong: bool,
) {
    // SAFETY: NULL or a live animation.
    if let Some(a) = unsafe { anim.as_mut() } {
        a.r#loop = r#loop;
        a.ping_pong = ping_pong;
    }
}

/// `ui_animation_set_callback`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_animation_set_callback(
    anim: *mut UIAnimation,
    callback: UIAnimationCallback,
    user_data: *mut c_void,
) {
    // SAFETY: NULL or a live animation.
    if let Some(a) = unsafe { anim.as_mut() } {
        a.on_complete = callback;
        a.user_data = user_data;
    }
}

/// `ui_animation_play`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_animation_play(anim: *mut UIAnimation) {
    // SAFETY: NULL or a live animation.
    if let Some(a) = unsafe { anim.as_mut() } {
        a.is_playing = true;
        a.is_finished = false;
        a.elapsed = 0.0;
        a.reverse = false;
    }
}

/// `ui_animation_stop`: stops and rewinds; `is_finished` is left alone.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_animation_stop(anim: *mut UIAnimation) {
    // SAFETY: NULL or a live animation.
    if let Some(a) = unsafe { anim.as_mut() } {
        a.is_playing = false;
        a.elapsed = 0.0;
        a.reverse = false;
    }
}

/// `ui_animation_pause`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_animation_pause(anim: *mut UIAnimation) {
    // SAFETY: NULL or a live animation.
    if let Some(a) = unsafe { anim.as_mut() } {
        a.is_playing = false;
    }
}

/// `ui_animation_resume`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_animation_resume(anim: *mut UIAnimation) {
    // SAFETY: NULL or a live animation.
    if let Some(a) = unsafe { anim.as_mut() } {
        if !a.is_finished {
            a.is_playing = true;
        }
    }
}

/// `ui_animation_cancel`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_animation_cancel(anim: *mut UIAnimation) {
    // SAFETY: forwarded.
    unsafe { ui_animation_destroy(anim) }
}

/// `property_rank`: 2 for Vec2 properties, 4 for Vec4 ones, else 1.
fn property_rank(property: u32) -> u32 {
    match property {
        UI_ANIM_POSITION | UI_ANIM_SIZE | UI_ANIM_CUSTOM_VEC2 => 2,
        UI_ANIM_BACKGROUND_COLOR
        | UI_ANIM_TEXT_COLOR
        | UI_ANIM_BORDER_COLOR
        | UI_ANIM_CUSTOM_VEC4 => 4,
        _ => 1,
    }
}

/// `apply_float_value`.
unsafe fn apply_float_value(anim: *mut UIAnimation, val: f32) {
    // SAFETY: a live animation; `custom_target` / `target` are what the
    // caller bound.
    unsafe {
        let a = &*anim;
        if a.property == UI_ANIM_CUSTOM_FLOAT {
            if !a.custom_target.is_null() {
                *a.custom_target.cast::<f32>() = val;
            }
            return;
        }
        let w = a.target;
        if w.is_null() {
            return;
        }
        match a.property {
            UI_ANIM_OPACITY => c::widget_set_opacity(w, val),
            UI_ANIM_POSITION_X => {
                let mut pos = c::widget_get_position(w);
                pos.set_lane(0, val);
                c::widget_set_position(w, pos);
            }
            UI_ANIM_POSITION_Y => {
                let mut pos = c::widget_get_position(w);
                pos.set_lane(1, val);
                c::widget_set_position(w, pos);
            }
            UI_ANIM_WIDTH => {
                let mut size = c::widget_get_size(w);
                size.set_lane(0, val);
                c::widget_set_size(w, size);
            }
            UI_ANIM_HEIGHT => {
                let mut size = c::widget_get_size(w);
                size.set_lane(1, val);
                c::widget_set_size(w, size);
            }
            _ => {}
        }
    }
}

/// `apply_vec2_value`.
unsafe fn apply_vec2_value(anim: *mut UIAnimation, val: Vec2) {
    // SAFETY: as in `apply_float_value`.
    unsafe {
        let a = &*anim;
        if a.property == UI_ANIM_CUSTOM_VEC2 {
            if !a.custom_target.is_null() {
                *a.custom_target.cast::<Vec2>() = val;
            }
            return;
        }
        let w = a.target;
        if w.is_null() {
            return;
        }
        match a.property {
            UI_ANIM_POSITION => c::widget_set_position(w, val),
            UI_ANIM_SIZE => c::widget_set_size(w, val),
            _ => {}
        }
    }
}

/// `apply_vec4_value`.
unsafe fn apply_vec4_value(anim: *mut UIAnimation, val: Vec4) {
    // SAFETY: as in `apply_float_value`.
    unsafe {
        let a = &*anim;
        if a.property == UI_ANIM_CUSTOM_VEC4 {
            if !a.custom_target.is_null() {
                *a.custom_target.cast::<Vec4>() = val;
            }
            return;
        }
        let w = a.target;
        if w.is_null() {
            return;
        }
        match a.property {
            UI_ANIM_BACKGROUND_COLOR => c::widget_set_background_color(w, val),
            UI_ANIM_TEXT_COLOR => c::widget_set_text_color(w, val),
            UI_ANIM_BORDER_COLOR => c::widget_set_border_color(w, val),
            _ => {}
        }
    }
}

/// `apply_ui_tween`.
unsafe fn apply_ui_tween(anim: *mut UIAnimation, eased_t: f32) {
    // SAFETY: a live animation.
    unsafe {
        let v = (*anim).values.lanes;
        match property_rank((*anim).property) {
            2 => apply_vec2_value(anim, lerp2(&v[0..4], &v[4..8], eased_t)),
            4 => apply_vec4_value(anim, lerp4(&v[0..4], &v[4..8], eased_t)),
            _ => apply_float_value(anim, lerp(v[0], v[1], eased_t)),
        }
    }
}

/// `apply_keyframe_sample`.
unsafe fn apply_keyframe_sample(anim: *mut UIAnimation, sample: &UIKeyframe) {
    let v = sample.value.lanes;
    // SAFETY: a live animation.
    unsafe {
        match property_rank((*anim).property) {
            2 => apply_vec2_value(anim, lanes_to_vec2(&v)),
            4 => apply_vec4_value(anim, lanes_to_vec4(&v)),
            _ => apply_float_value(anim, v[0]),
        }
    }
}

/// `apply_ui_keyframes`.
unsafe fn apply_ui_keyframes(anim: *mut UIAnimation, final_t: f32) {
    // SAFETY: a live animation whose `keyframes` holds `keyframe_count`
    // frames. Frames are copied out before any callee can run.
    unsafe {
        let frames = (*anim).keyframes;
        let count = (*anim).keyframe_count as usize;
        if frames.is_null() || count == 0 {
            return;
        }
        let first = *frames;
        if count == 1 || final_t <= first.time {
            apply_keyframe_sample(anim, &first);
            return;
        }
        let last = *frames.add(count - 1);
        if final_t >= last.time {
            apply_keyframe_sample(anim, &last);
            return;
        }

        let mut idx = 0;
        for i in 0..count - 1 {
            if final_t >= (*frames.add(i)).time && final_t <= (*frames.add(i + 1)).time {
                idx = i;
                break;
            }
        }
        let k1 = *frames.add(idx);
        let k2 = *frames.add(idx + 1);
        let mut span = k2.time - k1.time;
        if span <= 0.0001 {
            span = 0.0001;
        }
        let mut segment_t = (final_t - k1.time) / span;
        // Same as C's two `if`s: -0.0 and NaN pass through unchanged.
        segment_t = segment_t.clamp(0.0, 1.0);
        let eased = apply_easing(segment_t, k2.easing, anim);
        let (a, b) = (k1.value.lanes, k2.value.lanes);
        match property_rank((*anim).property) {
            2 => apply_vec2_value(anim, lerp2(&a, &b, eased)),
            4 => apply_vec4_value(anim, lerp4(&a, &b, eased)),
            _ => apply_float_value(anim, lerp(a[0], b[0], eased)),
        }
    }
}

/// `ui_animation_update`: advances every playing animation in the active
/// list, applies its value, fires completion callbacks, starts sequenced
/// animations and destroys finished auto-destroy ones.
#[unsafe(no_mangle)]
pub extern "C" fn ui_animation_update(delta_time: f32) {
    let mut curr = head();
    let mut prev: *mut UIAnimation = ptr::null_mut();

    // SAFETY: the list holds live animations. Callbacks may destroy the
    // current animation or add new ones; the checks below follow the C code.
    unsafe {
        while !curr.is_null() {
            let next_backup = (*curr).next;
            let mut exists = true;

            if (*curr).is_playing && !(*curr).is_finished {
                if (*curr).delay > 0.0 {
                    (*curr).delay -= delta_time;
                } else {
                    (*curr).elapsed += delta_time;
                    let duration = if (*curr).duration > 0.0001 {
                        (*curr).duration
                    } else {
                        0.0001
                    };
                    let mut t = (*curr).elapsed / duration;
                    let mut cycle_complete = false;

                    if t >= 1.0 {
                        if (*curr).r#loop {
                            if (*curr).ping_pong {
                                (*curr).reverse = !(*curr).reverse;
                                (*curr).elapsed = 0.0;
                                t = if (*curr).reverse { 1.0 } else { 0.0 };
                            } else {
                                (*curr).elapsed = 0.0;
                                t = 0.0;
                            }
                        } else {
                            t = 1.0;
                            cycle_complete = true;
                            (*curr).is_finished = true;
                            (*curr).is_playing = false;
                        }
                    }

                    let mut final_t = if (*curr).reverse { 1.0 - t } else { t };
                    // Same as C's two `if`s: -0.0 and NaN pass through unchanged.
                    final_t = final_t.clamp(0.0, 1.0);

                    if (*curr).mode == UI_ANIM_MODE_KEYFRAME {
                        apply_ui_keyframes(curr, final_t);
                    } else {
                        let eased = apply_easing(final_t, (*curr).easing, curr);
                        apply_ui_tween(curr, eased);
                    }

                    if cycle_complete {
                        if let Some(cb) = (*curr).on_complete {
                            cb(curr, (*curr).user_data);
                            // Check if destroyed by the callback.
                            if prev.is_null() {
                                if head() != curr {
                                    exists = false;
                                }
                            } else if (*prev).next != curr {
                                exists = false;
                            }
                        }
                    }
                }
            }

            if exists {
                if (*curr).is_finished && !(*curr).is_playing && !(*curr).next_in_sequence.is_null()
                {
                    let next_seq = (*curr).next_in_sequence;
                    (*curr).next_in_sequence = ptr::null_mut();
                    (*next_seq).next = head();
                    set_head(next_seq);
                    ui_animation_play(next_seq);
                }

                if (*curr).auto_destroy && (*curr).is_finished {
                    ui_animation_destroy(curr);
                    curr = next_backup;
                } else {
                    prev = curr;
                    curr = (*curr).next;
                }
            } else {
                curr = if prev.is_null() { head() } else { (*prev).next };
            }
        }
    }
}

/// `ui_animate_fade`. NULL `widget` returns NULL (C crashes; see the crate
/// docs).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_animate_fade(
    widget: *mut Widget,
    target_opacity: f32,
    duration: f32,
    easing: u32,
) -> *mut UIAnimation {
    if widget.is_null() {
        return ptr::null_mut();
    }
    // SAFETY: a live widget.
    unsafe {
        let anim = ui_animation_create(widget, UI_ANIM_OPACITY, duration);
        if !anim.is_null() {
            ui_animation_set_float(anim, (*widget).opacity, target_opacity);
            ui_animation_set_easing(anim, easing);
            ui_animation_play(anim);
        }
        anim
    }
}

/// `ui_animate_move`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_animate_move(
    widget: *mut Widget,
    target_pos: Vec2,
    duration: f32,
    easing: u32,
) -> *mut UIAnimation {
    // SAFETY: NULL or a live widget; `widget.c` handles NULL.
    unsafe {
        let anim = ui_animation_create(widget, UI_ANIM_POSITION, duration);
        if !anim.is_null() {
            ui_animation_set_vec2(anim, c::widget_get_position(widget), target_pos);
            ui_animation_set_easing(anim, easing);
            ui_animation_play(anim);
        }
        anim
    }
}

/// `ui_animate_resize`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_animate_resize(
    widget: *mut Widget,
    target_size: Vec2,
    duration: f32,
    easing: u32,
) -> *mut UIAnimation {
    // SAFETY: NULL or a live widget; `widget.c` handles NULL.
    unsafe {
        let anim = ui_animation_create(widget, UI_ANIM_SIZE, duration);
        if !anim.is_null() {
            ui_animation_set_vec2(anim, c::widget_get_size(widget), target_size);
            ui_animation_set_easing(anim, easing);
            ui_animation_play(anim);
        }
        anim
    }
}

/// `on_fade_out_complete`.
unsafe extern "C" fn on_fade_out_complete(_anim: *mut UIAnimation, user_data: *mut c_void) {
    // SAFETY: `user_data` is the transition's `TransitionData` (or NULL; see
    // the crate docs).
    unsafe {
        let data = user_data.cast::<TransitionData>();
        if !data.is_null() && !(*data).current.is_null() {
            c::widget_set_visible((*data).current, false);
            c::widget_set_opacity((*data).current, 1.0);
        }
        c::memory_free(user_data);
    }
}

/// `on_slide_out_complete`.
unsafe extern "C" fn on_slide_out_complete(_anim: *mut UIAnimation, user_data: *mut c_void) {
    // SAFETY: as in `on_fade_out_complete`.
    unsafe {
        let data = user_data.cast::<TransitionData>();
        if !data.is_null() && !(*data).current.is_null() {
            c::widget_set_visible((*data).current, false);
        }
        c::memory_free(user_data);
    }
}

/// Starts the outgoing animation of a transition and hands it `data`, or
/// frees `data` when there is no outgoing animation.
unsafe fn start_outgoing(
    anim: *mut UIAnimation,
    have_current: bool,
    callback: unsafe extern "C" fn(*mut UIAnimation, *mut c_void),
    data: *mut TransitionData,
) {
    // SAFETY: `anim` is NULL or live; `data` is NULL or ours.
    unsafe {
        if have_current && !anim.is_null() {
            (*anim).auto_destroy = true;
            ui_animation_set_callback(anim, Some(callback), data.cast());
        } else {
            c::memory_free(data.cast());
        }
    }
}

/// The four slide transitions. `axis` is 0 for x, 1 for y; `sign` is -1
/// when the current screen moves towards negative coordinates.
unsafe fn slide(
    current: *mut Widget,
    next: *mut Widget,
    duration: f32,
    data: *mut TransitionData,
    axis: usize,
    sign: f32,
) {
    // SAFETY: `next` is live; `current` is NULL or live.
    unsafe {
        let mut extent = (*next).size.lane(axis);
        if !current.is_null() {
            extent = (*current).size.lane(axis);
        }

        let mut out: *mut UIAnimation = ptr::null_mut();
        if !current.is_null() {
            let mut target = c::widget_get_position(current);
            if sign < 0.0 {
                target.set_lane(axis, target.lane(axis) - extent);
            } else {
                target.set_lane(axis, target.lane(axis) + extent);
            }
            out = ui_animate_move(current, target, duration, UI_EASE_IN_QUAD);
        }
        start_outgoing(out, !current.is_null(), on_slide_out_complete, data);

        let mut start = c::widget_get_position(next);
        // The incoming screen starts on the opposite side.
        start.set_lane(axis, if sign < 0.0 { extent } else { -extent });
        let mut end = start;
        end.set_lane(axis, 0.0);

        c::widget_set_position(next, start);
        let anim2 = ui_animate_move(next, end, duration, UI_EASE_OUT_QUAD);
        if !anim2.is_null() {
            (*anim2).auto_destroy = true;
        }
    }
}

/// `ui_transition_screen`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_transition_screen(
    current: *mut Widget,
    next: *mut Widget,
    kind: u32,
    duration: f32,
) {
    if next.is_null() {
        return;
    }
    // SAFETY: `next` is live; `current` is NULL or live.
    unsafe {
        c::widget_set_visible(next, true);

        let data = c::memory_alloc(size_of::<TransitionData>()).cast::<TransitionData>();
        if !data.is_null() {
            (*data).current = current;
            (*data).next = next;
        }

        match kind {
            UI_TRANSITION_FADE => {
                let mut out = ptr::null_mut();
                if !current.is_null() {
                    out = ui_animate_fade(current, 0.0, duration, UI_EASE_IN_QUAD);
                }
                start_outgoing(out, !current.is_null(), on_fade_out_complete, data);

                c::widget_set_opacity(next, 0.0);
                let anim2 = ui_animate_fade(next, 1.0, duration, UI_EASE_OUT_QUAD);
                if !anim2.is_null() {
                    (*anim2).auto_destroy = true;
                }
            }
            UI_TRANSITION_SLIDE_LEFT => slide(current, next, duration, data, 0, -1.0),
            UI_TRANSITION_SLIDE_RIGHT => slide(current, next, duration, data, 0, 1.0),
            UI_TRANSITION_SLIDE_UP => slide(current, next, duration, data, 1, -1.0),
            UI_TRANSITION_SLIDE_DOWN => slide(current, next, duration, data, 1, 1.0),
            UI_TRANSITION_ZOOM => {
                let mut out = ptr::null_mut();
                if !current.is_null() {
                    out = ui_animate_fade(current, 0.0, duration, UI_EASE_IN_QUAD);
                }
                start_outgoing(out, !current.is_null(), on_fade_out_complete, data);

                c::widget_set_opacity(next, 0.0);
                let final_size = c::widget_get_size(next);
                let final_pos = c::widget_get_position(next);

                let start_scale = 0.5f32;
                let start_size =
                    Vec2::new(final_size.x() * start_scale, final_size.y() * start_scale);
                let start_pos = Vec2::new(
                    final_pos.x() + (final_size.x() - start_size.x()) * 0.5,
                    final_pos.y() + (final_size.y() - start_size.y()) * 0.5,
                );

                c::widget_set_size(next, start_size);
                c::widget_set_position(next, start_pos);

                let anim_fade = ui_animate_fade(next, 1.0, duration, UI_EASE_OUT_CUBIC);
                if !anim_fade.is_null() {
                    (*anim_fade).auto_destroy = true;
                }
                let anim_size = ui_animate_resize(next, final_size, duration, UI_EASE_OUT_CUBIC);
                if !anim_size.is_null() {
                    (*anim_size).auto_destroy = true;
                }
                let anim_pos = ui_animate_move(next, final_pos, duration, UI_EASE_OUT_CUBIC);
                if !anim_pos.is_null() {
                    (*anim_pos).auto_destroy = true;
                }
            }
            _ => {
                if !current.is_null() {
                    c::widget_set_visible(current, false);
                }
                c::widget_set_visible(next, true);
                c::memory_free(data.cast());
            }
        }
    }
}
