//! Replay recording, playback and the replay file, one session per process.
//!
//! The session keeps its frames and events in `Vec`s that grow as they are
//! filled, up to the same limits as C. The C version held them in a static
//! table of about 15 MB. The file format is unchanged: a 100-byte header, then
//! the frames (16 bytes each), then the events (272 bytes each), all as
//! native-endian words.

use core::ffi::{c_char, c_void};
use std::ffi::{CStr, CString};
use std::fs::File;
use std::io::{Read, Write};
use std::sync::{Mutex, MutexGuard};

use crate::c::clog;

const REPLAY_VERSION: u32 = 1;
const REPLAY_MAGIC: [u8; 8] = *b"VFGRPLY\0";
const MAX_FRAMES: usize = 100_000;
const MAX_EVENTS: usize = 50_000;
const EVENT_DATA_LEN: usize = 256;
const MAP_NAME_LEN: usize = 64;
const HEADER_BYTES: usize = 100;
const FRAME_BYTES: usize = 16;
const EVENT_BYTES: usize = 272;

/// `ReplayHeader`.
#[derive(Clone, Copy)]
pub struct Header {
    magic: [u8; 8],
    version: u32,
    total_frames: u32,
    total_events: u32,
    recording_duration_ms: u32,
    checksum: u32,
    map_name: [u8; MAP_NAME_LEN],
    player_count: u32,
    game_mode: u32,
}

impl Header {
    const ZERO: Header = Header {
        magic: [0; 8],
        version: 0,
        total_frames: 0,
        total_events: 0,
        recording_duration_ms: 0,
        checksum: 0,
        map_name: [0; MAP_NAME_LEN],
        player_count: 0,
        game_mode: 0,
    };

    fn to_bytes(self) -> [u8; HEADER_BYTES] {
        let mut out = [0u8; HEADER_BYTES];
        out[0..8].copy_from_slice(&self.magic);
        put_u32(&mut out[8..], 0, self.version);
        put_u32(&mut out[8..], 4, self.total_frames);
        put_u32(&mut out[8..], 8, self.total_events);
        put_u32(&mut out[8..], 12, self.recording_duration_ms);
        put_u32(&mut out[8..], 16, self.checksum);
        out[28..28 + MAP_NAME_LEN].copy_from_slice(&self.map_name);
        put_u32(&mut out[..], 92, self.player_count);
        put_u32(&mut out[..], 96, self.game_mode);
        out
    }

    fn from_bytes(b: &[u8; HEADER_BYTES]) -> Header {
        let mut magic = [0u8; 8];
        magic.copy_from_slice(&b[0..8]);
        let mut map_name = [0u8; MAP_NAME_LEN];
        map_name.copy_from_slice(&b[28..28 + MAP_NAME_LEN]);
        Header {
            magic,
            version: get_u32(b, 8),
            total_frames: get_u32(b, 12),
            total_events: get_u32(b, 16),
            recording_duration_ms: get_u32(b, 20),
            checksum: get_u32(b, 24),
            map_name,
            player_count: get_u32(b, 92),
            game_mode: get_u32(b, 96),
        }
    }
}

/// `ReplayFrame`.
#[derive(Clone, Copy)]
pub struct Frame {
    frame_number: u32,
    timestamp: f32,
    event_count: u32,
    event_start_index: u32,
}

impl Frame {
    fn to_bytes(self) -> [u8; FRAME_BYTES] {
        let mut out = [0u8; FRAME_BYTES];
        put_u32(&mut out, 0, self.frame_number);
        out[4..8].copy_from_slice(&self.timestamp.to_ne_bytes());
        put_u32(&mut out, 8, self.event_count);
        put_u32(&mut out, 12, self.event_start_index);
        out
    }

    fn from_bytes(b: &[u8]) -> Frame {
        Frame {
            frame_number: get_u32(b, 0),
            timestamp: f32::from_ne_bytes([b[4], b[5], b[6], b[7]]),
            event_count: get_u32(b, 8),
            event_start_index: get_u32(b, 12),
        }
    }
}

/// `ReplayEvent`. The `kind` is the C enum `ReplayEventType`.
#[derive(Clone, Copy)]
pub struct Event {
    frame_number: u32,
    kind: u32,
    entity_id: u32,
    data_size: u32,
    data: [u8; EVENT_DATA_LEN],
}

impl Event {
    fn to_bytes(self) -> [u8; EVENT_BYTES] {
        let mut out = [0u8; EVENT_BYTES];
        put_u32(&mut out, 0, self.frame_number);
        put_u32(&mut out, 4, self.kind);
        put_u32(&mut out, 8, self.entity_id);
        put_u32(&mut out, 12, self.data_size);
        out[16..].copy_from_slice(&self.data);
        out
    }

    fn from_bytes(b: &[u8]) -> Event {
        let mut data = [0u8; EVENT_DATA_LEN];
        data.copy_from_slice(&b[16..EVENT_BYTES]);
        Event {
            frame_number: get_u32(b, 0),
            kind: get_u32(b, 4),
            entity_id: get_u32(b, 8),
            data_size: get_u32(b, 12),
            data,
        }
    }
}

fn put_u32(out: &mut [u8], at: usize, value: u32) {
    out[at..at + 4].copy_from_slice(&value.to_ne_bytes());
}

fn get_u32(b: &[u8], at: usize) -> u32 {
    u32::from_ne_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

/// The C checksum over every event's bytes: rotate left by one, then xor.
fn checksum_events(events: &[Event]) -> u32 {
    events.iter().fold(0u32, |sum, event| {
        event
            .to_bytes()
            .iter()
            .fold(sum, |s, &b| s.rotate_left(1) ^ u32::from(b))
    })
}

/// The whole session. `Session::EMPTY` is what `memset` leaves.
struct Session {
    header: Header,
    frames: Vec<Frame>,
    events: Vec<Event>,
    is_recording: bool,
    is_playing: bool,
    current_frame: u32,
    playback_time: f32,
}

impl Session {
    const EMPTY: Session = Session {
        header: Header::ZERO,
        frames: Vec::new(),
        events: Vec::new(),
        is_recording: false,
        is_playing: false,
        current_frame: 0,
        playback_time: 0.0,
    };
}

static SESSION: Mutex<Session> = Mutex::new(Session::EMPTY);

fn lock() -> MutexGuard<'static, Session> {
    SESSION.lock().unwrap_or_else(|e| e.into_inner())
}

fn frame_count(st: &Session) -> u32 {
    st.frames.len() as u32
}

fn event_count(st: &Session) -> u32 {
    st.events.len() as u32
}

/// The bytes of a caller's C string, or `None` for NULL.
///
/// # Safety
///
/// `ptr` must be NULL or a NUL-terminated string.
unsafe fn c_bytes<'a>(ptr: *const c_char) -> Option<&'a [u8]> {
    if ptr.is_null() {
        None
    } else {
        // SAFETY: the caller guarantees a NUL-terminated string.
        Some(unsafe { CStr::from_ptr(ptr) }.to_bytes())
    }
}

/// `strncpy(dst, src, dst.len())`.
fn copy_c_string(dst: &mut [u8], src: &[u8]) {
    let len = src.len().min(dst.len());
    dst[..len].copy_from_slice(&src[..len]);
    dst[len..].fill(0);
}

fn buffer_bytes(buf: &[u8]) -> &[u8] {
    let len = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    &buf[..len]
}

fn cstring(bytes: &[u8]) -> CString {
    CString::new(bytes).unwrap_or_default()
}

/// `snprintf`: at most `out.len() - 1` bytes, then a NUL.
fn write_truncated(out: &mut [u8], text: &[u8]) {
    let n = text.len().min(out.len() - 1);
    out[..n].copy_from_slice(&text[..n]);
    out[n] = 0;
}

/// Logs one event as the C switch does.
fn process(event: &Event) {
    let entity = event.entity_id as core::ffi::c_int;
    let d = &event.data;
    match event.kind {
        0 => {
            let kind = get_u32(d, 0) as core::ffi::c_int;
            let value = get_u32(d, 4) as core::ffi::c_int;
            clog!(
                DEBUG,
                c"Replay input: entity %d, type %d, value %d",
                entity,
                kind,
                value
            );
        }
        3 => {
            let (x, y, z) = f32s(d);
            clog!(
                DEBUG,
                c"Replay position: entity %d, (%.2f, %.2f, %.2f)",
                entity,
                f64::from(x),
                f64::from(y),
                f64::from(z)
            );
        }
        4 => {
            let (pitch, yaw, roll) = f32s(d);
            clog!(
                DEBUG,
                c"Replay rotation: entity %d, (%.2f, %.2f, %.2f)",
                entity,
                f64::from(pitch),
                f64::from(yaw),
                f64::from(roll)
            );
        }
        1 => clog!(DEBUG, c"Replay entity spawn: %d", entity),
        2 => clog!(DEBUG, c"Replay entity destroy: %d", entity),
        5 => clog!(DEBUG, c"Replay state change: entity %d", entity),
        6 => clog!(DEBUG, c"Replay custom event: entity %d", entity),
        other => clog!(
            WARN,
            c"Unknown replay event type: %d",
            other as core::ffi::c_int
        ),
    }
}

fn f32s(d: &[u8]) -> (f32, f32, f32) {
    let f = |at: usize| f32::from_ne_bytes([d[at], d[at + 1], d[at + 2], d[at + 3]]);
    (f(0), f(4), f(8))
}

fn stop_recording(st: &mut Session) {
    st.header.checksum = checksum_events(&st.events);
    st.header.total_frames = frame_count(st);
    st.header.total_events = event_count(st);
    st.is_recording = false;
    clog!(
        INFO,
        c"Stopped replay recording: %d frames, %d events",
        frame_count(st) as core::ffi::c_int,
        event_count(st) as core::ffi::c_int
    );
}

fn stop_playback(st: &mut Session) {
    st.is_playing = false;
    st.current_frame = 0;
    st.playback_time = 0.0;
    clog!(INFO, c"Stopped replay playback");
}

/// Resets the session and logs the start of the system.
#[unsafe(no_mangle)]
pub extern "C" fn replay_init() -> bool {
    *lock() = Session::EMPTY;
    clog!(INFO, c"Replay system initialized");
    true
}

/// Stops any recording or playback, then clears the session.
#[unsafe(no_mangle)]
pub extern "C" fn replay_shutdown() {
    let mut st = lock();
    if st.is_recording {
        stop_recording(&mut st);
    }
    if st.is_playing {
        stop_playback(&mut st);
    }
    *st = Session::EMPTY;
    clog!(INFO, c"Replay system shutdown");
}

/// Starts a new recording with `map_name` (NULL allowed) and `game_mode`.
///
/// # Safety
///
/// `map_name` must be NULL or a NUL-terminated string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn replay_start_recording(map_name: *const c_char, game_mode: u32) -> bool {
    let mut st = lock();
    if st.is_recording || st.is_playing {
        clog!(ERROR, c"Replay system already active");
        return false;
    }
    // SAFETY: the caller guarantees NULL or a NUL-terminated string.
    let name = unsafe { c_bytes(map_name) };
    *st = Session::EMPTY;
    st.header.magic = REPLAY_MAGIC;
    st.header.version = REPLAY_VERSION;
    st.header.game_mode = game_mode;
    if let Some(name) = name {
        copy_c_string(&mut st.header.map_name[..MAP_NAME_LEN - 1], name);
    }
    st.is_recording = true;
    let shown = cstring(name.unwrap_or(&b"unknown"[..]));
    clog!(INFO, c"Started replay recording: %s", shown.as_ptr());
    true
}

/// Ends the recording and stores the checksum and counts in the header.
#[unsafe(no_mangle)]
pub extern "C" fn replay_stop_recording() {
    let mut st = lock();
    if !st.is_recording {
        return;
    }
    stop_recording(&mut st);
}

/// Starts playback of the loaded or recorded frames.
#[unsafe(no_mangle)]
pub extern "C" fn replay_start_playback() -> bool {
    let mut st = lock();
    if st.is_recording || st.is_playing {
        clog!(ERROR, c"Replay system already active");
        return false;
    }
    if st.frames.is_empty() {
        clog!(ERROR, c"No replay data to play");
        return false;
    }
    st.is_playing = true;
    st.current_frame = 0;
    st.playback_time = 0.0;
    clog!(
        INFO,
        c"Started replay playback: %d frames",
        frame_count(&st) as core::ffi::c_int
    );
    true
}

/// Ends playback.
#[unsafe(no_mangle)]
pub extern "C" fn replay_stop_playback() {
    let mut st = lock();
    if !st.is_playing {
        return;
    }
    stop_playback(&mut st);
}

/// Whether a recording is running.
#[unsafe(no_mangle)]
pub extern "C" fn replay_is_recording() -> bool {
    lock().is_recording
}

/// Whether playback is running.
#[unsafe(no_mangle)]
pub extern "C" fn replay_is_playing() -> bool {
    lock().is_playing
}

/// Adds a frame at `timestamp`, while recording and below the frame limit.
#[unsafe(no_mangle)]
pub extern "C" fn replay_add_frame(timestamp: f32) {
    let mut st = lock();
    if !st.is_recording || st.frames.len() >= MAX_FRAMES {
        return;
    }
    let frame = Frame {
        frame_number: st.frames.len() as u32,
        timestamp,
        event_count: 0,
        event_start_index: st.events.len() as u32,
    };
    st.frames.push(frame);
    st.current_frame = frame_count(&st);
}

/// Adds an event of `kind` for `entity_id`, with up to 256 bytes of data.
///
/// # Safety
///
/// `data` must be readable for `data_size` bytes when it is not NULL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn replay_add_event(
    kind: u32,
    entity_id: u32,
    data: *const c_void,
    data_size: u32,
) {
    let mut st = lock();
    if !st.is_recording || st.events.len() >= MAX_EVENTS {
        return;
    }
    if data_size as usize > EVENT_DATA_LEN {
        clog!(
            ERROR,
            c"Replay event data too large: %d bytes",
            data_size as core::ffi::c_int
        );
        return;
    }
    let mut event = Event {
        frame_number: frame_count(&st),
        kind,
        entity_id,
        data_size,
        data: [0; EVENT_DATA_LEN],
    };
    if !data.is_null() && data_size > 0 {
        // SAFETY: the caller guarantees `data_size` readable bytes.
        let bytes = unsafe { core::slice::from_raw_parts(data.cast::<u8>(), data_size as usize) };
        event.data[..bytes.len()].copy_from_slice(bytes);
    }
    st.events.push(event);
    if let Some(frame) = st.frames.last_mut() {
        frame.event_count += 1;
    }
}

/// Adds an input event: a type and a value.
#[unsafe(no_mangle)]
pub extern "C" fn replay_add_input_event(entity_id: u32, input_type: u32, input_value: u32) {
    let mut data = [0u8; 8];
    put_u32(&mut data, 0, input_type);
    put_u32(&mut data, 4, input_value);
    add_bytes(0, entity_id, &data);
}

/// Adds a position event.
#[unsafe(no_mangle)]
pub extern "C" fn replay_add_position_event(entity_id: u32, x: f32, y: f32, z: f32) {
    let mut data = [0u8; 12];
    data[0..4].copy_from_slice(&x.to_ne_bytes());
    data[4..8].copy_from_slice(&y.to_ne_bytes());
    data[8..12].copy_from_slice(&z.to_ne_bytes());
    add_bytes(3, entity_id, &data);
}

/// Adds a rotation event.
#[unsafe(no_mangle)]
pub extern "C" fn replay_add_rotation_event(entity_id: u32, pitch: f32, yaw: f32, roll: f32) {
    let mut data = [0u8; 12];
    data[0..4].copy_from_slice(&pitch.to_ne_bytes());
    data[4..8].copy_from_slice(&yaw.to_ne_bytes());
    data[8..12].copy_from_slice(&roll.to_ne_bytes());
    add_bytes(4, entity_id, &data);
}

/// Adds an event from a byte slice, as the typed helpers do.
fn add_bytes(kind: u32, entity_id: u32, data: &[u8]) {
    let mut st = lock();
    if !st.is_recording || st.events.len() >= MAX_EVENTS {
        return;
    }
    let mut event = Event {
        frame_number: frame_count(&st),
        kind,
        entity_id,
        data_size: data.len() as u32,
        data: [0; EVENT_DATA_LEN],
    };
    event.data[..data.len()].copy_from_slice(data);
    st.events.push(event);
    if let Some(frame) = st.frames.last_mut() {
        frame.event_count += 1;
    }
}

/// Advances playback by `delta_time` and processes the frames that are due.
#[unsafe(no_mangle)]
pub extern "C" fn replay_update(delta_time: f32) {
    let mut st = lock();
    if !st.is_playing {
        return;
    }
    st.playback_time += delta_time;
    while (st.current_frame as usize) < st.frames.len() {
        let frame = st.frames[st.current_frame as usize];
        if frame.timestamp > st.playback_time {
            break;
        }
        for i in 0..frame.event_count {
            let index = frame.event_start_index as usize + i as usize;
            if index >= st.events.len() {
                break;
            }
            process(&st.events[index]);
        }
        st.current_frame += 1;
    }
    if st.current_frame as usize >= st.frames.len() {
        stop_playback(&mut st);
    }
}

/// Processes one event: logs what the C switch logs.
///
/// # Safety
///
/// `event` must be NULL or point to a valid `Event`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn replay_process_event(event: *const Event) {
    if event.is_null() {
        return;
    }
    // SAFETY: the caller guarantees a valid event.
    process(unsafe { &*event });
}

/// Writes the session to `filename`.
///
/// # Safety
///
/// `filename` must be NULL or a NUL-terminated string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn replay_save(filename: *const c_char) -> bool {
    // SAFETY: the caller guarantees NULL or a NUL-terminated string.
    let name = unsafe { c_bytes(filename) };
    let st = lock();
    let name = match name {
        Some(name) if !st.is_recording => name,
        _ => {
            clog!(ERROR, c"Cannot save replay while recording");
            return false;
        }
    };
    let path = String::from_utf8_lossy(name).into_owned();
    let mut file = match File::create(&path) {
        Ok(file) => file,
        Err(_) => {
            let shown = cstring(name);
            clog!(ERROR, c"Failed to open replay file: %s", shown.as_ptr());
            return false;
        }
    };
    let shown = cstring(name);
    let header_ok = file.write_all(&st.header.to_bytes()).is_ok();
    if !header_ok {
        clog!(ERROR, c"Failed to write replay header");
        return false;
    }
    let frames: Vec<u8> = st.frames.iter().flat_map(|f| f.to_bytes()).collect();
    if file.write_all(&frames).is_err() {
        clog!(ERROR, c"Failed to write replay frames");
        return false;
    }
    let events: Vec<u8> = st.events.iter().flat_map(|e| e.to_bytes()).collect();
    if file.write_all(&events).is_err() {
        clog!(ERROR, c"Failed to write replay events");
        return false;
    }
    clog!(
        INFO,
        c"Replay saved to: %s (%d frames, %d events)",
        shown.as_ptr(),
        frame_count(&st) as core::ffi::c_int,
        event_count(&st) as core::ffi::c_int
    );
    true
}

/// Reads a replay file into the session.
///
/// # Safety
///
/// `filename` must be NULL or a NUL-terminated string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn replay_load(filename: *const c_char) -> bool {
    // SAFETY: the caller guarantees NULL or a NUL-terminated string.
    let Some(name) = (unsafe { c_bytes(filename) }) else {
        return false;
    };
    let mut st = lock();
    if st.is_recording || st.is_playing {
        clog!(ERROR, c"Cannot load replay while system is active");
        return false;
    }
    let path = String::from_utf8_lossy(name).into_owned();
    let shown = cstring(name);
    let mut file = match File::open(&path) {
        Ok(file) => file,
        Err(_) => {
            clog!(ERROR, c"Failed to open replay file: %s", shown.as_ptr());
            return false;
        }
    };
    let mut head = [0u8; HEADER_BYTES];
    if file.read_exact(&mut head).is_err() {
        clog!(ERROR, c"Failed to read replay header");
        return false;
    }
    let header = Header::from_bytes(&head);
    if header.magic != REPLAY_MAGIC
        || header.version != REPLAY_VERSION
        || header.total_frames as usize > MAX_FRAMES
        || header.total_events as usize > MAX_EVENTS
    {
        clog!(ERROR, c"Invalid replay file format");
        return false;
    }
    *st = Session::EMPTY;
    st.header = header;

    let mut frame_bytes = vec![0u8; header.total_frames as usize * FRAME_BYTES];
    if file.read_exact(&mut frame_bytes).is_err() {
        clog!(ERROR, c"Failed to read replay frames");
        return false;
    }
    let mut event_bytes = vec![0u8; header.total_events as usize * EVENT_BYTES];
    if file.read_exact(&mut event_bytes).is_err() {
        clog!(ERROR, c"Failed to read replay events");
        return false;
    }
    st.frames = frame_bytes
        .chunks_exact(FRAME_BYTES)
        .map(Frame::from_bytes)
        .collect();
    st.events = event_bytes
        .chunks_exact(EVENT_BYTES)
        .map(Event::from_bytes)
        .collect();
    clog!(
        INFO,
        c"Replay loaded from: %s (%d frames, %d events)",
        shown.as_ptr(),
        header.total_frames as core::ffi::c_int,
        header.total_events as core::ffi::c_int
    );
    true
}

/// A one-line summary of the loaded or recorded session.
///
/// # Safety
///
/// `out_info` must be writable for `max_length` bytes when it is not NULL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn replay_get_info(out_info: *mut c_char, max_length: u32) {
    if out_info.is_null() || max_length == 0 {
        return;
    }
    // SAFETY: the caller guarantees `max_length` writable bytes at `out_info`.
    let out =
        unsafe { core::slice::from_raw_parts_mut(out_info.cast::<u8>(), max_length as usize) };
    let st = lock();
    let text = if st.frames.is_empty() {
        b"No replay data".to_vec()
    } else {
        let duration = st.frames.last().map_or(0.0, |f| f.timestamp);
        format!(
            "Replay: {}, {} frames, {} events, {:.2}s duration, Mode: {}",
            String::from_utf8_lossy(buffer_bytes(&st.header.map_name)),
            frame_count(&st),
            event_count(&st),
            f64::from(duration),
            st.header.game_mode
        )
        .into_bytes()
    };
    write_truncated(out, &text);
}

/// The number of frames.
#[unsafe(no_mangle)]
pub extern "C" fn replay_get_frame_count() -> u32 {
    frame_count(&lock())
}

/// The number of events.
#[unsafe(no_mangle)]
pub extern "C" fn replay_get_event_count() -> u32 {
    event_count(&lock())
}

/// The timestamp of the last frame, or 0 with no frames.
#[unsafe(no_mangle)]
pub extern "C" fn replay_get_duration() -> f32 {
    lock().frames.last().map_or(0.0, |f| f.timestamp)
}

fn seek_to_frame(st: &mut Session, frame: u32) {
    if !st.is_playing || frame as usize >= st.frames.len() {
        return;
    }
    st.current_frame = frame;
    st.playback_time = st.frames[frame as usize].timestamp;
}

/// Jumps playback to `frame_number`.
#[unsafe(no_mangle)]
pub extern "C" fn replay_seek_to_frame(frame_number: u32) {
    let mut st = lock();
    seek_to_frame(&mut st, frame_number);
}

/// Jumps playback to the first frame at or after `timestamp`.
#[unsafe(no_mangle)]
pub extern "C" fn replay_seek_to_time(timestamp: f32) {
    let mut st = lock();
    if !st.is_playing {
        return;
    }
    let found = st.frames.iter().position(|f| f.timestamp >= timestamp);
    if let Some(i) = found {
        seek_to_frame(&mut st, i as u32);
    }
}
