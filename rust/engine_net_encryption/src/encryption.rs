//! Port of `src/engine/network/security/encryption.c`.
//!
//! NOT SECURE: XOR with a 32-byte key, an additive "hash", and keys from a
//! linear congruential generator seeded with `time(NULL)`. Kept as is so
//! data written by the C code still decodes and hashes still verify.
//!
//! Behaviour kept from the C code:
//! - There is one player key, whatever the player id: the key lookup returns
//!   the first key, and makes it on first use.
//! - The generator's seed survives `encryption_shutdown` / `encryption_init`.
//! - Encrypted output is lowercase hex, cut to whole bytes that fit.
//! - Hex pairs decode with C `strtol(.., 16)`, so odd input (`"g1"`, `" f"`,
//!   `"-1"`) decodes as in C; a trailing odd character is dropped.
//!
//! Where the C code has undefined behaviour, the port refuses instead:
//! - `encryption_hash_password` with an empty salt (C divides by zero);
//! - `encryption_hash_password` / `encryption_generate_salt` with an output
//!   smaller than 65 bytes (C writes the terminator at index 64 anyway);
//! - `encryption_decrypt_player_data` with an empty string (C reads past the
//!   string) decodes nothing, and with an output too small for the decoded
//!   bytes (C overruns it) decodes only what fits.

use crate::c::{self, clog};
use core::ffi::{c_char, c_ulonglong};
use core::ptr;
use std::sync::{Mutex, MutexGuard, PoisonError};

/// `AES_KEY_SIZE / 8`: the XOR key length.
const KEY_BYTES: usize = 256 / 8;
/// `IV_SIZE`.
const IV_SIZE: usize = 16;
/// `SALT_SIZE`.
const SALT_SIZE: usize = 32;
/// `HASH_SIZE * 2 + 1`: a hex hash or salt and its terminator.
const HEX_OUT: usize = 32 * 2 + 1;
/// `MAX_ENCRYPTED_DATA_SIZE`.
const MAX_DATA: usize = 4096;

/// `EncryptionKey`.
#[derive(Clone, Copy, Default)]
struct Key {
    data: [u8; KEY_BYTES],
    iv: [u8; IV_SIZE],
    created_time: u64,
    expires_time: u64,
    is_valid: bool,
}

/// `SecureStorage`. The C array of player keys only ever holds one key.
#[derive(Clone, Copy, Default)]
struct Storage {
    master_key: Key,
    player_key: Option<Key>,
    key_rotation_interval_ms: u64,
    last_rotation_time: u64,
    encryptions_performed: u32,
    decryptions_performed: u32,
    key_rotations: u32,
}

/// The storage and the generator seed (`static uint32_t seed` in C).
struct State {
    storage: Storage,
    seed: u32,
}

static STATE: Mutex<State> = Mutex::new(State {
    storage: Storage {
        master_key: Key {
            data: [0; KEY_BYTES],
            iv: [0; IV_SIZE],
            created_time: 0,
            expires_time: 0,
            is_valid: false,
        },
        player_key: None,
        key_rotation_interval_ms: 0,
        last_rotation_time: 0,
        encryptions_performed: 0,
        decryptions_performed: 0,
        key_rotations: 0,
    },
    seed: 0,
});

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(PoisonError::into_inner)
}

fn now_ms() -> u64 {
    // SAFETY: the engine clock takes no arguments.
    unsafe { c::get_current_time_ms() }
}

impl State {
    /// `generate_random_bytes`.
    fn random_bytes(&mut self, out: &mut [u8]) {
        if self.seed == 0 {
            self.seed = c::time_now();
        }
        for b in out {
            self.seed = self.seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            *b = (self.seed >> 24) as u8;
        }
    }

    /// New random key bytes and times (the body shared by key creation and
    /// the rotations).
    fn refresh(&mut self, key: &mut Key) {
        self.random_bytes(&mut key.data);
        self.random_bytes(&mut key.iv);
        key.created_time = now_ms();
        key.expires_time = key
            .created_time
            .wrapping_add(self.storage.key_rotation_interval_ms);
        key.is_valid = true;
    }

    /// `find_or_create_player_key`: the first key, made on first use.
    fn player_key(&mut self) -> Key {
        if let Some(key) = self.storage.player_key {
            return key;
        }
        let mut key = Key::default();
        self.refresh(&mut key);
        self.storage.player_key = Some(key);
        key
    }

    /// `encryption_rotate_player_key`.
    fn rotate_player_key(&mut self, player_id: u64) {
        let mut key = self.player_key();
        self.refresh(&mut key);
        self.storage.player_key = Some(key);
        self.storage.key_rotations = self.storage.key_rotations.wrapping_add(1);
        clog!(
            INFO,
            c"Rotated encryption key for player %llu",
            player_id as c_ulonglong
        );
    }
}

/// `strlen` of a C string.
///
/// # Safety
/// `s` is a NUL-terminated string.
unsafe fn c_str_len(s: *const c_char) -> usize {
    // SAFETY: the caller's contract.
    unsafe { core::ffi::CStr::from_ptr(s) }.to_bytes().len()
}

const HEX: &[u8; 16] = b"0123456789abcdef";

/// `snprintf(out, 3, "%02x", byte)` without the terminator.
fn hex_pair(byte: u8) -> [u8; 2] {
    [HEX[usize::from(byte >> 4)], HEX[usize::from(byte & 15)]]
}

/// `bool encryption_init(uint64_t key_rotation_interval_ms)`.
#[unsafe(no_mangle)]
pub extern "C" fn encryption_init(key_rotation_interval_ms: u64) -> bool {
    let mut st = state();
    st.storage = Storage::default();
    let mut master = Key::default();
    st.random_bytes(&mut master.data);
    st.random_bytes(&mut master.iv);
    master.created_time = now_ms();
    master.expires_time = master.created_time.wrapping_add(key_rotation_interval_ms);
    master.is_valid = true;
    st.storage.master_key = master;
    st.storage.key_rotation_interval_ms = key_rotation_interval_ms;
    st.storage.last_rotation_time = now_ms();
    clog!(
        WARN,
        c"Encryption is demo-grade (XOR, additive hash, LCG keys): not a security control"
    );
    clog!(
        INFO,
        c"Encryption system initialized with key rotation interval %llu ms",
        key_rotation_interval_ms as c_ulonglong
    );
    true
}

/// `void encryption_shutdown(void)`.
#[unsafe(no_mangle)]
pub extern "C" fn encryption_shutdown() {
    state().storage = Storage::default();
    clog!(
        INFO,
        c"Encryption system shutdown and sensitive data cleared"
    );
}

/// `bool encryption_encrypt_player_data(uint64_t player_id, const char *data,
/// char *encrypted_output, size_t output_size)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn encryption_encrypt_player_data(
    player_id: u64,
    data: *const c_char,
    encrypted_output: *mut c_char,
    output_size: usize,
) -> bool {
    if data.is_null() || encrypted_output.is_null() || output_size == 0 {
        return false;
    }
    // SAFETY: `data` is a C string.
    let data_len = unsafe { c_str_len(data) };
    if data_len >= MAX_DATA {
        clog!(ERROR, c"Data too large for encryption: %zu bytes", data_len);
        return false;
    }
    // SAFETY: `data_len` bytes before the terminator.
    let input = unsafe { core::slice::from_raw_parts(data.cast::<u8>(), data_len) };

    let mut st = state();
    let mut key = st.player_key();
    if !key.is_valid {
        clog!(
            ERROR,
            c"Failed to get encryption key for player %llu",
            player_id as c_ulonglong
        );
        return false;
    }
    if now_ms() >= key.expires_time {
        st.rotate_player_key(player_id);
        key = st.player_key();
    }

    // SAFETY: the caller's buffer holds `output_size` bytes.
    let out =
        unsafe { core::slice::from_raw_parts_mut(encrypted_output.cast::<u8>(), output_size) };
    let mut encoded_len = 0;
    for (i, &b) in input.iter().enumerate() {
        if encoded_len >= output_size - 1 {
            break;
        }
        if encoded_len + 3 < output_size {
            let pair = hex_pair(b ^ key.data[i % KEY_BYTES]);
            out[encoded_len..encoded_len + 2].copy_from_slice(&pair);
            encoded_len += 2;
        }
    }
    out[encoded_len] = 0;

    st.storage.encryptions_performed = st.storage.encryptions_performed.wrapping_add(1);
    clog!(
        DEBUG,
        c"Encrypted %zu bytes for player %llu",
        data_len,
        player_id as c_ulonglong
    );
    true
}

/// `bool encryption_decrypt_player_data(uint64_t player_id,
/// const char *encrypted_data, char *decrypted_output, size_t output_size)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn encryption_decrypt_player_data(
    player_id: u64,
    encrypted_data: *const c_char,
    decrypted_output: *mut c_char,
    output_size: usize,
) -> bool {
    if encrypted_data.is_null() || decrypted_output.is_null() || output_size == 0 {
        return false;
    }
    // SAFETY: `encrypted_data` is a C string.
    let encrypted_len = unsafe { c_str_len(encrypted_data) };
    if encrypted_len >= MAX_DATA * 2 {
        clog!(ERROR, c"Encrypted data too large: %zu bytes", encrypted_len);
        return false;
    }
    // SAFETY: `encrypted_len` bytes before the terminator.
    let input = unsafe { core::slice::from_raw_parts(encrypted_data.cast::<u8>(), encrypted_len) };

    let mut st = state();
    let key = st.player_key();
    if !key.is_valid {
        clog!(
            ERROR,
            c"Failed to get decryption key for player %llu",
            player_id as c_ulonglong
        );
        return false;
    }

    // SAFETY: the caller's buffer holds `output_size` bytes.
    let out =
        unsafe { core::slice::from_raw_parts_mut(decrypted_output.cast::<u8>(), output_size) };
    // C writes every decoded byte and the terminator whatever `output_size`
    // is; here only what fits.
    let room = output_size - 1;
    let mut decoded_len = 0;
    for pair in input.chunks_exact(2) {
        if decoded_len >= MAX_DATA || decoded_len >= room {
            break;
        }
        let text = [pair[0] as c_char, pair[1] as c_char, 0];
        // SAFETY: a NUL-terminated two-character string.
        let byte = unsafe { c::strtol(text.as_ptr(), ptr::null_mut(), 16) } as u8;
        out[decoded_len] = byte ^ key.data[decoded_len % KEY_BYTES];
        decoded_len += 1;
    }
    out[decoded_len] = 0;

    st.storage.decryptions_performed = st.storage.decryptions_performed.wrapping_add(1);
    clog!(
        DEBUG,
        c"Decrypted %zu bytes for player %llu",
        decoded_len,
        player_id as c_ulonglong
    );
    true
}

/// The 32-byte hex hash of `password` with `salt`; `None` for an empty salt.
fn hash_hex(password: &[u8], salt: &[u8]) -> Option<[u8; HEX_OUT]> {
    if salt.is_empty() {
        return None;
    }
    let mut salt_bytes = [0u8; SALT_SIZE];
    for (i, s) in salt_bytes.iter_mut().enumerate() {
        *s = salt[i % salt.len()];
    }
    // derive_key_from_password: `hash += password[j] + salt[i]` in C wraps to
    // a byte, so the signedness of `char` does not change the result.
    let mut out = [0u8; HEX_OUT];
    for i in 0..KEY_BYTES {
        let s = salt_bytes[i % SALT_SIZE];
        let mut hash = 0u8;
        for &p in password {
            hash = hash.wrapping_add(p).wrapping_add(s);
        }
        out[i * 2..i * 2 + 2].copy_from_slice(&hex_pair(hash ^ s));
    }
    Some(out)
}

/// `bool encryption_hash_password(const char *password, const char *salt,
/// char *hash_output, size_t output_size)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn encryption_hash_password(
    password: *const c_char,
    salt: *const c_char,
    hash_output: *mut c_char,
    output_size: usize,
) -> bool {
    if password.is_null() || salt.is_null() || hash_output.is_null() || output_size == 0 {
        return false;
    }
    if output_size < HEX_OUT {
        return false;
    }
    // SAFETY: both are C strings.
    let (password, salt) = unsafe {
        (
            core::ffi::CStr::from_ptr(password).to_bytes(),
            core::ffi::CStr::from_ptr(salt).to_bytes(),
        )
    };
    let Some(hex) = hash_hex(password, salt) else {
        return false;
    };
    // SAFETY: the caller's buffer holds at least `HEX_OUT` bytes.
    unsafe { ptr::copy_nonoverlapping(hex.as_ptr(), hash_output.cast::<u8>(), HEX_OUT) };
    true
}

/// `bool encryption_verify_password(const char *password,
/// const char *stored_hash, const char *salt)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn encryption_verify_password(
    password: *const c_char,
    stored_hash: *const c_char,
    salt: *const c_char,
) -> bool {
    if password.is_null() || stored_hash.is_null() || salt.is_null() {
        return false;
    }
    // SAFETY: all three are C strings.
    let (password, stored, salt) = unsafe {
        (
            core::ffi::CStr::from_ptr(password).to_bytes(),
            core::ffi::CStr::from_ptr(stored_hash).to_bytes(),
            core::ffi::CStr::from_ptr(salt).to_bytes(),
        )
    };
    match hash_hex(password, salt) {
        Some(hex) => &hex[..HEX_OUT - 1] == stored,
        None => false,
    }
}

/// `bool encryption_generate_salt(char *salt_output, size_t output_size)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn encryption_generate_salt(
    salt_output: *mut c_char,
    output_size: usize,
) -> bool {
    if salt_output.is_null() || output_size == 0 || output_size < HEX_OUT {
        return false;
    }
    let mut bytes = [0u8; SALT_SIZE];
    state().random_bytes(&mut bytes);
    let mut hex = [0u8; HEX_OUT];
    for (i, &b) in bytes.iter().enumerate() {
        hex[i * 2..i * 2 + 2].copy_from_slice(&hex_pair(b));
    }
    // SAFETY: the caller's buffer holds at least `HEX_OUT` bytes.
    unsafe { ptr::copy_nonoverlapping(hex.as_ptr(), salt_output.cast::<u8>(), HEX_OUT) };
    true
}

/// `bool encryption_rotate_player_key(uint64_t player_id)`.
#[unsafe(no_mangle)]
pub extern "C" fn encryption_rotate_player_key(player_id: u64) -> bool {
    state().rotate_player_key(player_id);
    true
}

/// `bool encryption_rotate_master_key(void)`.
#[unsafe(no_mangle)]
pub extern "C" fn encryption_rotate_master_key() -> bool {
    let mut st = state();
    let mut master = st.storage.master_key;
    st.refresh(&mut master);
    st.storage.master_key = master;
    st.storage.last_rotation_time = now_ms();
    st.storage.key_rotations = st.storage.key_rotations.wrapping_add(1);
    clog!(INFO, c"Rotated master encryption key");
    true
}

/// `void encryption_get_statistics(uint32_t *encryptions,
/// uint32_t *decryptions, uint32_t *key_rotations)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn encryption_get_statistics(
    encryptions: *mut u32,
    decryptions: *mut u32,
    key_rotations: *mut u32,
) {
    let s = state().storage;
    // SAFETY: each non-null pointer is a writable `uint32_t`.
    unsafe {
        if !encryptions.is_null() {
            *encryptions = s.encryptions_performed;
        }
        if !decryptions.is_null() {
            *decryptions = s.decryptions_performed;
        }
        if !key_rotations.is_null() {
            *key_rotations = s.key_rotations;
        }
    }
}

/// `bool encryption_should_rotate_keys(void)`.
#[unsafe(no_mangle)]
pub extern "C" fn encryption_should_rotate_keys() -> bool {
    let s = state().storage;
    now_ms().wrapping_sub(s.last_rotation_time) >= s.key_rotation_interval_ms
}

/// `void encryption_update_key_rotation_interval(uint64_t interval_ms)`.
#[unsafe(no_mangle)]
pub extern "C" fn encryption_update_key_rotation_interval(interval_ms: u64) {
    state().storage.key_rotation_interval_ms = interval_ms;
    clog!(
        INFO,
        c"Updated key rotation interval to %llu ms",
        interval_ms as c_ulonglong
    );
}

#[cfg(test)]
mod tests;
