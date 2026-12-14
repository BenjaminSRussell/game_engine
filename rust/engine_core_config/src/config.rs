//! `GameConfig` and the `config_*` functions of `core/config.h`.

use core::ffi::{CStr, c_char, c_int};
use std::path::PathBuf;

use crate::c;
use crate::parse::{c_atof, c_atoi, fgets_chunks, scan_key_value};

/// `GameConfig` from `core/config.h` (`u32`, C `bool` and `f32` fields).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[allow(missing_docs, reason = "the fields mirror the C struct one for one")]
pub struct GameConfig {
    pub window_width: u32,
    pub window_height: u32,
    pub vsync: bool,
    pub max_fps: u32,
    pub fov: f32,
    pub fullscreen: bool,

    pub render_distance: u32,
    pub fancy_graphics: bool,
    pub smooth_lighting: bool,
    pub ambient_occlusion: bool,
    pub shadows: bool,
    pub ray_tracing: bool,

    pub max_chunks_loaded: u32,
    pub chunk_generation_threads: u32,
    pub mesh_generation_threads: u32,
    pub multithreading: bool,

    pub world_seed: u32,
    pub generate_structures: bool,
    pub generate_caves: bool,
    pub generate_ores: bool,

    pub master_volume: f32,
    pub music_volume: f32,
    pub sfx_volume: f32,

    pub mouse_sensitivity: f32,
    pub mouse_smoothing: f32,
    pub invert_mouse_y: bool,
    pub toggle_sprint: bool,
    pub toggle_crouch: bool,
    pub movement_speed: f32,
    pub sprint_multiplier: f32,
    pub crouch_multiplier: f32,
    pub jump_force: f32,
    pub fly_speed: f32,
    pub air_control: f32,
    pub gravity: f32,
    pub ground_check_distance: f32,
    pub reach_distance_survival: f32,
    pub reach_distance_creative: f32,
    pub controller_deadzone: f32,
    pub controller_sensitivity: f32,
    pub controller_vibration: f32,
}

const _: () = assert!(size_of::<GameConfig>() == 136);
const _: () = assert!(core::mem::offset_of!(GameConfig, world_seed) == 52);
const _: () = assert!(core::mem::offset_of!(GameConfig, controller_vibration) == 132);

/// The online CPU count, as C reads it (4 when the query fails).
fn cpu_count() -> u32 {
    #[cfg(not(windows))]
    {
        // SAFETY: sysconf has no preconditions.
        let detected = unsafe { libc::sysconf(libc::_SC_NPROCESSORS_ONLN) };
        if detected > 0 { detected as u32 } else { 4 }
    }
    #[cfg(windows)]
    {
        #[repr(C)]
        struct SystemInfo {
            processor_architecture: u32,
            page_size: u32,
            minimum_application_address: *mut core::ffi::c_void,
            maximum_application_address: *mut core::ffi::c_void,
            active_processor_mask: usize,
            number_of_processors: u32,
            processor_type: u32,
            allocation_granularity: u32,
            processor_level_revision: u32,
        }
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetSystemInfo(info: *mut SystemInfo);
        }
        let mut info = core::mem::MaybeUninit::<SystemInfo>::zeroed();
        // SAFETY: GetSystemInfo fills the struct it is given.
        unsafe { GetSystemInfo(info.as_mut_ptr()) };
        // SAFETY: zeroed, then filled.
        unsafe { info.assume_init() }.number_of_processors
    }
}

/// The defaults `config_set_defaults` writes.
pub fn defaults() -> GameConfig {
    let cpus = cpu_count();
    let workers = if cpus > 2 { cpus - 1 } else { 1 }.min(8);
    GameConfig {
        window_width: 1280,
        window_height: 720,
        vsync: true,
        max_fps: 60,
        fov: 70.0,
        fullscreen: false,
        render_distance: 8,
        fancy_graphics: true,
        smooth_lighting: true,
        ambient_occlusion: true,
        shadows: false,
        ray_tracing: false,
        max_chunks_loaded: 512,
        chunk_generation_threads: workers,
        mesh_generation_threads: workers,
        multithreading: true,
        world_seed: 0,
        generate_structures: true,
        generate_caves: true,
        generate_ores: true,
        master_volume: 1.0,
        music_volume: 0.7,
        sfx_volume: 1.0,
        mouse_sensitivity: 0.5,
        mouse_smoothing: 0.1,
        invert_mouse_y: false,
        toggle_sprint: false,
        toggle_crouch: false,
        movement_speed: 5.0,
        sprint_multiplier: 1.5,
        crouch_multiplier: 0.5,
        jump_force: 5.0,
        fly_speed: 10.0,
        air_control: 0.3,
        gravity: -9.81,
        ground_check_distance: 0.25,
        reach_distance_survival: 5.0,
        reach_distance_creative: 8.0,
        controller_deadzone: 0.15,
        controller_sensitivity: 1.0,
        controller_vibration: 0.5,
    }
}

/// Logs one clamping warning through the C logger, as `LOG_WARN` does.
macro_rules! warn {
    ($function:literal, $fmt:literal $(, $arg:expr)* $(,)?) => {
        // SAFETY: NUL-terminated strings and arguments that match the format.
        unsafe {
            c::unified_logger_log(
                c::WARN,
                c::LOG_CAT_GENERAL,
                concat!(file!(), "\0").as_ptr().cast(),
                line!() as c_int,
                $function.as_ptr(),
                $fmt.as_ptr()
                $(, $arg)*
            )
        }
    };
}

/// C's `clamp_u32`, warning when it clamps.
fn clamp_u32(value: u32, min: u32, max: u32, name: &CStr) -> u32 {
    if value < min {
        warn!(
            c"clamp_u32",
            c"Config %s=%u below minimum %u, clamping",
            name.as_ptr(),
            value,
            min
        );
        return min;
    }
    if value > max {
        warn!(
            c"clamp_u32",
            c"Config %s=%u above maximum %u, clamping",
            name.as_ptr(),
            value,
            max
        );
        return max;
    }
    value
}

/// C's `clamp_f32`, warning when it clamps. A NaN passes through, as in C.
fn clamp_f32(value: f32, min: f32, max: f32, name: &CStr) -> f32 {
    if value < min {
        warn!(
            c"clamp_f32",
            c"Config %s=%.2f below minimum %.2f, clamping",
            name.as_ptr(),
            f64::from(value),
            f64::from(min)
        );
        return min;
    }
    if value > max {
        warn!(
            c"clamp_f32",
            c"Config %s=%.2f above maximum %.2f, clamping",
            name.as_ptr(),
            f64::from(value),
            f64::from(max)
        );
        return max;
    }
    value
}

/// `config_validate` on a Rust value, in C's field order.
pub fn validate(c: &mut GameConfig) {
    c.window_width = clamp_u32(c.window_width, 640, 7680, c"window_width");
    c.window_height = clamp_u32(c.window_height, 480, 4320, c"window_height");
    c.max_fps = clamp_u32(c.max_fps, 30, 300, c"max_fps");
    c.fov = clamp_f32(c.fov, 30.0, 120.0, c"fov");

    c.render_distance = clamp_u32(c.render_distance, 2, 32, c"render_distance");

    c.max_chunks_loaded = clamp_u32(c.max_chunks_loaded, 64, 4096, c"max_chunks_loaded");
    c.chunk_generation_threads = clamp_u32(
        c.chunk_generation_threads,
        1,
        16,
        c"chunk_generation_threads",
    );
    c.mesh_generation_threads =
        clamp_u32(c.mesh_generation_threads, 1, 16, c"mesh_generation_threads");

    c.master_volume = clamp_f32(c.master_volume, 0.0, 1.0, c"master_volume");
    c.music_volume = clamp_f32(c.music_volume, 0.0, 1.0, c"music_volume");
    c.sfx_volume = clamp_f32(c.sfx_volume, 0.0, 1.0, c"sfx_volume");

    c.mouse_sensitivity = clamp_f32(c.mouse_sensitivity, 0.01, 5.0, c"mouse_sensitivity");
    c.mouse_smoothing = clamp_f32(c.mouse_smoothing, 0.0, 1.0, c"mouse_smoothing");
    c.movement_speed = clamp_f32(c.movement_speed, 1.0, 20.0, c"movement_speed");
    c.sprint_multiplier = clamp_f32(c.sprint_multiplier, 1.0, 3.0, c"sprint_multiplier");
    c.crouch_multiplier = clamp_f32(c.crouch_multiplier, 0.1, 1.0, c"crouch_multiplier");
    c.jump_force = clamp_f32(c.jump_force, 1.0, 20.0, c"jump_force");
    c.fly_speed = clamp_f32(c.fly_speed, 1.0, 50.0, c"fly_speed");
    c.air_control = clamp_f32(c.air_control, 0.0, 1.0, c"air_control");
    if c.gravity > 0.0 {
        c.gravity = -c.gravity;
    }
    c.gravity = clamp_f32(c.gravity, -50.0, -1.0, c"gravity");
    c.ground_check_distance =
        clamp_f32(c.ground_check_distance, 0.05, 1.0, c"ground_check_distance");
    c.reach_distance_survival = clamp_f32(
        c.reach_distance_survival,
        3.0,
        6.0,
        c"reach_distance_survival",
    );
    c.reach_distance_creative = clamp_f32(
        c.reach_distance_creative,
        5.0,
        12.0,
        c"reach_distance_creative",
    );
    c.controller_deadzone = clamp_f32(c.controller_deadzone, 0.0, 0.5, c"controller_deadzone");
    c.controller_sensitivity = clamp_f32(
        c.controller_sensitivity,
        0.1,
        5.0,
        c"controller_sensitivity",
    );
    c.controller_vibration = clamp_f32(c.controller_vibration, 0.0, 1.0, c"controller_vibration");
}

/// Applies one `key=value` pair as C's `strcmp` chain does; unknown keys are
/// ignored.
fn apply(c: &mut GameConfig, key: &[u8], value: &[u8]) {
    let flag = value == b"true";
    let int = || c_atoi(value) as u32;
    let float = || c_atof(value) as f32;
    match key {
        b"window_width" => c.window_width = int(),
        b"window_height" => c.window_height = int(),
        b"vsync" => c.vsync = flag,
        b"max_fps" => c.max_fps = int(),
        b"fov" => c.fov = float(),
        b"fullscreen" => c.fullscreen = flag,
        b"fancy_graphics" => c.fancy_graphics = flag,
        b"smooth_lighting" => c.smooth_lighting = flag,
        b"ambient_occlusion" => c.ambient_occlusion = flag,
        b"shadows" => c.shadows = flag,
        b"ray_tracing" => c.ray_tracing = flag,
        b"render_distance" => c.render_distance = int(),
        b"max_chunks_loaded" => c.max_chunks_loaded = int(),
        b"chunk_generation_threads" => c.chunk_generation_threads = int(),
        b"mesh_generation_threads" => c.mesh_generation_threads = int(),
        b"multithreading" => c.multithreading = flag,
        b"world_seed" => c.world_seed = int(),
        b"generate_structures" => c.generate_structures = flag,
        b"generate_caves" => c.generate_caves = flag,
        b"generate_ores" => c.generate_ores = flag,
        b"master_volume" => c.master_volume = float(),
        b"music_volume" => c.music_volume = float(),
        b"sfx_volume" => c.sfx_volume = float(),
        b"mouse_sensitivity" => c.mouse_sensitivity = float(),
        b"mouse_smoothing" => c.mouse_smoothing = float(),
        b"invert_mouse_y" => c.invert_mouse_y = flag,
        b"toggle_sprint" => c.toggle_sprint = flag,
        b"toggle_crouch" => c.toggle_crouch = flag,
        b"movement_speed" => c.movement_speed = float(),
        b"sprint_multiplier" => c.sprint_multiplier = float(),
        b"crouch_multiplier" => c.crouch_multiplier = float(),
        b"jump_force" => c.jump_force = float(),
        b"fly_speed" => c.fly_speed = float(),
        b"air_control" => c.air_control = float(),
        b"gravity" => c.gravity = float(),
        b"ground_check_distance" => c.ground_check_distance = float(),
        b"reach_distance_survival" => c.reach_distance_survival = float(),
        b"reach_distance_creative" => c.reach_distance_creative = float(),
        b"controller_deadzone" => c.controller_deadzone = float(),
        b"controller_sensitivity" => c.controller_sensitivity = float(),
        b"controller_vibration" => c.controller_vibration = float(),
        _ => {}
    }
}

/// The file's bytes as C's text-mode `fgets` sees them: on Windows the CRT
/// turns CRLF into LF and stops at a Ctrl-Z.
fn text_mode_read(bytes: Vec<u8>) -> Vec<u8> {
    #[cfg(windows)]
    {
        let end = bytes.iter().position(|&b| b == 0x1a).unwrap_or(bytes.len());
        let mut out = Vec::with_capacity(end);
        let mut i = 0;
        while i < end {
            if bytes[i] == b'\r' && i + 1 < end && bytes[i + 1] == b'\n' {
                i += 1;
                continue;
            }
            out.push(bytes[i]);
            i += 1;
        }
        out
    }
    #[cfg(not(windows))]
    {
        bytes
    }
}

/// Parses INI text into a config that starts from `defaults()`, then
/// validates it, as `config_load` does with a file that opened.
pub fn load_from_bytes(c: &mut GameConfig, text: &[u8]) {
    *c = defaults();
    for line in fgets_chunks(text) {
        if let Some((key, value)) = scan_key_value(line) {
            apply(c, key, value);
        }
    }
    validate(c);
}

/// `printf(format, value)` for one `double` through the C library.
fn c_float(format: &CStr, value: f32) -> String {
    let mut buffer = [0u8; 64];
    // SAFETY: the buffer's length is passed; the format takes one double.
    let n = unsafe {
        c::snprintf(
            buffer.as_mut_ptr().cast(),
            buffer.len(),
            format.as_ptr(),
            f64::from(value),
        )
    };
    let n = (n.max(0) as usize).min(buffer.len() - 1);
    String::from_utf8_lossy(&buffer[..n]).into_owned()
}

/// The text `config_save` writes, with `\n` line ends.
pub fn save_to_string(c: &GameConfig) -> String {
    let b = |v: bool| if v { "true" } else { "false" };
    let f1 = |v: f32| c_float(c"%.1f", v);
    let f2 = |v: f32| c_float(c"%.2f", v);
    let mut s = String::with_capacity(1400);
    s.push_str("# Game Configuration\n\n");
    s += &format!("window_width={}\n", c.window_width);
    s += &format!("window_height={}\n", c.window_height);
    s += &format!("vsync={}\n", b(c.vsync));
    s += &format!("max_fps={}\n", c.max_fps);
    s += &format!("fov={}\n", f1(c.fov));
    s += &format!("fullscreen={}\n", b(c.fullscreen));
    s += &format!("render_distance={}\n", c.render_distance);
    s += &format!("fancy_graphics={}\n", b(c.fancy_graphics));
    s += &format!("smooth_lighting={}\n", b(c.smooth_lighting));
    s += &format!("ambient_occlusion={}\n", b(c.ambient_occlusion));
    s += &format!("shadows={}\n", b(c.shadows));
    s += &format!("ray_tracing={}\n", b(c.ray_tracing));
    s += &format!("max_chunks_loaded={}\n", c.max_chunks_loaded);
    s += &format!("chunk_generation_threads={}\n", c.chunk_generation_threads);
    s += &format!("mesh_generation_threads={}\n", c.mesh_generation_threads);
    s += &format!("multithreading={}\n", b(c.multithreading));
    s += &format!("world_seed={}\n", c.world_seed);
    s += &format!("generate_structures={}\n", b(c.generate_structures));
    s += &format!("generate_caves={}\n", b(c.generate_caves));
    s += &format!("generate_ores={}\n", b(c.generate_ores));

    s.push_str("\n# Audio\n");
    s += &format!("master_volume={}\n", f2(c.master_volume));
    s += &format!("music_volume={}\n", f2(c.music_volume));
    s += &format!("sfx_volume={}\n", f2(c.sfx_volume));

    s.push_str("\n# Controls\n");
    s += &format!("mouse_sensitivity={}\n", f2(c.mouse_sensitivity));
    s += &format!("mouse_smoothing={}\n", f2(c.mouse_smoothing));
    s += &format!("invert_mouse_y={}\n", b(c.invert_mouse_y));
    s += &format!("toggle_sprint={}\n", b(c.toggle_sprint));
    s += &format!("toggle_crouch={}\n", b(c.toggle_crouch));
    s += &format!("movement_speed={}\n", f1(c.movement_speed));
    s += &format!("sprint_multiplier={}\n", f1(c.sprint_multiplier));
    s += &format!("crouch_multiplier={}\n", f1(c.crouch_multiplier));
    s += &format!("jump_force={}\n", f1(c.jump_force));
    s += &format!("fly_speed={}\n", f1(c.fly_speed));
    s += &format!("air_control={}\n", f2(c.air_control));
    s += &format!("gravity={}\n", f2(c.gravity));
    s += &format!("ground_check_distance={}\n", f2(c.ground_check_distance));
    s += &format!(
        "reach_distance_survival={}\n",
        f2(c.reach_distance_survival)
    );
    s += &format!(
        "reach_distance_creative={}\n",
        f2(c.reach_distance_creative)
    );
    s += &format!("controller_deadzone={}\n", f2(c.controller_deadzone));
    s += &format!("controller_sensitivity={}\n", f2(c.controller_sensitivity));
    s += &format!("controller_vibration={}\n", f2(c.controller_vibration));
    s
}

/// A C path string as a `PathBuf` (bytes on Unix; lossy UTF-8 on Windows).
fn path_of(filename: *const c_char) -> Option<PathBuf> {
    if filename.is_null() {
        return None;
    }
    // SAFETY: a NUL-terminated string, per the C contract.
    let name = unsafe { CStr::from_ptr(filename) };
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        Some(PathBuf::from(std::ffi::OsStr::from_bytes(name.to_bytes())))
    }
    #[cfg(not(unix))]
    {
        Some(PathBuf::from(name.to_string_lossy().into_owned()))
    }
}

/// `stat(filename).st_mtime` as C's `(u64)` cast sees it.
fn mtime(path: &std::path::Path) -> Option<u64> {
    let meta = std::fs::metadata(path).ok()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Some(meta.mtime() as u64)
    }
    #[cfg(not(unix))]
    {
        let modified = meta.modified().ok()?;
        Some(match modified.duration_since(std::time::UNIX_EPOCH) {
            Ok(d) => d.as_secs(),
            Err(e) => (-(e.duration().as_secs_f64().ceil() as i64)) as u64,
        })
    }
}

/// `config_set_defaults`. A null config is ignored (C would crash).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn config_set_defaults(config: *mut GameConfig) {
    // SAFETY: a live config or null, per the C contract.
    if let Some(c) = unsafe { config.as_mut() } {
        *c = defaults();
    }
}

/// `config_validate`. A null config is ignored (C would crash).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn config_validate(config: *mut GameConfig) {
    // SAFETY: a live config or null, per the C contract.
    if let Some(c) = unsafe { config.as_mut() } {
        validate(c);
    }
}

/// `config_load`: defaults, then the file's `key=value` lines, then
/// validation. A missing file leaves the defaults (unvalidated, as in C).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn config_load(config: *mut GameConfig, filename: *const c_char) {
    // SAFETY: a live config or null, per the C contract.
    let Some(c) = (unsafe { config.as_mut() }) else {
        return;
    };
    *c = defaults();
    let Some(path) = path_of(filename) else {
        return;
    };
    let Ok(bytes) = std::fs::read(&path) else {
        return;
    };
    load_from_bytes(c, &text_mode_read(bytes));
}

/// `config_save`: writes every field as `key=value` text. A file that cannot
/// be created is skipped silently, as in C.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn config_save(config: *const GameConfig, filename: *const c_char) {
    // SAFETY: a live config or null, per the C contract.
    let Some(c) = (unsafe { config.as_ref() }) else {
        return;
    };
    let Some(path) = path_of(filename) else {
        return;
    };
    let text = save_to_string(c);
    // C's text-mode stream writes CRLF on Windows.
    #[cfg(windows)]
    let text = text.replace('\n', "\r\n");
    let _ = std::fs::write(path, text);
}

/// `config_reload_if_modified`: reloads when the file's modification time
/// (whole seconds) is later than `*last_modified`, and records it.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn config_reload_if_modified(
    config: *mut GameConfig,
    filename: *const c_char,
    last_modified: *mut u64,
) -> bool {
    if config.is_null() || filename.is_null() || last_modified.is_null() {
        return false;
    }
    let Some(path) = path_of(filename) else {
        return false;
    };
    let Some(now) = mtime(&path) else {
        return false;
    };
    // SAFETY: non-null, per the check above; live per the C contract.
    if now <= unsafe { *last_modified } {
        return false;
    }
    // SAFETY: as above.
    unsafe {
        config_load(config, filename);
        *last_modified = now;
    }
    true
}

/// `config_merge`: copies `overrides` over `base`, then validates.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn config_merge(base: *mut GameConfig, overrides: *const GameConfig) {
    // SAFETY: live configs or null, per the C contract.
    let (Some(b), Some(o)) = (unsafe { base.as_mut() }, unsafe { overrides.as_ref() }) else {
        return;
    };
    *b = *o;
    validate(b);
}
