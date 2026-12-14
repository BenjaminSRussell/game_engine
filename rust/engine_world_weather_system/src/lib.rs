//! The weather manager, cloud maps, precipitation and lightning from
//! `src/engine/scene/world_building/weather/weather_system.c`, ported to Rust.
//! Every export keeps its C name and ABI
//! (`src/engine/scene/world_building/weather/weather_system.h`).
//!
//! The port keeps the C operation order and `f32` arithmetic, the file's
//! private LCG state (`weather_rng_state`, shared by
//! `weather_manager_random_weather` and the thunderstorm strikes), and its
//! quirks:
//! - `weather_manager_init` allocates the bolts with `calloc`, while
//!   `weather_manager_shutdown` releases them (and `zones`) with
//!   `UNIFIED_FREE`, i.e. `unified_memory_free`;
//! - `lightning_subdivide` always starts from the same seed, so every bolt
//!   with the same end points gets the same shape;
//! - `cloud_weather_map` only uses `wind_direction`, `wind_speed`,
//!   `coverage`, `detail_scale`, `density` and `cloud_type`;
//! - `lightning_render` does nothing; `precipitation_collision` and
//!   `precipitation_accumulation` are never called by the manager;
//! - the manager copies `wind_direction[2]` (not `[1]`) into the clouds'
//!   second wind component;
//! - weather types index `weather_presets` without a range check, as in C.
//!
//! Float to `uint32_t` conversions of out-of-range values (negative wind
//! offsets in `cloud_weather_map`, NaN intensities) are undefined in C. The
//! port reproduces what GCC and Clang emit (see [`f32_to_u32`]): on x86-64
//! the value goes through a signed 64-bit conversion and keeps the low 32
//! bits (so negatives wrap, NaN and values from 2^63 up give 0); elsewhere
//! (AArch64) it saturates, NaN giving 0.
//!
//! Deliberate difference from C: none in defined behaviour. Like C, NULL
//! `start` / `end` / `position` vectors inside non-NULL structs, out-of-range
//! weather types and `segment_count` values past 32 are undefined.

#![allow(
    clippy::missing_safety_doc,
    reason = "every export mirrors a C function; the C header is the contract"
)]

mod c;
#[cfg(test)]
mod tests;

use core::ffi::{c_char, c_int, c_void};
use core::ptr;
use core::sync::atomic::{AtomicU32, Ordering};

/// C `WeatherType` (an `int`-sized enum).
pub type WeatherType = c_int;

/// `WEATHER_CLEAR`.
pub const WEATHER_CLEAR: WeatherType = 0;
/// `WEATHER_PARTLY_CLOUDY`.
pub const WEATHER_PARTLY_CLOUDY: WeatherType = 1;
/// `WEATHER_CLOUDY`.
pub const WEATHER_CLOUDY: WeatherType = 2;
/// `WEATHER_OVERCAST`.
pub const WEATHER_OVERCAST: WeatherType = 3;
/// `WEATHER_LIGHT_RAIN`.
pub const WEATHER_LIGHT_RAIN: WeatherType = 4;
/// `WEATHER_RAIN`.
pub const WEATHER_RAIN: WeatherType = 5;
/// `WEATHER_HEAVY_RAIN`.
pub const WEATHER_HEAVY_RAIN: WeatherType = 6;
/// `WEATHER_THUNDERSTORM`.
pub const WEATHER_THUNDERSTORM: WeatherType = 7;
/// `WEATHER_LIGHT_SNOW`.
pub const WEATHER_LIGHT_SNOW: WeatherType = 8;
/// `WEATHER_SNOW`.
pub const WEATHER_SNOW: WeatherType = 9;
/// `WEATHER_BLIZZARD`.
pub const WEATHER_BLIZZARD: WeatherType = 10;
/// `WEATHER_FOG`.
pub const WEATHER_FOG: WeatherType = 11;
/// `WEATHER_SANDSTORM`.
pub const WEATHER_SANDSTORM: WeatherType = 12;
/// `WEATHER_HAIL`.
pub const WEATHER_HAIL: WeatherType = 13;
/// `WEATHER_SLEET`.
pub const WEATHER_SLEET: WeatherType = 14;

/// `WEATHER_TYPE_COUNT`.
const WEATHER_TYPE_COUNT: u32 = 15;
/// `CLOUD_RGBA_STRIDE`.
const CLOUD_RGBA_STRIDE: u32 = 4;

/// C `WeatherParameters`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct WeatherParameters {
    /// Weather type.
    pub r#type: WeatherType,
    /// Display name.
    pub name: [c_char; 32],
    /// Sky colour.
    pub sky_color: [f32; 3],
    /// Horizon colour.
    pub horizon_color: [f32; 3],
    /// Cloud coverage.
    pub cloud_coverage: f32,
    /// Cloud speed.
    pub cloud_speed: f32,
    /// Cloud height.
    pub cloud_height: f32,
    /// Cloud texture handle.
    pub cloud_texture: u32,
    /// Whether it rains or snows.
    pub has_precipitation: bool,
    /// Precipitation intensity.
    pub precipitation_intensity: f32,
    /// Precipitation texture handle.
    pub precipitation_texture: u32,
    /// Precipitation particle size.
    pub precipitation_size: f32,
    /// Precipitation speed.
    pub precipitation_speed: f32,
    /// Whether precipitation affects water.
    pub precipitation_affects_water: bool,
    /// Fog density.
    pub fog_density: f32,
    /// Fog height falloff.
    pub fog_height_falloff: f32,
    /// Fog colour.
    pub fog_color: [f32; 3],
    /// Fog start distance.
    pub fog_start_distance: f32,
    /// Fog end distance.
    pub fog_end_distance: f32,
    /// Sun intensity multiplier.
    pub sun_intensity_multiplier: f32,
    /// Ambient intensity multiplier.
    pub ambient_intensity_multiplier: f32,
    /// Shadow intensity multiplier.
    pub shadow_intensity_multiplier: f32,
    /// Wind speed.
    pub wind_speed: f32,
    /// Wind direction.
    pub wind_direction: [f32; 3],
    /// Wind gustiness.
    pub wind_gustiness: f32,
    /// Ambient sound name.
    pub ambient_sound: [c_char; 128],
    /// Ambient volume.
    pub ambient_volume: f32,
    /// Visibility range.
    pub visibility_range: f32,
    /// Movement speed modifier.
    pub movement_speed_modifier: f32,
    /// Fire extinguish rate.
    pub fire_extinguish_rate: f32,
}

/// C `WeatherZone`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct WeatherZone {
    /// Zone id.
    pub id: u32,
    /// Zone name.
    pub name: [c_char; 32],
    /// Lower corner.
    pub bounds_min: [f32; 3],
    /// Upper corner.
    pub bounds_max: [f32; 3],
    /// Blend distance from the edge.
    pub blend_distance: f32,
    /// Weather inside the zone.
    pub forced_weather: WeatherType,
    /// Use the zone weather without blending.
    pub override_global: bool,
    /// Per weather type (unused by this file).
    pub probability_modifiers: [f32; 15],
}

/// C `WeatherTransition`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct WeatherTransition {
    /// Weather at the start.
    pub from_weather: WeatherType,
    /// Weather at the end.
    pub to_weather: WeatherType,
    /// Duration in seconds.
    pub duration: f32,
    /// Progress in [0, 1].
    pub progress: f32,
    /// Whether a transition runs.
    pub is_active: bool,
    /// Blended parameters.
    pub current_params: WeatherParameters,
}

/// C `TimeOfDaySettings` (not used by this file; part of `WeatherManager`).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct TimeOfDaySettings {
    /// Sun azimuth.
    pub sun_azimuth: f32,
    /// Sun elevation.
    pub sun_elevation: f32,
    /// Sun colour.
    pub sun_color: [f32; 3],
    /// Sun intensity.
    pub sun_intensity: f32,
    /// Sun disk size.
    pub sun_disk_size: f32,
    /// Moon azimuth.
    pub moon_azimuth: f32,
    /// Moon elevation.
    pub moon_elevation: f32,
    /// Moon colour.
    pub moon_color: [f32; 3],
    /// Moon intensity.
    pub moon_intensity: f32,
    /// Moon phase.
    pub moon_phase: f32,
    /// Zenith colour.
    pub zenith_color: [f32; 3],
    /// Horizon colour.
    pub horizon_color: [f32; 3],
    /// Ground colour.
    pub ground_color: [f32; 3],
    /// Star intensity.
    pub star_intensity: f32,
    /// Atmosphere thickness.
    pub atmosphere_thickness: f32,
    /// Ambient colour.
    pub ambient_color: [f32; 3],
    /// Ambient intensity.
    pub ambient_intensity: f32,
    /// Fog colour.
    pub fog_color: [f32; 3],
    /// Shadow colour.
    pub shadow_color: [f32; 3],
}

/// C `TimeOfDayPreset`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct TimeOfDayPreset {
    /// Preset name.
    pub name: [c_char; 32],
    /// Hour (0-24).
    pub time: f32,
    /// Settings.
    pub settings: TimeOfDaySettings,
}

/// C `TimeOfDaySystem` (not used by this file; part of `WeatherManager`).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct TimeOfDaySystem {
    /// Hour (0-24).
    pub current_time: f32,
    /// Time scale.
    pub time_scale: f32,
    /// Paused flag.
    pub is_paused: bool,
    /// Presets.
    pub presets: *mut TimeOfDayPreset,
    /// Preset count.
    pub preset_count: u32,
    /// Current settings.
    pub current_settings: TimeOfDaySettings,
    /// Day.
    pub day: u32,
    /// Month.
    pub month: u32,
    /// Year.
    pub year: u32,
    /// Day length in hours.
    pub day_length_hours: f32,
    /// Sunrise callback.
    pub on_sunrise: Option<unsafe extern "C" fn()>,
    /// Sunset callback.
    pub on_sunset: Option<unsafe extern "C" fn()>,
    /// Midnight callback.
    pub on_midnight: Option<unsafe extern "C" fn()>,
    /// Noon callback.
    pub on_noon: Option<unsafe extern "C" fn()>,
}

/// C `VolumetricCloudSettings`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct VolumetricCloudSettings {
    /// Enabled flag.
    pub enabled: bool,
    /// Coverage.
    pub coverage: f32,
    /// 0 = stratus, 0.5 = cumulus, 1 = cumulonimbus.
    pub cloud_type: f32,
    /// Density.
    pub density: f32,
    /// Lowest altitude.
    pub altitude_min: f32,
    /// Highest altitude.
    pub altitude_max: f32,
    /// Detail scale.
    pub detail_scale: f32,
    /// Weather scale.
    pub weather_scale: f32,
    /// Wind speed.
    pub wind_speed: f32,
    /// Wind direction.
    pub wind_direction: [f32; 2],
    /// Light absorption.
    pub light_absorption: f32,
    /// Ambient occlusion.
    pub ambient_occlusion: f32,
    /// Shadow strength.
    pub shadow_strength: f32,
    /// Shape noise texture.
    pub shape_noise: u32,
    /// Detail noise texture.
    pub detail_noise: u32,
    /// Weather map texture.
    pub weather_map: u32,
    /// Ray march steps.
    pub ray_march_steps: i32,
    /// Light march steps.
    pub light_march_steps: i32,
}

/// C `PrecipitationSystem`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PrecipitationSystem {
    /// Active flag.
    pub active: bool,
    /// Weather type.
    pub r#type: WeatherType,
    /// Intensity.
    pub intensity: f32,
    /// Amount.
    pub precipitation_amount: f32,
    /// Rate.
    pub precipitation_rate: f32,
    /// GPU particle buffer.
    pub particle_buffer: u32,
    /// Particle capacity.
    pub max_particles: u32,
    /// Live particles.
    pub active_particles: u32,
    /// Particle texture.
    pub particle_texture: u32,
    /// Particle size.
    pub particle_size: f32,
    /// Streak length.
    pub streak_length: f32,
    /// Opacity.
    pub opacity: f32,
    /// Fall speed.
    pub fall_speed: f32,
    /// Wind influence.
    pub wind_influence: f32,
    /// Collision offset.
    pub collision_offset: f32,
    /// Whether splashes spawn.
    pub spawn_splashes: bool,
    /// Splash texture.
    pub splash_texture: u32,
    /// Splash rate.
    pub splash_rate: f32,
    /// Splash size.
    pub splash_size: f32,
}

/// C `LightningBolt`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct LightningBolt {
    /// Start point.
    pub start: [f32; 3],
    /// End point.
    pub end: [f32; 3],
    /// Polyline points.
    pub segments: [[f32; 3]; 32],
    /// Points used.
    pub segment_count: u32,
    /// Intensity.
    pub intensity: f32,
    /// Lifetime in seconds.
    pub lifetime: f32,
    /// Age in seconds.
    pub age: f32,
    /// Flash flag.
    pub has_flash: bool,
    /// Flash intensity.
    pub flash_intensity: f32,
}

/// C `LightningSystem`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct LightningSystem {
    /// Bolt array.
    pub bolts: *mut LightningBolt,
    /// Live bolts.
    pub bolt_count: u32,
    /// Bolt capacity.
    pub max_bolts: u32,
    /// Strike frequency (unused).
    pub strike_frequency: f32,
    /// Seconds to the next strike.
    pub next_strike_time: f32,
    /// Shortest interval.
    pub strike_interval_min: f32,
    /// Longest interval.
    pub strike_interval_max: f32,
    /// Bolt lifetime.
    pub bolt_lifetime: f32,
    /// Flash duration.
    pub flash_duration: f32,
    /// Thunder flag.
    pub trigger_thunder: bool,
}

/// C `WeatherManager`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct WeatherManager {
    /// One preset per weather type.
    pub weather_presets: [WeatherParameters; 15],
    /// Current weather.
    pub current_weather: WeatherType,
    /// Transition state.
    pub transition: WeatherTransition,
    /// Time of day (unused by this file).
    pub time_of_day: TimeOfDaySystem,
    /// Clouds.
    pub clouds: VolumetricCloudSettings,
    /// Precipitation.
    pub precipitation: PrecipitationSystem,
    /// Lightning.
    pub lightning: LightningSystem,
    /// Zone array.
    pub zones: *mut WeatherZone,
    /// Zone count.
    pub zone_count: u32,
    /// Random weather flag.
    pub auto_weather_enabled: bool,
    /// Seconds between random changes.
    pub weather_change_interval: f32,
    /// Seconds to the next change.
    pub next_weather_change: f32,
    /// Random weights per type.
    pub weather_probabilities: [f32; 15],
    /// Seasonal flag (unused).
    pub seasonal_weather: bool,
    /// Season (unused).
    pub current_season: u32,
}

/// `static uint32_t weather_rng_state = 0x6a09e667u;`
static WEATHER_RNG_STATE: AtomicU32 = AtomicU32::new(0x6a09_e667);

/// `lcg_next(&weather_rng_state)`.
fn global_lcg_next() -> u32 {
    let mut s = WEATHER_RNG_STATE.load(Ordering::Relaxed);
    let v = lcg_next(&mut s);
    WEATHER_RNG_STATE.store(s, Ordering::Relaxed);
    v
}

/// `lcg_float(&weather_rng_state)`.
fn global_lcg_float() -> f32 {
    let mut s = WEATHER_RNG_STATE.load(Ordering::Relaxed);
    let v = lcg_float(&mut s);
    WEATHER_RNG_STATE.store(s, Ordering::Relaxed);
    v
}

fn clamp01(value: f32) -> f32 {
    if value < 0.0 {
        return 0.0;
    }
    if value > 1.0 {
        return 1.0;
    }
    value
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn lcg_next(state: &mut u32) -> u32 {
    *state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
    *state
}

fn lcg_float(state: &mut u32) -> f32 {
    (lcg_next(state) & 0x00ff_ffff) as f32 / 0x0100_0000u32 as f32
}

fn hash2d(x: u32, y: u32, seed: u32) -> f32 {
    let mut h = x
        .wrapping_mul(374_761_393)
        .wrapping_add(y.wrapping_mul(668_265_263))
        .wrapping_add(seed.wrapping_mul(2_654_435_761));
    h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
    h ^= h >> 16;
    (h & 0x00ff_ffff) as f32 / 0x0100_0000u32 as f32
}

/// C's `(uint32_t)value` as GCC and Clang compile it (see the crate docs).
#[cfg(target_arch = "x86_64")]
pub(crate) fn f32_to_u32(value: f32) -> u32 {
    // cvttss2si to a 64-bit register, then the low 32 bits. Out of the i64
    // range (and NaN) it yields 0x8000_0000_0000_0000, whose low bits are 0.
    if value.is_nan() || value >= 9_223_372_036_854_775_808.0 {
        return 0;
    }
    value as i64 as u32
}

/// C's `(uint32_t)value` as GCC and Clang compile it (see the crate docs).
#[cfg(not(target_arch = "x86_64"))]
pub(crate) fn f32_to_u32(value: f32) -> u32 {
    // fcvtzu: saturating, NaN gives 0 (the same as Rust's `as`).
    value as u32
}

fn weather_type_has_precipitation(t: WeatherType) -> bool {
    matches!(
        t,
        WEATHER_LIGHT_RAIN
            | WEATHER_RAIN
            | WEATHER_HEAVY_RAIN
            | WEATHER_THUNDERSTORM
            | WEATHER_LIGHT_SNOW
            | WEATHER_SNOW
            | WEATHER_BLIZZARD
            | WEATHER_HAIL
            | WEATHER_SLEET
    )
}

fn weather_type_fall_speed(t: WeatherType) -> f32 {
    match t {
        WEATHER_LIGHT_SNOW | WEATHER_SNOW | WEATHER_BLIZZARD => 3.0,
        WEATHER_HAIL => 20.0,
        _ => 15.0,
    }
}

/// `snprintf(dst, N, "%s", src)`: copies up to `N - 1` bytes of the C string
/// `src` plus a NUL, leaving the rest of `dst` alone.
fn copy_c_string<const N: usize>(dst: &mut [c_char; N], src: &[u8]) {
    let mut n = 0;
    while n + 1 < N && n < src.len() && src[n] != 0 {
        dst[n] = src[n] as c_char;
        n += 1;
    }
    dst[n] = 0;
}

/// The bytes of a C char array up to (not including) its first NUL.
fn c_bytes<const N: usize>(src: &[c_char; N]) -> [u8; N] {
    let mut out = [0u8; N];
    for (o, &c) in out.iter_mut().zip(src.iter()) {
        *o = c as u8;
    }
    out
}

/// `weather_params_set_defaults`. `params` must point to writable memory.
unsafe fn weather_params_set_defaults(params: *mut WeatherParameters, t: WeatherType) {
    if params.is_null() {
        return;
    }
    // SAFETY: the caller passes a valid pointer; zero bytes are a valid
    // WeatherParameters (memset in C).
    unsafe { ptr::write_bytes(params, 0, 1) };
    // SAFETY: as above.
    let p = unsafe { &mut *params };
    p.r#type = t;
    let name = format!("Weather{}", t as u32);
    copy_c_string(&mut p.name, name.as_bytes());

    p.sky_color = [0.52, 0.73, 1.0];
    p.horizon_color = [0.8, 0.9, 1.0];
    p.cloud_coverage = 0.2;
    p.cloud_speed = 0.2;
    p.cloud_height = 1200.0;
    p.cloud_texture = 0;

    p.has_precipitation = false;
    p.precipitation_intensity = 0.0;
    p.precipitation_texture = 0;
    p.precipitation_size = 0.02;
    p.precipitation_speed = 12.0;
    p.precipitation_affects_water = true;

    p.fog_density = 0.0;
    p.fog_height_falloff = 0.1;
    p.fog_color = [0.9, 0.9, 0.95];
    p.fog_start_distance = 100.0;
    p.fog_end_distance = 1200.0;

    p.sun_intensity_multiplier = 1.0;
    p.ambient_intensity_multiplier = 1.0;
    p.shadow_intensity_multiplier = 1.0;

    p.wind_speed = 2.0;
    p.wind_direction = [1.0, 0.0, 0.0];
    p.wind_gustiness = 0.1;

    copy_c_string(&mut p.ambient_sound, b"clear");
    p.ambient_volume = 0.5;

    p.visibility_range = 1000.0;
    p.movement_speed_modifier = 1.0;
    p.fire_extinguish_rate = 0.0;

    match t {
        WEATHER_PARTLY_CLOUDY => {
            copy_c_string(&mut p.ambient_sound, b"wind_light");
            p.cloud_coverage = 0.4;
            p.cloud_speed = 0.3;
        }
        WEATHER_CLOUDY => {
            copy_c_string(&mut p.ambient_sound, b"wind_medium");
            p.cloud_coverage = 0.7;
            p.sun_intensity_multiplier = 0.9;
        }
        WEATHER_OVERCAST => {
            copy_c_string(&mut p.ambient_sound, b"wind_heavy");
            p.cloud_coverage = 0.9;
            p.sun_intensity_multiplier = 0.75;
            p.ambient_intensity_multiplier = 0.85;
        }
        WEATHER_LIGHT_RAIN => {
            copy_c_string(&mut p.ambient_sound, b"rain");
            p.has_precipitation = true;
            p.precipitation_intensity = 0.3;
            p.fog_density = 0.02;
            p.wind_speed = 4.0;
            p.visibility_range = 650.0;
        }
        WEATHER_RAIN => {
            copy_c_string(&mut p.ambient_sound, b"rain_medium");
            p.has_precipitation = true;
            p.precipitation_intensity = 0.6;
            p.fog_density = 0.04;
            p.wind_speed = 6.0;
            p.visibility_range = 450.0;
            p.sun_intensity_multiplier = 0.8;
        }
        WEATHER_HEAVY_RAIN => {
            copy_c_string(&mut p.ambient_sound, b"rain_heavy");
            p.has_precipitation = true;
            p.precipitation_intensity = 0.9;
            p.fog_density = 0.06;
            p.wind_speed = 8.0;
            p.visibility_range = 300.0;
            p.sun_intensity_multiplier = 0.7;
            p.fire_extinguish_rate = 1.0;
        }
        WEATHER_THUNDERSTORM => {
            copy_c_string(&mut p.ambient_sound, b"thunder");
            p.has_precipitation = true;
            p.precipitation_intensity = 1.0;
            p.fog_density = 0.08;
            p.wind_speed = 10.0;
            p.wind_gustiness = 0.7;
            p.visibility_range = 250.0;
            p.sun_intensity_multiplier = 0.6;
            p.fire_extinguish_rate = 1.2;
        }
        WEATHER_LIGHT_SNOW => {
            copy_c_string(&mut p.ambient_sound, b"snow");
            p.has_precipitation = true;
            p.precipitation_intensity = 0.3;
            p.precipitation_size = 0.04;
            p.precipitation_speed = 4.0;
            p.visibility_range = 700.0;
            p.movement_speed_modifier = 0.98;
        }
        WEATHER_SNOW => {
            copy_c_string(&mut p.ambient_sound, b"snow_medium");
            p.has_precipitation = true;
            p.precipitation_intensity = 0.6;
            p.precipitation_size = 0.04;
            p.precipitation_speed = 3.5;
            p.fog_density = 0.03;
            p.visibility_range = 500.0;
            p.movement_speed_modifier = 0.95;
        }
        WEATHER_BLIZZARD => {
            copy_c_string(&mut p.ambient_sound, b"blizzard");
            p.has_precipitation = true;
            p.precipitation_intensity = 0.9;
            p.precipitation_size = 0.05;
            p.precipitation_speed = 3.0;
            p.fog_density = 0.09;
            p.wind_speed = 15.0;
            p.wind_gustiness = 0.8;
            p.visibility_range = 150.0;
            p.movement_speed_modifier = 0.85;
        }
        WEATHER_FOG => {
            copy_c_string(&mut p.ambient_sound, b"fog");
            p.fog_density = 0.12;
            p.visibility_range = 200.0;
            p.sun_intensity_multiplier = 0.65;
            p.ambient_intensity_multiplier = 0.8;
        }
        WEATHER_SANDSTORM => {
            copy_c_string(&mut p.ambient_sound, b"sandstorm");
            p.fog_density = 0.15;
            p.wind_speed = 18.0;
            p.wind_gustiness = 0.9;
            p.visibility_range = 100.0;
            p.movement_speed_modifier = 0.9;
        }
        WEATHER_HAIL => {
            copy_c_string(&mut p.ambient_sound, b"hail");
            p.has_precipitation = true;
            p.precipitation_intensity = 0.7;
            p.precipitation_size = 0.03;
            p.precipitation_speed = 18.0;
            p.visibility_range = 350.0;
            p.movement_speed_modifier = 0.92;
        }
        WEATHER_SLEET => {
            copy_c_string(&mut p.ambient_sound, b"sleet");
            p.has_precipitation = true;
            p.precipitation_intensity = 0.5;
            p.precipitation_size = 0.025;
            p.precipitation_speed = 10.0;
            p.visibility_range = 500.0;
            p.movement_speed_modifier = 0.96;
        }
        _ => {}
    }
}

#[allow(
    clippy::needless_range_loop,
    reason = "one index walks four arrays, as in C"
)]
/// `weather_params_lerp_local`. `out` must not alias the inputs (it never
/// does in this file).
fn weather_params_lerp_local(
    out: &mut WeatherParameters,
    from: &WeatherParameters,
    to: &WeatherParameters,
    t: f32,
) {
    let t = clamp01(t);
    *out = *from;
    let first = t < 0.5;
    out.r#type = if first { from.r#type } else { to.r#type };
    copy_c_string(
        &mut out.name,
        &c_bytes(if first { &from.name } else { &to.name }),
    );

    for i in 0..3 {
        out.sky_color[i] = lerp(from.sky_color[i], to.sky_color[i], t);
        out.horizon_color[i] = lerp(from.horizon_color[i], to.horizon_color[i], t);
        out.fog_color[i] = lerp(from.fog_color[i], to.fog_color[i], t);
        out.wind_direction[i] = lerp(from.wind_direction[i], to.wind_direction[i], t);
    }

    out.cloud_coverage = lerp(from.cloud_coverage, to.cloud_coverage, t);
    out.cloud_speed = lerp(from.cloud_speed, to.cloud_speed, t);
    out.cloud_height = lerp(from.cloud_height, to.cloud_height, t);
    out.cloud_texture = if first {
        from.cloud_texture
    } else {
        to.cloud_texture
    };

    out.has_precipitation = if first {
        from.has_precipitation
    } else {
        to.has_precipitation
    };
    out.precipitation_intensity = lerp(from.precipitation_intensity, to.precipitation_intensity, t);
    out.precipitation_texture = if first {
        from.precipitation_texture
    } else {
        to.precipitation_texture
    };
    out.precipitation_size = lerp(from.precipitation_size, to.precipitation_size, t);
    out.precipitation_speed = lerp(from.precipitation_speed, to.precipitation_speed, t);
    out.precipitation_affects_water = if first {
        from.precipitation_affects_water
    } else {
        to.precipitation_affects_water
    };

    out.fog_density = lerp(from.fog_density, to.fog_density, t);
    out.fog_height_falloff = lerp(from.fog_height_falloff, to.fog_height_falloff, t);
    out.fog_start_distance = lerp(from.fog_start_distance, to.fog_start_distance, t);
    out.fog_end_distance = lerp(from.fog_end_distance, to.fog_end_distance, t);

    out.sun_intensity_multiplier = lerp(
        from.sun_intensity_multiplier,
        to.sun_intensity_multiplier,
        t,
    );
    out.ambient_intensity_multiplier = lerp(
        from.ambient_intensity_multiplier,
        to.ambient_intensity_multiplier,
        t,
    );
    out.shadow_intensity_multiplier = lerp(
        from.shadow_intensity_multiplier,
        to.shadow_intensity_multiplier,
        t,
    );

    out.wind_speed = lerp(from.wind_speed, to.wind_speed, t);
    out.wind_gustiness = lerp(from.wind_gustiness, to.wind_gustiness, t);

    copy_c_string(
        &mut out.ambient_sound,
        &c_bytes(if first {
            &from.ambient_sound
        } else {
            &to.ambient_sound
        }),
    );
    out.ambient_volume = lerp(from.ambient_volume, to.ambient_volume, t);

    out.visibility_range = lerp(from.visibility_range, to.visibility_range, t);
    out.movement_speed_modifier = lerp(from.movement_speed_modifier, to.movement_speed_modifier, t);
    out.fire_extinguish_rate = lerp(from.fire_extinguish_rate, to.fire_extinguish_rate, t);
}

/// `weather_presets[type]` without a range check, as in C.
///
/// # Safety
/// `t` must be a valid index (C has the same requirement).
unsafe fn preset(manager: &WeatherManager, t: WeatherType) -> WeatherParameters {
    // SAFETY: the caller keeps `t` in range, as C requires.
    unsafe { *manager.weather_presets.as_ptr().offset(t as isize) }
}

/// Mirrors `cloud_weather_map`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cloud_weather_map(
    settings: *const VolumetricCloudSettings,
    time: f32,
    out_map: *mut f32,
    width: u32,
    height: u32,
) {
    if settings.is_null() || out_map.is_null() || width == 0 || height == 0 {
        return;
    }
    // SAFETY: checked non-null; the caller passes a valid settings struct.
    let s = unsafe { &*settings };

    let coverage = clamp01(s.coverage);
    let wind_x = s.wind_direction[0] * s.wind_speed * time;
    let wind_y = s.wind_direction[1] * s.wind_speed * time;

    for y in 0..height {
        for x in 0..width {
            let nx = x as f32 / width as f32;
            let ny = y as f32 / height as f32;
            let sx = f32_to_u32(nx * 1024.0 + wind_x * 4.0);
            let sy = f32_to_u32(ny * 1024.0 + wind_y * 4.0);
            let base = hash2d(sx, sy, 0x9e37_79b9);
            let detail = hash2d(sx.wrapping_mul(2), sy.wrapping_mul(2), 0x85eb_ca6b);
            let shape = lerp(base, detail, clamp01(s.detail_scale * 0.5));
            let mut density = clamp01(shape * s.density + coverage - 0.25);
            density = lerp(density, density * density, s.cloud_type);
            let idx = y.wrapping_mul(width).wrapping_add(x);
            // SAFETY: the caller provides width * height floats.
            unsafe { *out_map.add(idx as usize) = density };
        }
    }
}

/// Mirrors `cloud_temporal_reprojection`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cloud_temporal_reprojection(
    previous_map: *const f32,
    current_map: *mut f32,
    width: u32,
    height: u32,
    blend_factor: f32,
) {
    if previous_map.is_null() || current_map.is_null() || width == 0 || height == 0 {
        return;
    }
    let t = clamp01(blend_factor);
    let count = width.wrapping_mul(height);
    for i in 0..count as usize {
        // SAFETY: the caller provides width * height floats in each map (they
        // may be the same map, so go through raw pointers).
        unsafe {
            let cur = current_map.add(i);
            *cur = lerp(*cur, *previous_map.add(i), t);
        }
    }
}

/// Mirrors `cloud_render`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cloud_render(
    settings: *const VolumetricCloudSettings,
    weather_map: *const f32,
    width: u32,
    height: u32,
    out_rgba: *mut f32,
) {
    if settings.is_null() || out_rgba.is_null() || width == 0 || height == 0 {
        return;
    }
    let count = width.wrapping_mul(height);
    for i in 0..count {
        // SAFETY: checked non-null; re-read every pass like C (out_rgba may
        // overlap the settings in theory, nothing else may write them).
        let s = unsafe { &*settings };
        let density = if weather_map.is_null() {
            clamp01(s.coverage)
        } else {
            // SAFETY: the caller provides width * height floats.
            unsafe { *weather_map.add(i as usize) }
        };
        let alpha = clamp01(density * s.density);
        let shade = 0.75 + 0.2 * density - 0.1 * s.ambient_occlusion;
        let base = i.wrapping_mul(CLOUD_RGBA_STRIDE) as usize;
        // SAFETY: the caller provides 4 * width * height floats.
        unsafe {
            *out_rgba.add(base) = shade;
            *out_rgba.add(base + 1) = shade;
            *out_rgba.add(base + 2) = shade;
            *out_rgba.add(base + 3) = alpha;
        }
    }
}

/// Mirrors `precipitation_init`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn precipitation_init(system: *mut PrecipitationSystem, t: WeatherType) {
    if system.is_null() {
        return;
    }
    // SAFETY: checked non-null; zero bytes are a valid PrecipitationSystem.
    unsafe { ptr::write_bytes(system, 0, 1) };
    // SAFETY: as above.
    let s = unsafe { &mut *system };
    s.r#type = t;
    s.max_particles = 10000;
    s.particle_size = 0.02;
    s.streak_length = 0.1;
    s.opacity = 0.0;
    s.fall_speed = weather_type_fall_speed(t);
    s.wind_influence = 0.5;
    s.collision_offset = 0.1;
    s.spawn_splashes = t == WEATHER_LIGHT_RAIN
        || t == WEATHER_RAIN
        || t == WEATHER_HEAVY_RAIN
        || t == WEATHER_THUNDERSTORM
        || t == WEATHER_HAIL
        || t == WEATHER_SLEET;
    s.active = weather_type_has_precipitation(t);
    s.intensity = 0.0;
}

/// Mirrors `precipitation_update`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn precipitation_update(system: *mut PrecipitationSystem, delta_time: f32) {
    if system.is_null() {
        return;
    }
    // SAFETY: checked non-null.
    unsafe {
        if !(*system).active {
            (*system).active_particles = 0;
            (*system).opacity = 0.0;
            return;
        }
        let intensity = clamp01((*system).intensity);
        let target = f32_to_u32((*system).max_particles as f32 * intensity);
        let active = (*system).active_particles;
        if active < target {
            precipitation_emit(system, target - active);
        } else if active > target {
            let reduce = (active - target) / 2;
            (*system).active_particles = active - reduce;
        }

        precipitation_simulate(system, delta_time);
        precipitation_render(system);
        if (*system).spawn_splashes {
            precipitation_splash(system, (*system).active_particles / 200);
        }
    }
}

/// Mirrors `precipitation_emit`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn precipitation_emit(system: *mut PrecipitationSystem, emit_count: u32) {
    if system.is_null() || emit_count == 0 {
        return;
    }
    // SAFETY: checked non-null.
    let s = unsafe { &mut *system };
    let available = s.max_particles.wrapping_sub(s.active_particles);
    let to_emit = emit_count.min(available);
    s.active_particles = s.active_particles.wrapping_add(to_emit);
}

/// Mirrors `precipitation_simulate`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn precipitation_simulate(system: *mut PrecipitationSystem, delta_time: f32) {
    if system.is_null() {
        return;
    }
    // SAFETY: checked non-null.
    let s = unsafe { &mut *system };
    if s.active_particles == 0 {
        return;
    }
    let decay = clamp01(delta_time * 0.25);
    let mut remove = f32_to_u32(s.active_particles as f32 * decay);
    if remove > s.active_particles {
        remove = s.active_particles;
    }
    s.active_particles -= remove;
}

/// Mirrors `precipitation_render`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn precipitation_render(system: *mut PrecipitationSystem) {
    if system.is_null() {
        return;
    }
    // SAFETY: checked non-null.
    let s = unsafe { &mut *system };
    let intensity = clamp01(s.intensity);
    s.opacity = intensity;
    s.streak_length = s.particle_size * (1.0 + s.fall_speed * 0.05);
}

/// Mirrors `precipitation_collision`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn precipitation_collision(
    system: *mut PrecipitationSystem,
    ground_height: f32,
) {
    if system.is_null() {
        return;
    }
    // SAFETY: checked non-null.
    let s = unsafe { &mut *system };
    if s.active_particles == 0 {
        return;
    }
    let collision_factor = if ground_height > 0.0 { 0.05 } else { 0.02 };
    let mut remove = f32_to_u32(s.active_particles as f32 * collision_factor);
    if remove > s.active_particles {
        remove = s.active_particles;
    }
    s.active_particles -= remove;
}

/// Mirrors `precipitation_splash`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn precipitation_splash(system: *mut PrecipitationSystem, splash_count: u32) {
    if system.is_null() {
        return;
    }
    // SAFETY: checked non-null.
    let s = unsafe { &mut *system };
    if !s.spawn_splashes {
        return;
    }
    s.splash_rate = clamp01(s.splash_rate + 0.001 * splash_count as f32);
    s.splash_size = s.particle_size * (1.0 + s.intensity);
}

/// Mirrors `precipitation_accumulation`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn precipitation_accumulation(
    current_accumulation: f32,
    system: *const PrecipitationSystem,
    delta_time: f32,
) -> f32 {
    if system.is_null() {
        return current_accumulation;
    }
    // SAFETY: checked non-null.
    let s = unsafe { &*system };
    if !s.active {
        return current_accumulation;
    }
    let mut rate = clamp01(s.intensity) * delta_time;
    match s.r#type {
        WEATHER_LIGHT_SNOW | WEATHER_SNOW | WEATHER_BLIZZARD => rate *= 1.5,
        WEATHER_HAIL => rate *= 1.2,
        _ => {}
    }
    current_accumulation + rate
}

/// Mirrors `lightning_generate_bolt`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_generate_bolt(
    system: *mut LightningSystem,
    start: *const f32,
    end: *const f32,
) -> bool {
    if system.is_null() {
        return false;
    }
    // SAFETY: checked non-null.
    let sys = unsafe { &mut *system };
    if sys.bolts.is_null() || sys.bolt_count >= sys.max_bolts {
        return false;
    }
    // SAFETY: bolt_count < max_bolts, and `bolts` holds max_bolts bolts.
    let bolt = unsafe { sys.bolts.add(sys.bolt_count as usize) };
    sys.bolt_count += 1;
    let lifetime = if sys.bolt_lifetime > 0.0 {
        sys.bolt_lifetime
    } else {
        0.5
    };
    // SAFETY: `bolt` is in the array; zero bytes are a valid bolt; C reads
    // three floats from each of `start` and `end` (non-NULL, as in C).
    unsafe {
        ptr::write_bytes(bolt, 0, 1);
        let s = [*start, *start.add(1), *start.add(2)];
        let e = [*end, *end.add(1), *end.add(2)];
        let b = &mut *bolt;
        b.start = s;
        b.end = e;
        b.intensity = 1.0;
        b.lifetime = lifetime;
        b.age = 0.0;
        b.has_flash = true;
        b.flash_intensity = 1.0;
        b.segment_count = 2;
        b.segments[0] = s;
        b.segments[1] = e;
        lightning_subdivide(bolt, 2.5);
    }
    true
}

/// Mirrors `lightning_subdivide`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_subdivide(bolt: *mut LightningBolt, displacement: f32) {
    if bolt.is_null() {
        return;
    }
    // SAFETY: checked non-null.
    let b = unsafe { &mut *bolt };
    if b.segment_count < 2 {
        return;
    }

    let mut rng: u32 = 0x1234_abcd;
    let mut temp = [[0.0f32; 3]; 32];
    let mut count = b.segment_count;

    let mut iter = 0u32;
    while iter < 4 && count < 32 {
        let mut new_count = 0u32;
        let scale = displacement / (iter + 1) as f32;
        let mut i = 0u32;
        while i + 1 < count && new_count + 2 < 32 {
            let a = b.segments[i as usize];
            let bb = b.segments[(i + 1) as usize];
            let mut mid = [
                0.5 * (a[0] + bb[0]),
                0.5 * (a[1] + bb[1]),
                0.5 * (a[2] + bb[2]),
            ];
            mid[0] += (lcg_float(&mut rng) - 0.5) * scale;
            mid[1] += (lcg_float(&mut rng) - 0.5) * scale;
            mid[2] += (lcg_float(&mut rng) - 0.5) * scale;

            temp[new_count as usize] = a;
            new_count += 1;
            if new_count < 32 {
                temp[new_count as usize] = mid;
                new_count += 1;
            }
            i += 1;
        }
        if new_count < 32 {
            temp[new_count as usize] = b.segments[(count - 1) as usize];
            new_count += 1;
        }
        count = new_count;
        b.segments[..count as usize].copy_from_slice(&temp[..count as usize]);
        iter += 1;
    }

    b.segment_count = count;
}

/// Mirrors `lightning_render`, which does nothing.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_render(system: *mut LightningSystem) {
    let _ = system;
}

/// Mirrors `lightning_flash`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_flash(bolt: *mut LightningBolt, intensity: f32, duration: f32) {
    if bolt.is_null() {
        return;
    }
    // SAFETY: checked non-null.
    let b = unsafe { &mut *bolt };
    b.has_flash = true;
    b.flash_intensity = intensity;
    if duration > b.lifetime {
        b.lifetime = duration;
    }
    b.age = 0.0;
}

/// Mirrors `lightning_thunder_delay`.
#[unsafe(no_mangle)]
pub extern "C" fn lightning_thunder_delay(distance: f32) -> f32 {
    if distance <= 0.0 {
        return 0.0;
    }
    distance / 343.0
}

/// Mirrors `lightning_damage`.
#[unsafe(no_mangle)]
pub extern "C" fn lightning_damage(distance: f32, base_damage: f32) -> f32 {
    if base_damage <= 0.0 {
        return 0.0;
    }
    if distance <= 0.1 {
        return base_damage;
    }
    let falloff = 1.0 + distance * 0.1;
    base_damage / falloff
}

/// Mirrors `weather_manager_init`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn weather_manager_init(manager: *mut WeatherManager) {
    if manager.is_null() {
        return;
    }
    // SAFETY: checked non-null; zero bytes are a valid WeatherManager (all
    // pointers NULL, all callbacks None).
    unsafe { ptr::write_bytes(manager, 0, 1) };
    // SAFETY: as above.
    let m = unsafe { &mut *manager };
    for i in 0..WEATHER_TYPE_COUNT {
        // SAFETY: i < 15.
        unsafe {
            weather_params_set_defaults(&mut m.weather_presets[i as usize], i as WeatherType)
        };
    }

    m.current_weather = WEATHER_CLEAR;
    m.transition.from_weather = WEATHER_CLEAR;
    m.transition.to_weather = WEATHER_CLEAR;
    m.transition.duration = 0.0;
    m.transition.progress = 0.0;
    m.transition.is_active = false;
    m.transition.current_params = m.weather_presets[WEATHER_CLEAR as usize];

    let cp = m.transition.current_params;
    m.clouds.enabled = true;
    m.clouds.coverage = cp.cloud_coverage;
    m.clouds.cloud_type = 0.4;
    m.clouds.density = 0.6;
    m.clouds.altitude_min = cp.cloud_height - 200.0;
    m.clouds.altitude_max = cp.cloud_height + 200.0;
    m.clouds.detail_scale = 1.0;
    m.clouds.weather_scale = 1.0;
    m.clouds.wind_speed = cp.wind_speed;
    m.clouds.wind_direction[0] = cp.wind_direction[0];
    m.clouds.wind_direction[1] = cp.wind_direction[2];
    m.clouds.light_absorption = 0.2;
    m.clouds.ambient_occlusion = 0.2;
    m.clouds.shadow_strength = 0.5;
    m.clouds.ray_march_steps = 64;
    m.clouds.light_march_steps = 8;

    // SAFETY: a field of the manager.
    unsafe { precipitation_init(&mut m.precipitation, m.current_weather) };
    m.precipitation.intensity = m.transition.current_params.precipitation_intensity;
    m.precipitation.active = m.transition.current_params.has_precipitation;

    m.lightning.max_bolts = 8;
    m.lightning.bolt_count = 0;
    // SAFETY: plain C allocation; released by weather_manager_shutdown.
    m.lightning.bolts =
        unsafe { c::calloc(m.lightning.max_bolts as usize, size_of::<LightningBolt>()) }
            .cast::<LightningBolt>();
    m.lightning.strike_interval_min = 4.0;
    m.lightning.strike_interval_max = 12.0;
    m.lightning.bolt_lifetime = 0.5;
    m.lightning.flash_duration = 0.1;
    m.lightning.trigger_thunder = true;
    m.lightning.next_strike_time = m.lightning.strike_interval_min;

    m.auto_weather_enabled = true;
    m.weather_change_interval = 600.0;
    m.next_weather_change = m.weather_change_interval;
    m.weather_probabilities = [1.0; 15];

    m.seasonal_weather = false;
    m.current_season = 0;
}

/// `__FILE__` stand-in for `UNIFIED_FREE` (NUL-terminated).
const SHUTDOWN_FILE: &str = concat!(file!(), "\0");

/// Mirrors `weather_manager_shutdown`: both arrays go through `UNIFIED_FREE`
/// (`unified_memory_free`), the bolts even when NULL, as in C.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn weather_manager_shutdown(manager: *mut WeatherManager) {
    if manager.is_null() {
        return;
    }
    // SAFETY: checked non-null.
    let m = unsafe { &mut *manager };
    // SAFETY: the C allocator API; the pointer came from weather_manager_init
    // (or the caller), exactly as in C.
    unsafe {
        c::unified_memory_free(
            m.lightning.bolts.cast::<c_void>(),
            SHUTDOWN_FILE.as_ptr().cast::<c_char>(),
            line!() as c_int,
            c"weather_manager_shutdown".as_ptr(),
        );
    }
    m.lightning.bolts = ptr::null_mut();
    m.lightning.bolt_count = 0;
    m.lightning.max_bolts = 0;

    if !m.zones.is_null() {
        // SAFETY: as above.
        unsafe {
            c::unified_memory_free(
                m.zones.cast::<c_void>(),
                SHUTDOWN_FILE.as_ptr().cast::<c_char>(),
                line!() as c_int,
                c"weather_manager_shutdown".as_ptr(),
            );
        }
        m.zones = ptr::null_mut();
        m.zone_count = 0;
    }
}

/// Mirrors `weather_manager_update`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn weather_manager_update(manager: *mut WeatherManager, delta_time: f32) {
    if manager.is_null() {
        return;
    }

    // SAFETY: checked non-null.
    unsafe {
        if (*manager).auto_weather_enabled && !(*manager).transition.is_active {
            (*manager).next_weather_change -= delta_time;
            if (*manager).next_weather_change <= 0.0 {
                let next_type = weather_manager_random_weather(manager);
                weather_manager_transition_to(manager, next_type, 20.0);
                (*manager).next_weather_change = (*manager).weather_change_interval;
            }
        }
    }

    // SAFETY: checked non-null; no other reference to the manager is live.
    let m = unsafe { &mut *manager };
    let mut current_params = m.transition.current_params;
    if m.transition.is_active {
        let duration = if m.transition.duration > 0.0 {
            m.transition.duration
        } else {
            0.01
        };
        m.transition.progress += delta_time / duration;
        if m.transition.progress >= 1.0 {
            m.transition.progress = 1.0;
            m.transition.is_active = false;
            m.current_weather = m.transition.to_weather;
        }
        // SAFETY: weather types index the presets as in C.
        let (from, to) = unsafe {
            (
                preset(m, m.transition.from_weather),
                preset(m, m.transition.to_weather),
            )
        };
        weather_params_lerp_local(&mut current_params, &from, &to, m.transition.progress);
    } else {
        // SAFETY: as above.
        current_params = unsafe { preset(m, m.current_weather) };
    }

    m.transition.current_params = current_params;
    m.clouds.coverage = current_params.cloud_coverage;
    m.clouds.wind_speed = current_params.wind_speed;
    m.clouds.wind_direction[0] = current_params.wind_direction[0];
    m.clouds.wind_direction[1] = current_params.wind_direction[2];
    m.clouds.altitude_min = current_params.cloud_height - 200.0;
    m.clouds.altitude_max = current_params.cloud_height + 200.0;

    m.precipitation.r#type = current_params.r#type;
    m.precipitation.intensity = current_params.precipitation_intensity;
    m.precipitation.active = current_params.has_precipitation;
    // SAFETY: a field of the manager.
    unsafe { precipitation_update(&mut m.precipitation, delta_time) };

    if m.current_weather == WEATHER_THUNDERSTORM {
        m.lightning.next_strike_time -= delta_time;
        if m.lightning.next_strike_time <= 0.0 {
            let mut rng = global_lcg_next();
            let range = 60.0f32;
            let mut start = [0.0f32, m.clouds.altitude_max, 0.0];
            start[0] += (lcg_float(&mut rng) - 0.5) * range;
            start[2] += (lcg_float(&mut rng) - 0.5) * range;
            let end0 = start[0] + (lcg_float(&mut rng) - 0.5) * 8.0;
            let end2 = start[2] + (lcg_float(&mut rng) - 0.5) * 8.0;
            let end = [end0, 0.0, end2];
            // SAFETY: a field of the manager and two local vectors.
            unsafe { lightning_generate_bolt(&mut m.lightning, start.as_ptr(), end.as_ptr()) };

            let interval = m.lightning.strike_interval_min
                + lcg_float(&mut rng)
                    * (m.lightning.strike_interval_max - m.lightning.strike_interval_min);
            m.lightning.next_strike_time = interval;
        }
    }

    let mut i = 0u32;
    while i < m.lightning.bolt_count {
        // SAFETY: i < bolt_count <= max_bolts bolts in the array, as in C.
        unsafe {
            let bolt = m.lightning.bolts.add(i as usize);
            (*bolt).age += delta_time;
            if (*bolt).age >= (*bolt).lifetime {
                *bolt = *m.lightning.bolts.add((m.lightning.bolt_count - 1) as usize);
                m.lightning.bolt_count -= 1;
                continue;
            }
        }
        i += 1;
    }
}

/// Mirrors `weather_manager_set_weather`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn weather_manager_set_weather(manager: *mut WeatherManager, t: WeatherType) {
    if manager.is_null() {
        return;
    }
    // SAFETY: checked non-null.
    let m = unsafe { &mut *manager };
    m.current_weather = t;
    m.transition.is_active = false;
    m.transition.progress = 0.0;
    m.transition.from_weather = t;
    m.transition.to_weather = t;
    // SAFETY: weather types index the presets as in C.
    m.transition.current_params = unsafe { preset(m, t) };

    let cp = m.transition.current_params;
    m.clouds.coverage = cp.cloud_coverage;
    m.clouds.wind_speed = cp.wind_speed;
    m.clouds.wind_direction[0] = cp.wind_direction[0];
    m.clouds.wind_direction[1] = cp.wind_direction[2];
    m.clouds.altitude_min = cp.cloud_height - 200.0;
    m.clouds.altitude_max = cp.cloud_height + 200.0;

    m.precipitation.r#type = t;
    m.precipitation.intensity = cp.precipitation_intensity;
    m.precipitation.active = cp.has_precipitation;
}

/// Mirrors `weather_manager_transition_to`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn weather_manager_transition_to(
    manager: *mut WeatherManager,
    t: WeatherType,
    duration: f32,
) {
    if manager.is_null() {
        return;
    }
    // SAFETY: checked non-null.
    let m = unsafe { &mut *manager };
    m.transition.from_weather = m.current_weather;
    m.transition.to_weather = t;
    m.transition.duration = duration;
    m.transition.progress = 0.0;
    m.transition.is_active = true;
    // SAFETY: weather types index the presets as in C.
    m.transition.current_params = unsafe { preset(m, m.current_weather) };
}

/// Mirrors `weather_manager_random_weather`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn weather_manager_random_weather(
    manager: *mut WeatherManager,
) -> WeatherType {
    if manager.is_null() {
        return WEATHER_CLEAR;
    }
    // SAFETY: checked non-null.
    let m = unsafe { &*manager };

    let mut total = 0.0f32;
    for &w in &m.weather_probabilities {
        let weight = if w < 0.0 { 0.0 } else { w };
        total += weight;
    }

    if total <= 0.0 {
        return (global_lcg_next() % WEATHER_TYPE_COUNT) as WeatherType;
    }

    let roll = global_lcg_float() * total;
    let mut cumulative = 0.0f32;
    for (i, &w) in m.weather_probabilities.iter().enumerate() {
        let weight = if w < 0.0 { 0.0 } else { w };
        cumulative += weight;
        if roll <= cumulative {
            return i as WeatherType;
        }
    }

    WEATHER_CLEAR
}

/// `weather_position_in_zone`.
fn weather_position_in_zone(zone: &WeatherZone, p: &[f32; 3], out_edge_distance: &mut f32) -> bool {
    if p[0] < zone.bounds_min[0]
        || p[1] < zone.bounds_min[1]
        || p[2] < zone.bounds_min[2]
        || p[0] > zone.bounds_max[0]
        || p[1] > zone.bounds_max[1]
        || p[2] > zone.bounds_max[2]
    {
        return false;
    }

    let dx = c::fminf(p[0] - zone.bounds_min[0], zone.bounds_max[0] - p[0]);
    let dy = c::fminf(p[1] - zone.bounds_min[1], zone.bounds_max[1] - p[1]);
    let dz = c::fminf(p[2] - zone.bounds_min[2], zone.bounds_max[2] - p[2]);
    *out_edge_distance = c::fminf(dx, c::fminf(dy, dz));
    true
}

/// Mirrors `weather_manager_get_at_position`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn weather_manager_get_at_position(
    manager: *const WeatherManager,
    position: *const f32,
    out_params: *mut WeatherParameters,
) -> bool {
    if manager.is_null() || position.is_null() || out_params.is_null() {
        return false;
    }
    // SAFETY: checked non-null; C reads three floats from `position`.
    let (m, p) = unsafe { (&*manager, [*position, *position.add(1), *position.add(2)]) };

    let base_params = m.transition.current_params;
    for i in 0..m.zone_count {
        let mut edge_distance = 0.0f32;
        // SAFETY: the caller keeps zone_count zones at `zones`, as in C.
        let zone = unsafe { &*m.zones.add(i as usize) };
        if !weather_position_in_zone(zone, &p, &mut edge_distance) {
            continue;
        }

        // SAFETY: weather types index the presets as in C.
        let zone_params = unsafe { preset(m, zone.forced_weather) };
        if zone.override_global || zone.blend_distance <= 0.0 {
            // SAFETY: checked non-null.
            unsafe { *out_params = zone_params };
            return true;
        }

        let blend = 1.0 - clamp01(edge_distance / zone.blend_distance);
        // SAFETY: checked non-null; `out_params` does not alias the two
        // local copies.
        weather_params_lerp_local(
            unsafe { &mut *out_params },
            &base_params,
            &zone_params,
            blend,
        );
        return true;
    }

    // SAFETY: checked non-null.
    unsafe { *out_params = base_params };
    true
}
