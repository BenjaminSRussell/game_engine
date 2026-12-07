//! The save slots: one file per slot, `save_slot_<n>.sav` in the working
//! directory. The state is process-wide, as in C, and sits behind a mutex.

use core::ffi::{c_char, c_int, c_void};
use core::ptr;
use std::ffi::{CStr, CString};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::sync::{Mutex, MutexGuard};

use crate::c::clog;

const SAVE_VERSION: u32 = 1;
const SAVE_MAGIC: [u8; 8] = *b"VFGMSAVE";
const MAX_SAVE_SLOTS: u32 = 10;
const SAVE_BUFFER_SIZE: u32 = 1024 * 1024;
const HEADER_SIZE: usize = 28;
const TIME_FORMAT: &CStr = c"%Y-%m-%d %H:%M:%S";

unsafe extern "C" {
    fn time(t: *mut i64) -> i64;
    fn localtime(t: *const i64) -> *mut c_void;
    fn strftime(s: *mut c_char, max: usize, format: *const c_char, tm: *const c_void) -> usize;
}

/// `SaveHeader`: 8 magic bytes, then five native-endian words (28 bytes).
#[derive(Clone, Copy)]
pub(crate) struct Header {
    magic: [u8; 8],
    version: u32,
    timestamp: u32,
    checksum: u32,
    compressed_size: u32,
    uncompressed_size: u32,
}

impl Header {
    const ZERO: Header = Header {
        magic: [0; 8],
        version: 0,
        timestamp: 0,
        checksum: 0,
        compressed_size: 0,
        uncompressed_size: 0,
    };

    pub(crate) fn to_bytes(self) -> [u8; HEADER_SIZE] {
        let mut out = [0u8; HEADER_SIZE];
        out[0..8].copy_from_slice(&self.magic);
        out[8..12].copy_from_slice(&self.version.to_ne_bytes());
        out[12..16].copy_from_slice(&self.timestamp.to_ne_bytes());
        out[16..20].copy_from_slice(&self.checksum.to_ne_bytes());
        out[20..24].copy_from_slice(&self.compressed_size.to_ne_bytes());
        out[24..28].copy_from_slice(&self.uncompressed_size.to_ne_bytes());
        out
    }

    pub(crate) fn from_bytes(b: &[u8; HEADER_SIZE]) -> Header {
        let word = |at: usize| u32::from_ne_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]);
        let mut magic = [0u8; 8];
        magic.copy_from_slice(&b[0..8]);
        Header {
            magic,
            version: word(8),
            timestamp: word(12),
            checksum: word(16),
            compressed_size: word(20),
            uncompressed_size: word(24),
        }
    }

    /// The magic and version checks every C reader applies.
    pub(crate) fn is_current(&self) -> bool {
        self.magic == SAVE_MAGIC && self.version == SAVE_VERSION
    }
}

/// `SaveSlot`. An empty filename is what C leaves after `memset`; writes
/// to such a slot fail, as they do in C.
struct Slot {
    filename: String,
    header: Header,
    is_valid: bool,
}

impl Slot {
    const EMPTY: Slot = Slot {
        filename: String::new(),
        header: Header::ZERO,
        is_valid: false,
    };
}

struct State {
    slots: [Slot; MAX_SAVE_SLOTS as usize],
}

const EMPTY_STATE: State = State {
    slots: [Slot::EMPTY; MAX_SAVE_SLOTS as usize],
};

static STATE: Mutex<State> = Mutex::new(EMPTY_STATE);
static NAME_BUFFER: Mutex<[u8; 64]> = Mutex::new([0; 64]);
static CLOCK: Mutex<Option<unsafe extern "C" fn() -> i64>> = Mutex::new(None);

fn lock<T>(m: &'static Mutex<T>) -> MutexGuard<'static, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The injected clock, or `time(NULL)`.
fn now() -> i64 {
    let injected = *lock(&CLOCK);
    match injected {
        // SAFETY: the caller of `save_set_clock` promised a valid function.
        Some(clock) => unsafe { clock() },
        // SAFETY: a null pointer asks `time` for the current time only.
        None => unsafe { time(ptr::null_mut()) },
    }
}

/// The C checksum: rotate left by one, then xor each byte.
pub(crate) fn checksum(data: &[u8]) -> u32 {
    data.iter()
        .fold(0u32, |sum, &b| sum.rotate_left(1) ^ u32::from(b))
}

/// `strftime(... "%Y-%m-%d %H:%M:%S", localtime(&t))` into `buf`. Returns the
/// length written, or 0 when the time cannot be formatted.
pub(crate) fn format_time(timestamp: u32, buf: &mut [u8; 64]) -> usize {
    let t = i64::from(timestamp);
    // SAFETY: `t` outlives the call, and the returned `tm` is read straight away.
    let tm = unsafe { localtime(&t) };
    if tm.is_null() {
        buf[0] = 0;
        return 0;
    }
    // SAFETY: `buf` is 64 writable bytes, and `tm` came from `localtime`.
    let n = unsafe { strftime(buf.as_mut_ptr().cast(), buf.len(), TIME_FORMAT.as_ptr(), tm) };
    if n == 0 || n >= buf.len() {
        buf[0] = 0;
        return 0;
    }
    buf[n] = 0;
    n
}

fn valid_count(st: &State) -> u32 {
    st.slots.iter().filter(|s| s.is_valid).count() as u32
}

fn valid_slot(st: &State, slot: u32) -> Option<usize> {
    if slot >= MAX_SAVE_SLOTS {
        return None;
    }
    let i = slot as usize;
    st.slots[i].is_valid.then_some(i)
}

fn read_header(file: &mut File) -> Option<Header> {
    let mut buf = [0u8; HEADER_SIZE];
    file.read_exact(&mut buf).ok()?;
    Some(Header::from_bytes(&buf))
}

/// The payload, or `None` when it is empty or short, as C's `fread` of zero
/// items or a short read is a failure there.
fn read_payload(file: &mut File, len: u32) -> Option<Vec<u8>> {
    if len == 0 {
        return None;
    }
    let mut data = vec![0u8; len as usize];
    file.read_exact(&mut data).ok()?;
    Some(data)
}

/// Copies `src` to `dst` in 4 KiB pieces. A failed write stops the copy.
fn copy_stream(src: &mut File, dst: &mut File) -> bool {
    let mut buf = [0u8; 4096];
    loop {
        match src.read(&mut buf) {
            Ok(0) | Err(_) => return true,
            Ok(n) => {
                if dst.write_all(&buf[..n]).is_err() {
                    return false;
                }
            }
        }
    }
}

fn cstring(text: &str) -> CString {
    CString::new(text).unwrap_or_default()
}

/// `snprintf`: at most `out.len() - 1` bytes, then a NUL.
fn write_truncated(out: &mut [u8], text: &str) {
    let n = text.len().min(out.len() - 1);
    out[..n].copy_from_slice(&text.as_bytes()[..n]);
    out[n] = 0;
}

fn init_state(st: &mut State) -> bool {
    *st = EMPTY_STATE;
    for (i, slot) in st.slots.iter_mut().enumerate() {
        slot.filename = format!("save_slot_{i}.sav");
        if let Ok(mut file) = File::open(&slot.filename) {
            if let Some(header) = read_header(&mut file) {
                slot.header = header;
                slot.is_valid = header.is_current();
            }
        }
    }
    clog!(
        INFO,
        c"Save system initialized, found %d valid save slots",
        valid_count(st) as c_int
    );
    true
}

fn delete_slot(st: &mut State, i: usize) -> bool {
    match fs::remove_file(&st.slots[i].filename) {
        Ok(()) => {
            st.slots[i] = Slot::EMPTY;
            clog!(INFO, c"Save slot %d deleted", i as c_int);
            true
        }
        Err(_) => {
            clog!(ERROR, c"Failed to delete save slot %d", i as c_int);
            false
        }
    }
}

fn verify_slot(st: &mut State, i: usize) -> bool {
    if !st.slots[i].is_valid {
        return false;
    }
    let mut file = match File::open(&st.slots[i].filename) {
        Ok(file) => file,
        Err(_) => {
            st.slots[i].is_valid = false;
            return false;
        }
    };
    let valid = match read_header(&mut file) {
        Some(h) if h.is_current() && h.uncompressed_size <= SAVE_BUFFER_SIZE => {
            read_payload(&mut file, h.uncompressed_size)
                .is_some_and(|payload| checksum(&payload) == h.checksum)
        }
        _ => false,
    };
    if !valid {
        st.slots[i].is_valid = false;
        clog!(WARN, c"Save slot %d verification failed", i as c_int);
    }
    valid
}

/// Creates the slot table from the files in the working directory and reports
/// how many valid slots were found.
#[unsafe(no_mangle)]
pub extern "C" fn save_init() -> bool {
    let mut st = lock(&STATE);
    init_state(&mut st)
}

/// Clears the slot table. The files stay on disk.
#[unsafe(no_mangle)]
pub extern "C" fn save_shutdown() {
    let mut st = lock(&STATE);
    *st = EMPTY_STATE;
    clog!(INFO, c"Save system shutdown");
}

/// The number of valid slots.
#[unsafe(no_mangle)]
pub extern "C" fn save_get_slot_count() -> u32 {
    valid_count(&lock(&STATE))
}

/// Whether `slot` holds a valid save.
#[unsafe(no_mangle)]
pub extern "C" fn save_slot_exists(slot: u32) -> bool {
    valid_slot(&lock(&STATE), slot).is_some()
}

/// The slot's timestamp as `YYYY-MM-DD HH:MM:SS` local time, or NULL for an
/// empty slot. The string lives in a static buffer, as in C.
#[unsafe(no_mangle)]
pub extern "C" fn save_get_slot_name(slot: u32) -> *const c_char {
    let st = lock(&STATE);
    let Some(i) = valid_slot(&st, slot) else {
        return ptr::null();
    };
    let timestamp = st.slots[i].header.timestamp;
    let mut buffer = lock(&NAME_BUFFER);
    format_time(timestamp, &mut buffer);
    buffer.as_ptr().cast()
}

/// The slot's timestamp, or 0 for an empty slot.
#[unsafe(no_mangle)]
pub extern "C" fn save_get_slot_timestamp(slot: u32) -> u32 {
    let st = lock(&STATE);
    valid_slot(&st, slot).map_or(0, |i| st.slots[i].header.timestamp)
}

/// Writes `size` bytes at `data` to `slot`, with a header stamped by the clock.
///
/// # Safety
///
/// `data` must be readable for `size` bytes when it is not NULL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn save_game(slot: u32, data: *const c_void, size: u32) -> bool {
    if slot >= MAX_SAVE_SLOTS || data.is_null() || size == 0 || size > SAVE_BUFFER_SIZE {
        clog!(ERROR, c"Invalid save parameters");
        return false;
    }
    // SAFETY: the caller guarantees `size` readable bytes at `data`.
    let payload = unsafe { core::slice::from_raw_parts(data.cast::<u8>(), size as usize) };
    let header = Header {
        magic: SAVE_MAGIC,
        version: SAVE_VERSION,
        timestamp: now() as u32,
        checksum: checksum(payload),
        compressed_size: size,
        uncompressed_size: size,
    };
    let i = slot as usize;
    let mut st = lock(&STATE);
    let name = st.slots[i].filename.clone();
    let mut file = match File::create(&name) {
        Ok(file) => file,
        Err(_) => {
            let shown = cstring(&name);
            clog!(ERROR, c"Failed to open save file: %s", shown.as_ptr());
            return false;
        }
    };
    let written = file.write_all(&header.to_bytes()).is_ok() && file.write_all(payload).is_ok();
    if written {
        st.slots[i].header = header;
        st.slots[i].is_valid = true;
        clog!(
            INFO,
            c"Game saved to slot %d (%d bytes)",
            slot as c_int,
            size as c_int
        );
        true
    } else {
        clog!(ERROR, c"Failed to write save file");
        false
    }
}

/// Reads `slot` into `out_data`, which holds `max_size` bytes, and sets
/// `*out_size` to the payload length.
///
/// # Safety
///
/// `out_data` must be writable for `max_size` bytes when it is not NULL.
/// `out_size` must be NULL or writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn load_game(
    slot: u32,
    out_data: *mut c_void,
    max_size: u32,
    out_size: *mut u32,
) -> bool {
    let st = lock(&STATE);
    let i = match valid_slot(&st, slot) {
        Some(i) if !out_data.is_null() => i,
        _ => {
            clog!(ERROR, c"Invalid load parameters");
            return false;
        }
    };
    let name = st.slots[i].filename.clone();
    let mut file = match File::open(&name) {
        Ok(file) => file,
        Err(_) => {
            let shown = cstring(&name);
            clog!(ERROR, c"Failed to open save file: %s", shown.as_ptr());
            return false;
        }
    };
    let Some(header) = read_header(&mut file) else {
        clog!(ERROR, c"Failed to read save header");
        return false;
    };
    // The buffer check is new: C would overflow its 1 MiB buffer for a larger
    // payload. Such a header is now rejected as invalid.
    if !(header.is_current()
        && header.uncompressed_size <= max_size
        && header.uncompressed_size <= SAVE_BUFFER_SIZE)
    {
        clog!(ERROR, c"Invalid save file header");
        return false;
    }
    let Some(payload) = read_payload(&mut file, header.uncompressed_size) else {
        clog!(ERROR, c"Failed to read save data");
        return false;
    };
    if checksum(&payload) != header.checksum {
        clog!(ERROR, c"Save file checksum mismatch");
        return false;
    }
    // SAFETY: `payload` fits in `max_size`, and the caller guarantees
    // `out_data` is writable for that many bytes.
    unsafe {
        ptr::copy_nonoverlapping(payload.as_ptr(), out_data.cast::<u8>(), payload.len());
        if !out_size.is_null() {
            *out_size = header.uncompressed_size;
        }
    }
    clog!(
        INFO,
        c"Game loaded from slot %d (%d bytes)",
        slot as c_int,
        header.uncompressed_size as c_int
    );
    true
}

/// Deletes the file of `slot` and clears the slot, its name included.
#[unsafe(no_mangle)]
pub extern "C" fn delete_save(slot: u32) -> bool {
    if slot >= MAX_SAVE_SLOTS {
        clog!(ERROR, c"Invalid save slot: %d", slot as c_int);
        return false;
    }
    let mut st = lock(&STATE);
    delete_slot(&mut st, slot as usize)
}

/// Copies the slot's file to `filename`.
///
/// # Safety
///
/// `filename` must be a NUL-terminated string when it is not NULL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn save_export(slot: u32, filename: *const c_char) -> bool {
    let st = lock(&STATE);
    let i = match valid_slot(&st, slot) {
        Some(i) if !filename.is_null() => i,
        _ => return false,
    };
    // SAFETY: the caller guarantees a NUL-terminated string.
    let dest = unsafe { CStr::from_ptr(filename) }
        .to_string_lossy()
        .into_owned();
    let (Ok(mut src), Ok(mut dst)) = (File::open(&st.slots[i].filename), File::create(&dest))
    else {
        return false;
    };
    let success = copy_stream(&mut src, &mut dst);
    let shown = cstring(&dest);
    if success {
        clog!(INFO, c"Save exported to: %s", shown.as_ptr());
    } else {
        clog!(ERROR, c"Failed to export save");
    }
    success
}

/// Copies `filename` into `slot` after checking that it holds a save of the
/// current version.
///
/// # Safety
///
/// `filename` must be a NUL-terminated string when it is not NULL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn save_import(filename: *const c_char, slot: u32) -> bool {
    if filename.is_null() || slot >= MAX_SAVE_SLOTS {
        return false;
    }
    // SAFETY: the caller guarantees a NUL-terminated string.
    let source = unsafe { CStr::from_ptr(filename) }
        .to_string_lossy()
        .into_owned();
    let shown = cstring(&source);
    let header = match File::open(&source) {
        Ok(mut file) => read_header(&mut file).filter(Header::is_current),
        Err(_) => {
            clog!(ERROR, c"Failed to open import file: %s", shown.as_ptr());
            return false;
        }
    };
    let Some(header) = header else {
        clog!(ERROR, c"Invalid save file format");
        return false;
    };
    let mut st = lock(&STATE);
    let i = slot as usize;
    let (Ok(mut src), Ok(mut dst)) = (File::open(&source), File::create(&st.slots[i].filename))
    else {
        return false;
    };
    let success = copy_stream(&mut src, &mut dst);
    if success {
        st.slots[i].header = header;
        st.slots[i].is_valid = true;
        clog!(
            INFO,
            c"Save imported to slot %d from: %s",
            slot as c_int,
            shown.as_ptr()
        );
    } else {
        clog!(ERROR, c"Failed to import save");
    }
    success
}

/// A one-line description of `slot`, written with `snprintf` semantics.
///
/// # Safety
///
/// `out_info` must be writable for `info_size` bytes when it is not NULL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn save_get_info(slot: u32, out_info: *mut c_char, info_size: u32) {
    if out_info.is_null() || info_size == 0 {
        return;
    }
    // SAFETY: the caller guarantees `info_size` writable bytes at `out_info`.
    let out = unsafe { core::slice::from_raw_parts_mut(out_info.cast::<u8>(), info_size as usize) };
    let st = lock(&STATE);
    let text = match valid_slot(&st, slot) {
        None => format!("Slot {slot}: Empty"),
        Some(i) => {
            let header = st.slots[i].header;
            let mut time_buf = [0u8; 64];
            let n = format_time(header.timestamp, &mut time_buf);
            format!(
                "Slot {slot}: {} ({} bytes, v{})",
                String::from_utf8_lossy(&time_buf[..n]),
                header.uncompressed_size,
                header.version
            )
        }
    };
    write_truncated(out, &text);
}

/// Rereads the slot and checks its checksum. A bad slot is marked invalid.
#[unsafe(no_mangle)]
pub extern "C" fn save_verify(slot: u32) -> bool {
    let mut st = lock(&STATE);
    match valid_slot(&st, slot) {
        Some(i) => verify_slot(&mut st, i),
        None => false,
    }
}

/// Deletes every slot that fails verification, then reports completion.
#[unsafe(no_mangle)]
pub extern "C" fn save_cleanup() {
    let mut st = lock(&STATE);
    for i in 0..MAX_SAVE_SLOTS as usize {
        if !verify_slot(&mut st, i) {
            delete_slot(&mut st, i);
        }
    }
    clog!(INFO, c"Save cleanup completed");
}

/// Sets the clock used for save timestamps. NULL restores `time(NULL)`.
#[unsafe(no_mangle)]
pub extern "C" fn save_set_clock(clock: Option<unsafe extern "C" fn() -> i64>) {
    *lock(&CLOCK) = clock;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checksum_matches_the_c_rotate_and_xor() {
        assert_eq!(checksum(&[]), 0);
        assert_eq!(checksum(&[1]), 1);
        // Byte 0x80 rotates to 0x100 after the second step.
        assert_eq!(checksum(&[0x80, 0]), 0x100);
    }

    #[test]
    fn header_round_trips_through_its_28_bytes() {
        let header = Header {
            magic: SAVE_MAGIC,
            version: SAVE_VERSION,
            timestamp: 1_700_000_000,
            checksum: 0xDEAD_BEEF,
            compressed_size: 12,
            uncompressed_size: 12,
        };
        let back = Header::from_bytes(&header.to_bytes());
        assert!(back.is_current());
        assert_eq!(back.timestamp, header.timestamp);
        assert_eq!(back.checksum, header.checksum);
        assert_eq!(back.compressed_size, 12);
        assert_eq!(back.uncompressed_size, 12);
    }

    #[test]
    fn format_time_writes_the_c_layout() {
        let mut buf = [0u8; 64];
        // "YYYY-MM-DD HH:MM:SS" is 19 characters.
        assert_eq!(format_time(1_700_000_000, &mut buf), 19);
        assert_eq!(buf[4], b'-');
        assert_eq!(buf[19], 0);
    }

    #[test]
    fn write_truncated_leaves_room_for_the_nul() {
        let mut out = [0xFFu8; 5];
        write_truncated(&mut out, "Slot 1: Empty");
        assert_eq!(&out, b"Slot\0");
    }
}
