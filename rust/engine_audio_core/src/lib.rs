//! The audio core (`src/engine/audio/audio_core.c`), ported to Rust: a table
//! of up to 256 loaded sounds, a list of up to 256 playing voices with
//! volume, pitch and pan, a software mixer that writes interleaved stereo
//! floats, the master / SFX / music volumes, and a sine test-tone generator.
//! There is no platform audio backend in the C file: `audio_core_mix` is the
//! callback a driver would call. Every exported function keeps its C name and
//! ABI (the definitions in `audio_core.c`; see "Header" below).
//!
//! The crate calls back into C for the unified logger (stubbed for
//! `cargo test`) and libm's `sinf`.
//!
//! # C quirks kept on purpose
//!
//! * `audio_core_load_sound` allocates and copies `length` *bytes*, but
//!   stores `length` as the sample count, and `audio_core_generate_test_tone`
//!   passes its sample count. So only the first quarter of a tone is kept,
//!   and the mixer indexes floats up to `length`, i.e. up to four times past
//!   the copy. `channels` and `sample_rate` are ignored.
//! * The pitch "resampling" is `step = (uint32_t)(1.0f / pitch)`, read index
//!   `position / step`, `position += step`: pitches above 1 give step 0.
//! * The mix loop stops at `position >= data_size`, before the loop/stop
//!   branch can run, so a finished voice (looping or not) stays in the list,
//!   marked playing, and contributes nothing.
//! * `audio_core_pause_all` marks every voice stopped, so the next
//!   `audio_core_mix` removes them; `audio_core_resume_all` only logs.
//! * The volume setters and getters work before `audio_core_init`, and
//!   `audio_core_init` / `audio_core_shutdown` reset them (to 1, 0.8, 0.6 and
//!   to 0).
//! * The `LOG_DEBUG("AUDIO", "...")` / `LOG_INFO("AUDIO", "...")` calls pass
//!   `"AUDIO"` as the format and the message as an ignored extra argument;
//!   the port passes the same arguments.
//! * The C stream table is never filled (nothing increments `stream_count`),
//!   so `audio_core_update` and the stream loops of `audio_core_shutdown` and
//!   `audio_core_pause_all` do nothing; the port keeps no stream table.
//!
//! # Intentional divergence from C (all undefined behaviour or crashes in C)
//!
//! * Reading a sample whose bytes lie past the `length`-byte copy (see the
//!   first quirk) reads past the heap block in C; the port reads those bytes
//!   as zero.
//! * Step 0 (pitch above 1, or a pitch whose reciprocal converts to 0) is an
//!   integer division by zero in C (SIGFPE on x86; 0 on arm64). The port
//!   uses read index 0, as arm64 does.
//! * Float-to-`uint32_t` conversions out of range (negative, NaN, too large
//!   duration or `1 / pitch`) are undefined in C; the port uses Rust's
//!   saturating `as` conversion.
//! * `audio_core_load_sound` with NULL data and a non-zero length crashes in
//!   C's `memcpy`; the port returns `UINT32_MAX` and loads nothing.
//! * `audio_core_mix` with a NULL buffer and non-zero frames crashes in C's
//!   `memset`; the port returns without changing anything. (NULL with zero
//!   frames works in both: it only drops stopped voices.)
//! * An allocation failure returns `UINT32_MAX` like C's `malloc` failure;
//!   the tone generator only computes the samples whose bytes are kept, so it
//!   needs a quarter of C's temporary buffer.
//! * The state sits behind a mutex; the C globals are unsynchronized.
//!
//! # Header
//!
//! `audio/audio_core.h` declares `audio_core_play_sfx(const char *, float)`,
//! `audio_core_play_music` and `audio_core_stop_music`, which `audio_core.c`
//! does not define (it defines `audio_core_play_sfx(uint32_t, float, float,
//! bool)` and includes `audio/audio_system.h` instead). The port follows the
//! definitions, which are what links. The unused static `mix_samples` is not
//! ported.

#![allow(
    clippy::missing_safety_doc,
    reason = "every export mirrors a C function; the C source is the contract"
)]

mod c;

use core::ffi::{c_char, c_int};
use std::sync::{Mutex, MutexGuard, PoisonError};

use c::clog;

/// `MAX_SOUNDS`: the number of loaded sounds and of playing voices.
pub const MAX_SOUNDS: usize = 256;
/// `SAMPLE_RATE`.
pub const SAMPLE_RATE: u32 = 44100;
/// `CHANNELS`: the mix output is interleaved stereo.
pub const CHANNELS: u32 = 2;

/// The parts of C's `SoundBuffer` this file uses.
struct SoundBuffer {
    /// The `data_size`-byte copy (`malloc(length)` + `memcpy`).
    data: Vec<u8>,
    /// `data_size`: the `length` argument, used by the mixer as a sample
    /// count.
    data_size: u32,
    /// `loaded`: set for every stored buffer.
    loaded: bool,
    /// `filepath`: the name, truncated to 255 bytes, NUL-terminated.
    filepath: [u8; 256],
}

impl SoundBuffer {
    /// `((float *)buffer->data)[index]`; bytes past the copy read as zero.
    fn sample(&self, index: u32) -> f32 {
        let start = index as usize * 4;
        let mut bytes = [0u8; 4];
        for (k, b) in bytes.iter_mut().enumerate() {
            if let Some(v) = self.data.get(start + k) {
                *b = *v;
            }
        }
        f32::from_ne_bytes(bytes)
    }
}

/// C's `PlayingSound`.
#[derive(Clone, Copy)]
struct PlayingSound {
    /// Index of the sound in `AudioCore::sounds` (`buffer` pointer in C).
    buffer: usize,
    volume: f32,
    pitch: f32,
    pan: f32,
    is_playing: bool,
    is_looping: bool,
    position: u32,
    unique_id: u32,
}

/// C's `AudioCore` (without the never-used stream table and mix buffer).
struct AudioCore {
    initialized: bool,
    master_volume: f32,
    sfx_volume: f32,
    music_volume: f32,
    /// `sound_buffers[0..sound_count]`.
    sounds: Vec<SoundBuffer>,
    /// `playing_sounds[0..playing_count]`.
    playing: Vec<PlayingSound>,
    next_sound_id: u32,
}

impl AudioCore {
    /// `memset(&g_audio_core, 0, sizeof(AudioCore))`.
    const ZERO: AudioCore = AudioCore {
        initialized: false,
        master_volume: 0.0,
        sfx_volume: 0.0,
        music_volume: 0.0,
        sounds: Vec::new(),
        playing: Vec::new(),
        next_sound_id: 0,
    };

    /// The first voice with `unique_id == playing_id`.
    fn voice(&mut self, playing_id: u32) -> Option<&mut PlayingSound> {
        self.playing.iter_mut().find(|s| s.unique_id == playing_id)
    }

    /// `audio_core_load_sound` with the state already locked.
    ///
    /// # Safety
    /// `name` is NULL or readable up to its NUL or 255 bytes; `data` is NULL
    /// or readable for `length` bytes.
    unsafe fn load_sound(&mut self, name: *const c_char, data: *const u8, length: u32) -> u32 {
        if !self.initialized || name.is_null() || self.sounds.len() >= MAX_SOUNDS {
            return u32::MAX;
        }
        let mut copy = Vec::new();
        if copy.try_reserve_exact(length as usize).is_err() {
            return u32::MAX;
        }
        if length != 0 {
            if data.is_null() {
                // C: memcpy from NULL (crash). See the crate docs.
                return u32::MAX;
            }
            // SAFETY: the caller guarantees `length` readable bytes.
            copy.extend_from_slice(unsafe { core::slice::from_raw_parts(data, length as usize) });
        }
        // strncpy(filepath, name, 255); filepath[255] = '\0';
        let mut filepath = [0u8; 256];
        for (k, slot) in filepath.iter_mut().take(255).enumerate() {
            // SAFETY: strncpy reads until the first NUL or 255 bytes.
            let b = unsafe { *name.add(k) } as u8;
            if b == 0 {
                break;
            }
            *slot = b;
        }
        self.sounds.push(SoundBuffer {
            data: copy,
            data_size: length,
            loaded: true,
            filepath,
        });
        (self.sounds.len() - 1) as u32
    }
}

static G_AUDIO_CORE: Mutex<AudioCore> = Mutex::new(AudioCore::ZERO);

fn state() -> MutexGuard<'static, AudioCore> {
    G_AUDIO_CORE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// C's `static inline float clamp(float, float, float)`; NaN passes through.
fn clamp(value: f32, min: f32, max: f32) -> f32 {
    if value < min {
        min
    } else if value > max {
        max
    } else {
        value
    }
}

/// C's `generate_test_tone`, for the first `count` samples.
fn generate_test_tone(buffer: &mut Vec<f32>, count: u32, frequency: f32) {
    for i in 0..count {
        let time = i as f32 / SAMPLE_RATE as f32;
        // 0.3f * sinf(2.0f * M_PI * frequency * time): the argument is
        // computed in double (M_PI is a double) and rounded to float.
        let arg = 2.0f64 * core::f64::consts::PI * f64::from(frequency) * f64::from(time);
        buffer.push(0.3f32 * c::c_sinf(arg as f32));
    }
}

/// Initializes the audio core; a second call only logs.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn audio_core_init() {
    let mut s = state();
    if s.initialized {
        clog!(
            DEBUG,
            c"audio_core_init",
            c"AUDIO",
            c"Audio core already initialized".as_ptr()
        );
        return;
    }
    *s = AudioCore::ZERO;
    s.master_volume = 1.0;
    s.sfx_volume = 0.8;
    s.music_volume = 0.6;
    s.next_sound_id = 1;
    s.initialized = true;
    clog!(
        INFO,
        c"audio_core_init",
        c"AUDIO",
        c"Audio core system initialized".as_ptr()
    );
}

/// Frees every loaded sound and zeroes the whole state.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn audio_core_shutdown() {
    let mut s = state();
    if !s.initialized {
        return;
    }
    *s = AudioCore::ZERO;
    clog!(
        INFO,
        c"audio_core_shutdown",
        c"AUDIO",
        c"Audio core system shutdown".as_ptr()
    );
}

/// Copies `length` bytes of `data` into a new sound named `name`; returns
/// its index, or `UINT32_MAX`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn audio_core_load_sound(
    name: *const c_char,
    data: *const f32,
    length: u32,
    _channels: u32,
    _sample_rate: u32,
) -> u32 {
    // SAFETY: forwarded caller contract.
    unsafe { state().load_sound(name, data.cast(), length) }
}

/// Generates a 0.3-amplitude sine of `duration` seconds and loads it (only
/// its first quarter survives, see the crate docs); returns the sound index,
/// or `UINT32_MAX`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn audio_core_generate_test_tone(
    name: *const c_char,
    frequency: f32,
    duration: f32,
) -> u32 {
    let mut s = state();
    if !s.initialized || s.sounds.len() >= MAX_SOUNDS {
        return u32::MAX;
    }
    let length = (duration * SAMPLE_RATE as f32) as u32;
    // Only the first `length` bytes are kept by load_sound.
    let kept = length.div_ceil(4);
    let mut data = Vec::new();
    if data.try_reserve_exact(kept as usize).is_err() {
        return u32::MAX;
    }
    generate_test_tone(&mut data, kept, frequency);
    // SAFETY: `data` holds `kept * 4 >= length` bytes; `name` per the caller.
    unsafe { s.load_sound(name, data.as_ptr().cast(), length) }
}

/// Starts a voice for sound `sound_id`; returns its unique id, or 0.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn audio_core_play_sfx(
    sound_id: u32,
    volume: f32,
    pitch: f32,
    looping: bool,
) -> u32 {
    let mut s = state();
    if !s.initialized || sound_id as usize >= s.sounds.len() || s.playing.len() >= MAX_SOUNDS {
        return 0;
    }
    if !s.sounds[sound_id as usize].loaded {
        return 0;
    }
    let unique_id = s.next_sound_id;
    s.next_sound_id = s.next_sound_id.wrapping_add(1);
    s.playing.push(PlayingSound {
        buffer: sound_id as usize,
        volume,
        pitch,
        pan: 0.0,
        is_playing: true,
        is_looping: looping,
        position: 0,
        unique_id,
    });
    clog!(
        DEBUG,
        c"audio_core_play_sfx",
        c"AUDIO",
        c"Playing SFX: %s (volume: %.2f, pitch: %.2f)".as_ptr(),
        s.sounds[sound_id as usize].filepath.as_ptr(),
        f64::from(volume),
        f64::from(pitch),
    );
    unique_id
}

/// Removes the voice `playing_id`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn audio_core_stop_sound(playing_id: u32) {
    let mut s = state();
    if !s.initialized {
        return;
    }
    if let Some(i) = s.playing.iter().position(|v| v.unique_id == playing_id) {
        s.playing.remove(i);
    }
}

/// Sets the volume of voice `playing_id`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn audio_core_set_sound_volume(playing_id: u32, volume: f32) {
    let mut s = state();
    if !s.initialized {
        return;
    }
    if let Some(v) = s.voice(playing_id) {
        v.volume = volume;
    }
}

/// Sets the pitch of voice `playing_id`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn audio_core_set_sound_pitch(playing_id: u32, pitch: f32) {
    let mut s = state();
    if !s.initialized {
        return;
    }
    if let Some(v) = s.voice(playing_id) {
        v.pitch = pitch;
    }
}

/// Sets the pan of voice `playing_id`, clamped to [-1, 1].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn audio_core_set_sound_pan(playing_id: u32, pan: f32) {
    let mut s = state();
    if !s.initialized {
        return;
    }
    if let Some(v) = s.voice(playing_id) {
        v.pan = clamp(pan, -1.0, 1.0);
    }
}

/// Mixes every playing voice into `frames` interleaved stereo frames of
/// `output_buffer` (cleared first, clamped to [-1, 1] after), then drops the
/// voices that are no longer playing.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn audio_core_mix(output_buffer: *mut f32, frames: u32) {
    let mut guard = state();
    let s = &mut *guard;
    if !s.initialized {
        return;
    }
    if output_buffer.is_null() && frames != 0 {
        // C: memset(NULL, ...) (crash). See the crate docs.
        return;
    }
    // frames * CHANNELS is unsigned int arithmetic in C.
    let total = frames.wrapping_mul(CHANNELS);
    if total != 0 {
        // SAFETY: the caller provides frames * 2 floats.
        unsafe { core::ptr::write_bytes(output_buffer, 0, total as usize) };
    }

    let master = s.master_volume;
    let sfx = s.sfx_volume;
    for sound in s.playing.iter_mut() {
        if !sound.is_playing {
            continue;
        }
        let buffer = &s.sounds[sound.buffer];
        let final_volume = master * sfx * sound.volume;
        let step = (1.0f32 / sound.pitch) as u32;

        let mut frame = 0u32;
        while frame < frames && sound.position < buffer.data_size {
            // C divides by zero when step is 0; arm64 yields 0.
            let mut src_pos = sound.position.checked_div(step).unwrap_or(0);
            if src_pos >= buffer.data_size {
                if sound.is_looping {
                    sound.position = 0;
                    src_pos = 0;
                } else {
                    sound.is_playing = false;
                    break;
                }
            }
            let sample = buffer.sample(src_pos);

            let (left_gain, right_gain) = if sound.pan < 0.0 {
                (1.0f32, 1.0f32 + sound.pan)
            } else {
                (1.0f32 - sound.pan, 1.0f32)
            };

            let left = frame.wrapping_mul(2) as usize;
            let right = frame.wrapping_mul(2).wrapping_add(1) as usize;
            // SAFETY: both indices are below frames * 2 (the caller's
            // buffer), exactly the C writes.
            unsafe {
                *output_buffer.add(left) += sample * final_volume * left_gain;
                *output_buffer.add(right) += sample * final_volume * right_gain;
            }
            sound.position = sound.position.wrapping_add(step);
            frame += 1;
        }
    }

    for i in 0..total {
        // SAFETY: i < frames * 2, as in C.
        unsafe {
            let p = output_buffer.add(i as usize);
            *p = clamp(*p, -1.0, 1.0);
        }
    }

    s.playing.retain(|v| v.is_playing);
}

/// Advances the streams. C never fills its stream table, so this does
/// nothing (see the crate docs).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn audio_core_update(_dt: f32) {}

/// Sets the master volume, clamped to [0, 1].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn audio_core_set_master_volume(volume: f32) {
    state().master_volume = clamp(volume, 0.0, 1.0);
}

/// Returns the master volume.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn audio_core_get_master_volume() -> f32 {
    state().master_volume
}

/// Sets the SFX volume, clamped to [0, 1].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn audio_core_set_sfx_volume(volume: f32) {
    state().sfx_volume = clamp(volume, 0.0, 1.0);
}

/// Returns the SFX volume.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn audio_core_get_sfx_volume() -> f32 {
    state().sfx_volume
}

/// Sets the music volume, clamped to [0, 1].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn audio_core_set_music_volume(volume: f32) {
    state().music_volume = clamp(volume, 0.0, 1.0);
}

/// Returns the music volume.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn audio_core_get_music_volume() -> f32 {
    state().music_volume
}

/// Returns 1 once initialized, else 0.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn audio_core_is_initialized() -> c_int {
    c_int::from(state().initialized)
}

/// Returns the number of voices in the list (playing or finished).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn audio_core_get_playing_count() -> u32 {
    state().playing.len() as u32
}

/// Drops every voice.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn audio_core_stop_all_sounds() {
    let mut s = state();
    if !s.initialized {
        return;
    }
    s.playing.clear();
}

/// Marks every voice stopped (the next mix drops them).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn audio_core_pause_all() {
    let mut s = state();
    if !s.initialized {
        return;
    }
    for v in s.playing.iter_mut() {
        v.is_playing = false;
    }
    clog!(DEBUG, c"audio_core_pause_all", c"Pausing all audio");
}

/// Only logs (C does not track paused voices).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn audio_core_resume_all() {
    let s = state();
    if !s.initialized {
        return;
    }
    clog!(DEBUG, c"audio_core_resume_all", c"Resuming all audio");
}

#[cfg(test)]
mod tests;

/// The C functions the crate calls, for `cargo test`.
#[cfg(test)]
mod test_stubs {
    use core::ffi::{CStr, c_char, c_int};
    use std::sync::Mutex;

    /// `(level, category, function, format)` of every logger call.
    pub(crate) static LOGS: Mutex<Vec<(c_int, c_int, String, String)>> = Mutex::new(Vec::new());

    /// Non-variadic stand-in: records the level, category, function and
    /// format, not the variadic arguments (their ABI differs by platform).
    #[unsafe(no_mangle)]
    extern "C" fn unified_logger_log(
        level: c_int,
        category: c_int,
        _file: *const c_char,
        _line: c_int,
        function: *const c_char,
        format: *const c_char,
    ) {
        // SAFETY: the crate always passes NUL-terminated literals.
        let (function, format) = unsafe {
            (
                CStr::from_ptr(function).to_string_lossy().into_owned(),
                CStr::from_ptr(format).to_string_lossy().into_owned(),
            )
        };
        LOGS.lock()
            .unwrap_or_else(|e| e.into_inner())
            .push((level, category, function, format));
    }
}
