use super::*;
use core::ffi::{CStr, c_char, c_int, c_void};
use core::mem::{align_of, offset_of, size_of};
use std::sync::Mutex;
use std::sync::atomic::AtomicUsize;

unsafe extern "C" {
    fn free(ptr: *mut c_void);
}

/// Calls to the stub below.
static FREES: AtomicUsize = AtomicUsize::new(0);
/// Serialises the tests that use the global LCG or count frees.
static LOCK: Mutex<()> = Mutex::new(());

/// Test stand-in for the engine's `unified_memory_free`: counts and frees.
#[unsafe(no_mangle)]
extern "C" fn unified_memory_free(
    ptr: *mut c_void,
    _file: *const c_char,
    _line: c_int,
    function: *const c_char,
) {
    // SAFETY: the port passes a C string literal.
    let f = unsafe { CStr::from_ptr(function) };
    assert_eq!(f.to_bytes(), b"weather_manager_shutdown");
    FREES.fetch_add(1, Ordering::SeqCst);
    // SAFETY: the pointer came from calloc (or is NULL).
    unsafe { free(ptr) };
}

fn new_manager() -> Box<WeatherManager> {
    // SAFETY: zero bytes are a valid manager; init overwrites everything.
    let mut m: Box<WeatherManager> = Box::new(unsafe { core::mem::zeroed() });
    // SAFETY: a valid manager.
    unsafe { weather_manager_init(&mut *m) };
    m
}

fn cstr(bytes: &[c_char]) -> String {
    bytes
        .iter()
        .take_while(|&&c| c != 0)
        .map(|&c| c as u8 as char)
        .collect()
}

#[test]
fn layout_matches_the_c_structs() {
    // Values from the C header compiled by GCC (x86-64 and AArch64 agree).
    assert_eq!(size_of::<WeatherParameters>(), 304);
    assert_eq!(offset_of!(WeatherParameters, has_precipitation), 76);
    assert_eq!(
        offset_of!(WeatherParameters, precipitation_affects_water),
        96
    );
    assert_eq!(offset_of!(WeatherParameters, ambient_sound), 160);
    assert_eq!(offset_of!(WeatherParameters, fire_extinguish_rate), 300);
    assert_eq!(size_of::<WeatherZone>(), 132);
    assert_eq!(offset_of!(WeatherZone, override_global), 68);
    assert_eq!(offset_of!(WeatherZone, probability_modifiers), 72);
    assert_eq!(size_of::<WeatherTransition>(), 324);
    assert_eq!(offset_of!(WeatherTransition, current_params), 20);
    assert_eq!(size_of::<TimeOfDaySettings>(), 140);
    assert_eq!(size_of::<TimeOfDayPreset>(), 176);
    assert_eq!(size_of::<TimeOfDaySystem>(), 216);
    assert_eq!(offset_of!(TimeOfDaySystem, presets), 16);
    assert_eq!(offset_of!(TimeOfDaySystem, current_settings), 28);
    assert_eq!(offset_of!(TimeOfDaySystem, on_sunrise), 184);
    assert_eq!(size_of::<VolumetricCloudSettings>(), 76);
    assert_eq!(offset_of!(VolumetricCloudSettings, ray_march_steps), 68);
    assert_eq!(size_of::<PrecipitationSystem>(), 76);
    assert_eq!(offset_of!(PrecipitationSystem, spawn_splashes), 60);
    assert_eq!(offset_of!(PrecipitationSystem, splash_size), 72);
    assert_eq!(size_of::<LightningBolt>(), 432);
    assert_eq!(offset_of!(LightningBolt, segment_count), 408);
    assert_eq!(offset_of!(LightningBolt, has_flash), 424);
    assert_eq!(size_of::<LightningSystem>(), 48);
    assert_eq!(offset_of!(LightningSystem, trigger_thunder), 40);
    assert_eq!(size_of::<WeatherManager>(), 5400);
    assert_eq!(align_of::<WeatherManager>(), 8);
    assert_eq!(offset_of!(WeatherManager, current_weather), 4560);
    assert_eq!(offset_of!(WeatherManager, transition), 4564);
    assert_eq!(offset_of!(WeatherManager, time_of_day), 4888);
    assert_eq!(offset_of!(WeatherManager, clouds), 5104);
    assert_eq!(offset_of!(WeatherManager, precipitation), 5180);
    assert_eq!(offset_of!(WeatherManager, lightning), 5256);
    assert_eq!(offset_of!(WeatherManager, zones), 5304);
    assert_eq!(offset_of!(WeatherManager, auto_weather_enabled), 5316);
    assert_eq!(offset_of!(WeatherManager, weather_probabilities), 5328);
    assert_eq!(offset_of!(WeatherManager, current_season), 5392);
}

#[test]
fn init_sets_presets_and_shutdown_frees_through_unified_free() {
    let _g = LOCK.lock().unwrap();
    let mut m = new_manager();
    assert_eq!(cstr(&m.weather_presets[7].name), "Weather7");
    assert_eq!(cstr(&m.weather_presets[7].ambient_sound), "thunder");
    assert_eq!(cstr(&m.weather_presets[0].ambient_sound), "clear");
    assert!(m.weather_presets[9].has_precipitation);
    assert_eq!(m.clouds.altitude_min, 1000.0);
    assert_eq!(m.clouds.altitude_max, 1400.0);
    assert_eq!(m.clouds.ray_march_steps, 64);
    assert!(!m.precipitation.active);
    assert_eq!(m.precipitation.fall_speed, 15.0);
    assert!(!m.lightning.bolts.is_null());
    assert_eq!(m.lightning.max_bolts, 8);
    assert_eq!(m.weather_probabilities, [1.0; 15]);
    assert_eq!(m.next_weather_change, 600.0);

    let before = FREES.load(Ordering::SeqCst);
    // SAFETY: an initialised manager.
    unsafe { weather_manager_shutdown(&mut *m) };
    assert_eq!(FREES.load(Ordering::SeqCst), before + 1);
    assert!(m.lightning.bolts.is_null());
    assert_eq!(m.lightning.max_bolts, 0);
    // A second shutdown still frees (NULL) bolts, as in C.
    // SAFETY: as above.
    unsafe { weather_manager_shutdown(&mut *m) };
    assert_eq!(FREES.load(Ordering::SeqCst), before + 2);
}

#[test]
fn transition_blends_and_finishes() {
    let _g = LOCK.lock().unwrap();
    let mut m = new_manager();
    m.auto_weather_enabled = false;
    // SAFETY: an initialised manager.
    unsafe {
        weather_manager_transition_to(&mut *m, WEATHER_FOG, 2.0);
        weather_manager_update(&mut *m, 1.0);
    }
    assert!(m.transition.is_active);
    assert_eq!(m.transition.progress, 0.5);
    // t = 0.5 picks the target's discrete fields.
    assert_eq!(m.transition.current_params.r#type, WEATHER_FOG);
    assert_eq!(cstr(&m.transition.current_params.ambient_sound), "fog");
    assert_eq!(m.transition.current_params.fog_density, 0.06);
    assert_eq!(m.current_weather, WEATHER_CLEAR);
    // SAFETY: as above.
    unsafe { weather_manager_update(&mut *m, 5.0) };
    assert!(!m.transition.is_active);
    assert_eq!(m.current_weather, WEATHER_FOG);
    assert_eq!(m.transition.current_params.fog_density, 0.12);
    // SAFETY: as above.
    unsafe { weather_manager_shutdown(&mut *m) };
}

#[test]
fn thunderstorm_strikes_and_bolts_expire() {
    let _g = LOCK.lock().unwrap();
    let mut m = new_manager();
    m.auto_weather_enabled = false;
    // SAFETY: an initialised manager.
    unsafe {
        weather_manager_set_weather(&mut *m, WEATHER_THUNDERSTORM);
        m.lightning.next_strike_time = 0.1;
        weather_manager_update(&mut *m, 0.2);
    }
    assert_eq!(m.lightning.bolt_count, 1);
    assert!(m.lightning.next_strike_time >= 4.0 && m.lightning.next_strike_time <= 12.0);
    // SAFETY: one live bolt.
    let bolt = unsafe { *m.lightning.bolts };
    assert_eq!(bolt.segment_count, 17);
    assert_eq!(bolt.segments[16], bolt.end);
    assert_eq!(bolt.start[1], 1400.0);
    assert!(m.precipitation.active);
    // 10000 emitted, then 5% decays.
    assert_eq!(m.precipitation.active_particles, 9500);
    // SAFETY: as above.
    unsafe { weather_manager_update(&mut *m, 0.5) };
    assert_eq!(m.lightning.bolt_count, 0);
    // SAFETY: as above.
    unsafe { weather_manager_shutdown(&mut *m) };
}

#[test]
fn random_weather_follows_the_weights() {
    let _g = LOCK.lock().unwrap();
    let mut m = new_manager();
    m.weather_probabilities = [0.0; 15];
    m.weather_probabilities[11] = 2.0;
    m.weather_probabilities[3] = -5.0;
    for _ in 0..20 {
        // SAFETY: an initialised manager.
        assert_eq!(unsafe { weather_manager_random_weather(&mut *m) }, 11);
    }
    m.weather_probabilities = [0.0; 15];
    for _ in 0..20 {
        // SAFETY: as above.
        let t = unsafe { weather_manager_random_weather(&mut *m) };
        assert!((0..15).contains(&t));
    }
    // SAFETY: NULL is accepted.
    assert_eq!(
        unsafe { weather_manager_random_weather(ptr::null_mut()) },
        WEATHER_CLEAR
    );
    // SAFETY: as above.
    unsafe { weather_manager_shutdown(&mut *m) };
}

#[test]
fn zones_override_and_blend() {
    let _g = LOCK.lock().unwrap();
    let mut m = new_manager();
    // SAFETY: zero bytes are a valid zone.
    let mut zones: [WeatherZone; 2] = unsafe { core::mem::zeroed() };
    zones[0].bounds_min = [0.0, 0.0, 0.0];
    zones[0].bounds_max = [10.0, 10.0, 10.0];
    zones[0].blend_distance = 4.0;
    zones[0].forced_weather = WEATHER_SANDSTORM;
    zones[1] = zones[0];
    zones[1].bounds_min = [20.0, 0.0, 0.0];
    zones[1].bounds_max = [30.0, 10.0, 10.0];
    zones[1].override_global = true;
    m.zones = zones.as_mut_ptr();
    m.zone_count = 2;
    // SAFETY: zero bytes are valid parameters.
    let mut out: WeatherParameters = unsafe { core::mem::zeroed() };
    // SAFETY: valid pointers.
    unsafe {
        assert!(weather_manager_get_at_position(
            &*m,
            [25.0f32, 1.0, 5.0].as_ptr(),
            &mut out
        ));
        assert_eq!(out.r#type, WEATHER_SANDSTORM);
        assert_eq!(out.fog_density, 0.15);
        // Edge distance 1 of 4: blend 0.75 toward the sandstorm.
        assert!(weather_manager_get_at_position(
            &*m,
            [5.0f32, 1.0, 5.0].as_ptr(),
            &mut out
        ));
        assert_eq!(out.r#type, WEATHER_SANDSTORM);
        assert_eq!(out.wind_speed, 2.0 + (18.0 - 2.0) * 0.75);
        assert!(weather_manager_get_at_position(
            &*m,
            [50.0f32, 1.0, 5.0].as_ptr(),
            &mut out
        ));
        assert_eq!(out.r#type, WEATHER_CLEAR);
        assert!(!weather_manager_get_at_position(&*m, ptr::null(), &mut out));
    }
    m.zones = ptr::null_mut();
    m.zone_count = 0;
    // SAFETY: an initialised manager.
    unsafe { weather_manager_shutdown(&mut *m) };
}

#[test]
fn precipitation_steps() {
    // SAFETY: zero bytes are a valid system.
    let mut s: PrecipitationSystem = unsafe { core::mem::zeroed() };
    // SAFETY: a valid system.
    unsafe {
        precipitation_init(&mut s, WEATHER_HAIL);
        assert!(s.active && s.spawn_splashes);
        assert_eq!(s.fall_speed, 20.0);
        s.intensity = 0.5;
        precipitation_update(&mut s, 1.0);
        // 5000 emitted, then a quarter decays.
        assert_eq!(s.active_particles, 3750);
        assert_eq!(s.opacity, 0.5);
        assert_eq!(s.splash_rate, 0.001f32 * 18.0);
        precipitation_collision(&mut s, 1.0);
        assert_eq!(s.active_particles, 3750 - 187);
        assert_eq!(
            precipitation_accumulation(1.0, &s, 2.0),
            1.0 + 0.5 * 2.0 * 1.2
        );
        s.intensity = f32::NAN;
        precipitation_update(&mut s, 0.0);
        // NaN intensity: target 0, half the surplus goes.
        assert_eq!(s.active_particles, (3750 - 187) - (3750 - 187) / 2);
        precipitation_init(&mut s, WEATHER_FOG);
        assert!(!s.active && !s.spawn_splashes);
        precipitation_update(ptr::null_mut(), 1.0);
    }
}

#[test]
fn clouds_and_lightning_helpers() {
    // SAFETY: zero bytes are valid settings.
    let mut cs: VolumetricCloudSettings = unsafe { core::mem::zeroed() };
    cs.coverage = 0.6;
    cs.density = 0.8;
    cs.detail_scale = 1.0;
    cs.cloud_type = 0.5;
    cs.wind_speed = 3.0;
    cs.wind_direction = [-1.0, 0.5];
    cs.ambient_occlusion = 0.2;
    let mut map = [0.0f32; 12];
    let mut rgba = [0.0f32; 48];
    // SAFETY: buffers of the right sizes.
    unsafe {
        cloud_weather_map(&cs, 7.0, map.as_mut_ptr(), 4, 3);
        cloud_render(&cs, map.as_ptr(), 4, 3, rgba.as_mut_ptr());
    }
    assert!(map.iter().all(|&v| (0.0..=1.0).contains(&v)));
    let old = map;
    let prev = [1.0f32; 12];
    // SAFETY: buffers of the right sizes.
    unsafe { cloud_temporal_reprojection(prev.as_ptr(), map.as_mut_ptr(), 4, 3, 2.0) };
    for (m, o) in map.iter().zip(old.iter()) {
        assert_eq!(*m, o + (1.0 - o) * 1.0);
    }
    assert!(rgba.chunks(4).all(|p| p[0] == p[1] && p[1] == p[2]));

    assert_eq!(lightning_thunder_delay(686.0), 2.0);
    assert_eq!(lightning_thunder_delay(-1.0), 0.0);
    assert_eq!(lightning_damage(0.05, 10.0), 10.0);
    assert_eq!(lightning_damage(10.0, 10.0), 5.0);
    assert_eq!(lightning_damage(10.0, -1.0), 0.0);

    // SAFETY: zero bytes are a valid bolt.
    let mut b: LightningBolt = unsafe { core::mem::zeroed() };
    b.segment_count = 2;
    b.segments[1] = [0.0, 10.0, 0.0];
    // SAFETY: a valid bolt.
    unsafe {
        lightning_subdivide(&mut b, 1.0);
        assert_eq!(b.segment_count, 17);
        lightning_flash(&mut b, 0.3, 2.0);
    }
    assert_eq!(b.lifetime, 2.0);
    assert!(b.has_flash);
}

#[test]
fn float_to_u32_follows_the_compiled_c() {
    assert_eq!(f32_to_u32(3.9), 3);
    assert_eq!(f32_to_u32(f32::NAN), 0);
    assert_eq!(
        f32_to_u32(4_294_967_296.0),
        if cfg!(target_arch = "x86_64") {
            0
        } else {
            u32::MAX
        }
    );
    assert_eq!(
        f32_to_u32(-2.5),
        if cfg!(target_arch = "x86_64") {
            u32::MAX - 1
        } else {
            0
        }
    );
}
