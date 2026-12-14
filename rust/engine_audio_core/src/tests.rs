//! Unit tests. The state is process-wide, so every test holds `SERIAL` and
//! starts from a fresh `audio_core_init`.

use super::*;
use crate::test_stubs::LOGS;
use std::sync::Mutex;

static SERIAL: Mutex<()> = Mutex::new(());

fn fresh() -> MutexGuard<'static, ()> {
    let g = SERIAL.lock().unwrap_or_else(PoisonError::into_inner);
    // SAFETY: plain calls with no pointer arguments.
    unsafe {
        audio_core_shutdown();
        audio_core_init();
    }
    LOGS.lock().unwrap_or_else(PoisonError::into_inner).clear();
    g
}

fn logs() -> Vec<(c_int, String, String)> {
    LOGS.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .map(|(l, _, f, m)| (*l, f.clone(), m.clone()))
        .collect()
}

fn load(samples: &[f32], length_bytes: u32) -> u32 {
    // SAFETY: `samples` holds at least `length_bytes` bytes in every call.
    unsafe { audio_core_load_sound(c"snd".as_ptr(), samples.as_ptr(), length_bytes, 1, 44100) }
}

#[test]
fn init_shutdown_and_volumes() {
    let _g = fresh();
    // SAFETY: plain calls with no pointer arguments.
    unsafe {
        assert_eq!(audio_core_is_initialized(), 1);
        assert_eq!(audio_core_get_master_volume(), 1.0);
        assert_eq!(audio_core_get_sfx_volume(), 0.8);
        assert_eq!(audio_core_get_music_volume(), 0.6);
        audio_core_init();
        assert_eq!(logs(), vec![(1, "audio_core_init".into(), "AUDIO".into())]);

        audio_core_set_master_volume(2.0);
        audio_core_set_sfx_volume(-1.0);
        audio_core_set_music_volume(0.25);
        assert_eq!(audio_core_get_master_volume(), 1.0);
        assert_eq!(audio_core_get_sfx_volume(), 0.0);
        assert_eq!(audio_core_get_music_volume(), 0.25);
        audio_core_set_music_volume(f32::NAN);
        assert!(audio_core_get_music_volume().is_nan());

        audio_core_shutdown();
        assert_eq!(audio_core_is_initialized(), 0);
        assert_eq!(audio_core_get_master_volume(), 0.0);
        // The setters work while uninitialized; everything else is a no-op.
        audio_core_set_master_volume(0.5);
        assert_eq!(audio_core_get_master_volume(), 0.5);
        assert_eq!(audio_core_play_sfx(0, 1.0, 1.0, false), 0);
        assert_eq!(load(&[1.0], 4), u32::MAX);
        audio_core_init();
        assert_eq!(audio_core_get_master_volume(), 1.0);
    }
}

#[test]
fn load_play_stop_and_limits() {
    let _g = fresh();
    let data = [0.5f32; 4];
    // SAFETY: valid pointers and lengths.
    unsafe {
        assert_eq!(
            audio_core_load_sound(core::ptr::null(), data.as_ptr(), 16, 1, 1),
            u32::MAX
        );
        assert_eq!(
            audio_core_load_sound(c"x".as_ptr(), core::ptr::null(), 4, 1, 1),
            u32::MAX
        );
        for i in 0..MAX_SOUNDS as u32 {
            assert_eq!(load(&data, 16), i);
        }
        assert_eq!(load(&data, 16), u32::MAX);
        assert_eq!(
            audio_core_generate_test_tone(c"t".as_ptr(), 440.0, 0.1),
            u32::MAX
        );

        assert_eq!(audio_core_play_sfx(256, 1.0, 1.0, false), 0);
        for i in 0..MAX_SOUNDS as u32 {
            assert_eq!(audio_core_play_sfx(i, 1.0, 1.0, false), i + 1);
        }
        assert_eq!(audio_core_play_sfx(0, 1.0, 1.0, false), 0);
        assert_eq!(audio_core_get_playing_count(), 256);
        audio_core_stop_sound(10);
        audio_core_stop_sound(10);
        assert_eq!(audio_core_get_playing_count(), 255);
        audio_core_stop_all_sounds();
        assert_eq!(audio_core_get_playing_count(), 0);
        assert_eq!(audio_core_play_sfx(3, 1.0, 1.0, true), 257);
    }
}

#[test]
fn mix_pan_volume_step_and_clamp() {
    let _g = fresh();
    let data = [0.5f32, -0.25, 1.0, 2.0, 0.75, 0.0, 0.0, 0.0];
    let mut out = [9.0f32; 8];
    // SAFETY: valid pointers and lengths.
    unsafe {
        audio_core_set_sfx_volume(1.0);
        let snd = load(&data, 32); // data_size 32 "samples"
        let a = audio_core_play_sfx(snd, 1.0, 1.0, false);
        audio_core_set_sound_pan(a, -0.5);
        audio_core_mix(out.as_mut_ptr(), 4);
        assert_eq!(out, [0.5, 0.25, -0.25, -0.125, 1.0, 0.5, 1.0, 1.0]);

        // pitch 0.5 -> step 2: reads position / 2 and advances by 2.
        audio_core_set_sound_pitch(a, 0.5);
        audio_core_set_sound_pan(a, 3.0); // clamped to 1: left gain 0
        audio_core_set_sound_volume(a, 2.0);
        audio_core_mix(out.as_mut_ptr(), 2);
        // position 4 -> index 2 (1.0), position 6 -> index 3 (2.0).
        assert_eq!(&out[..4], &[0.0, 1.0, 0.0, 1.0]);
        assert_eq!(audio_core_get_playing_count(), 1);

        audio_core_pause_all();
        assert_eq!(
            logs().last().cloned(),
            Some((1, "audio_core_pause_all".into(), "Pausing all audio".into()))
        );
        audio_core_resume_all();
        audio_core_mix(out.as_mut_ptr(), 1);
        assert_eq!(&out[..2], &[0.0, 0.0]);
        assert_eq!(audio_core_get_playing_count(), 0);

        // NULL with zero frames only drops stopped voices.
        audio_core_mix(core::ptr::null_mut(), 0);
    }
}

#[test]
fn finished_voices_stay_and_bytes_past_copy_read_zero() {
    let _g = fresh();
    let data = [0.1f32, 0.1];
    let mut out = [0.0f32; 8];
    // SAFETY: valid pointers and lengths.
    unsafe {
        audio_core_set_sfx_volume(1.0);
        // 2 bytes copied, data_size 2: index 0 is half a float, index 1 is
        // past the copy (zero).
        let snd = load(&data, 2);
        audio_core_play_sfx(snd, 1.0, 1.0, false);
        audio_core_mix(out.as_mut_ptr(), 4);
        let mut half = [0u8; 4];
        half[..2].copy_from_slice(&0.1f32.to_ne_bytes()[..2]);
        assert_ne!(f32::from_ne_bytes(half), 0.0);
        assert_eq!(out[0].to_bits(), f32::from_ne_bytes(half).to_bits());
        assert_eq!(&out[2..], &[0.0; 6]);
        // Finished but still listed.
        assert_eq!(audio_core_get_playing_count(), 1);
    }
}

#[test]
fn test_tone_keeps_first_quarter() {
    let _g = fresh();
    let mut out = [0.0f32; 16];
    // SAFETY: valid pointers.
    unsafe {
        audio_core_set_sfx_volume(1.0);
        // 0.0002 s -> (uint32_t)(0.0002f * 44100) = 8 samples, 8 bytes kept.
        let t = audio_core_generate_test_tone(c"tone".as_ptr(), 1000.0, 0.0002);
        assert_eq!(t, 0);
        let v = audio_core_play_sfx(t, 1.0, 0.25, false); // step 4
        assert_ne!(v, 0);
        audio_core_mix(out.as_mut_ptr(), 8);
        let s1 = 0.3f32
            * c::c_sinf(
                (2.0 * core::f64::consts::PI * 1000.0 * f64::from(1.0f32 / 44100.0)) as f32,
            );
        // positions 0 and 4 -> indices 0 and 1, then position 8 ends it.
        assert_eq!(&out[..4], &[0.0, 0.0, s1, s1]);
        assert_eq!(&out[4..], &[0.0; 12]);
    }
}
