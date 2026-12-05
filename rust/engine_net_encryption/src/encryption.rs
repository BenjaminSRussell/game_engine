//! Secure player-data storage. It started as a port of
//! `src/engine/network/security/encryption.c` and replaces that file's
//! demo-grade cryptography.
//!
//! # Player data, format v2
//! `encryption_encrypt_player_data` writes
//! `"GEPD2:" + hex(nonce[12] || ciphertext || tag[16])`. That is a
//! `"GEPD"` magic, the version `'2'` and a `':'`, then ChaCha20-Poly1305
//! (RustCrypto `chacha20poly1305`) under a random 96-bit nonce from the
//! operating system.
//! - **Key.** HKDF-SHA256 derives it from a 256-bit OS-random secret and
//!   the player id, so every player has a different key. HKDF fits because
//!   the input is a uniformly random key, not a password.
//! - **Additional data.** The header and the little-endian player id are
//!   authenticated with the ciphertext. Changed bytes, a different player id
//!   or a rotated key all make decryption fail.
//! - **Output size.** The output must hold the whole record or the call
//!   fails. C cut the hex to fit, which an authenticated format cannot do.
//!
//! # Legacy (v1) player data
//! The C code wrote bare lowercase hex of the data XORed with a 32-byte key
//! from a `time(NULL)`-seeded LCG. Anything without the `"GEPD"` magic is
//! read that way, so data written by the C code still decodes.
//! - The legacy key schedule is kept only for that purpose. The LCG still
//!   advances where C advanced it, but no new data is ever written with it.
//! - Every save writes v2, so loading and saving migrates a record.
//!   `encryption_migrate_player_data` does both in one call.
//!
//! # Passwords
//! `encryption_hash_password` is Argon2id (RustCrypto `argon2`: 19 MiB,
//! 2 passes, 1 lane, OWASP's minimum). It hashes the password with
//! SHA-256 of the salt string, which gives a 32-byte salt for any salt
//! length, and writes 32 bytes as 64 hex characters.
//! - `encryption_verify_password` compares in constant time.
//! - It also accepts a hash in the legacy additive format and logs a warning
//!   each time, so accounts made by the C code can still log in and be
//!   re-hashed.
//! - Salts come from the operating system's generator.
//!
//! Behaviour kept from the C code:
//! - There is one player key, whatever the player id: the key lookup returns
//!   the first key, and makes it on first use. Rotating it (by hand or on
//!   expiry) makes every player's earlier data unreadable, as in C.
//! - Keys live in memory only, as in C.
//! - The generator's seed survives `encryption_shutdown` / `encryption_init`.
//! - Legacy hex pairs decode with C `strtol(.., 16)`, so odd input (`"g1"`,
//!   `" f"`, `"-1"`) decodes as in C; a trailing odd character is dropped.
//!
//! Where the C code has undefined behaviour, the port refuses instead:
//! - `encryption_hash_password` with an empty salt (C divides by zero);
//! - `encryption_hash_password` / `encryption_generate_salt` with an output
//!   smaller than 65 bytes (C writes the terminator at index 64 anyway);
//! - `encryption_decrypt_player_data` with an empty string (C reads past the
//!   string) decodes nothing, and with an output too small for the decoded
//!   bytes (C overruns it) decodes only what fits.

use crate::c::{self, clog};
use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::aead::{AeadInPlace, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Nonce};
use core::ffi::{c_char, c_ulonglong};
use core::ptr;
use hkdf::Hkdf;
use sha2::{Digest, Sha256};
use std::sync::{Mutex, MutexGuard, PoisonError};
use subtle::ConstantTimeEq;
use zeroize::{Zeroize, Zeroizing};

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

/// The v2 player-data header: magic `GEPD`, version `2`, separator.
pub const PLAYER_DATA_HEADER: &[u8; 6] = b"GEPD2:";
/// The magic every versioned record starts with; legacy hex never does.
const MAGIC: &[u8; 4] = b"GEPD";
/// ChaCha20-Poly1305 nonce length.
const NONCE_BYTES: usize = 12;
/// Poly1305 tag length.
const TAG_BYTES: usize = 16;
/// HKDF salt (domain separation) for player-data keys.
const HKDF_SALT: &[u8] = b"game_engine/player-data";
/// Domain prefix for the SHA-256 that turns a salt string into Argon2 salt.
const PASSWORD_SALT_DOMAIN: &[u8] = b"game_engine/password-salt/v1";
/// Argon2id memory cost in KiB (19 MiB).
const ARGON2_M_KIB: u32 = 19 * 1024;
/// Argon2id passes.
const ARGON2_T: u32 = 2;

/// The length of the v2 record (and its terminator) for `data_len` bytes.
#[must_use]
pub const fn player_data_record_size(data_len: usize) -> usize {
    PLAYER_DATA_HEADER.len() + 2 * (NONCE_BYTES + data_len + TAG_BYTES) + 1
}

/// `EncryptionKey`, plus the OS-random secret v2 keys are derived from.
#[derive(Clone, Copy, Default)]
struct Key {
    /// The legacy XOR key (from the LCG); used only to read v1 data.
    data: [u8; KEY_BYTES],
    /// The v2 secret (from the OS); HKDF input for per-player keys.
    secret: [u8; KEY_BYTES],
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
            secret: [0; KEY_BYTES],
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
    /// the rotations). The key is invalid if the OS generator fails.
    fn refresh(&mut self, key: &mut Key) {
        self.random_bytes(&mut key.data);
        self.random_bytes(&mut key.iv);
        key.secret.zeroize();
        let have_secret = getrandom::getrandom(&mut key.secret).is_ok();
        key.created_time = now_ms();
        key.expires_time = key
            .created_time
            .wrapping_add(self.storage.key_rotation_interval_ms);
        key.is_valid = have_secret;
        if !have_secret {
            clog!(ERROR, c"The operating system random generator failed");
        }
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

/// Strict hex decoding (either case, even length) for v2 records.
fn hex_decode(text: &[u8]) -> Option<Vec<u8>> {
    fn nibble(c: u8) -> Option<u8> {
        match c {
            b'0'..=b'9' => Some(c - b'0'),
            b'a'..=b'f' => Some(c - b'a' + 10),
            b'A'..=b'F' => Some(c - b'A' + 10),
            _ => None,
        }
    }
    if text.len() % 2 != 0 {
        return None;
    }
    text.chunks_exact(2)
        .map(|p| Some(nibble(p[0])? << 4 | nibble(p[1])?))
        .collect()
}

/// Wipes a key's secret material.
fn wipe(key: &mut Key) {
    key.data.zeroize();
    key.secret.zeroize();
    key.iv.zeroize();
}

/// Wipes every key in the storage.
fn wipe_storage(storage: &mut Storage) {
    wipe(&mut storage.master_key);
    if let Some(key) = storage.player_key.as_mut() {
        wipe(key);
    }
}

/// HKDF-SHA256(secret, player id) -> the player's ChaCha20-Poly1305 key.
fn player_data_cipher(secret: &[u8; KEY_BYTES], player_id: u64) -> ChaCha20Poly1305 {
    let hk = Hkdf::<Sha256>::new(Some(HKDF_SALT), secret);
    let mut info = [0u8; 20];
    info[..12].copy_from_slice(b"v2/player-id");
    info[12..].copy_from_slice(&player_id.to_le_bytes());
    let mut okm = Zeroizing::new([0u8; 32]);
    // 32 bytes is far below HKDF-SHA256's 8160-byte limit.
    hk.expand(&info, okm.as_mut())
        .expect("32 bytes is a valid HKDF-SHA256 output length");
    ChaCha20Poly1305::new(okm.as_ref().into())
}

/// The data authenticated with a v2 record: the header and the player id.
fn player_data_aad(player_id: u64) -> [u8; 14] {
    let mut aad = [0u8; 14];
    aad[..6].copy_from_slice(PLAYER_DATA_HEADER);
    aad[6..].copy_from_slice(&player_id.to_le_bytes());
    aad
}

/// `bool encryption_init(uint64_t key_rotation_interval_ms)`.
#[unsafe(no_mangle)]
pub extern "C" fn encryption_init(key_rotation_interval_ms: u64) -> bool {
    let mut st = state();
    wipe_storage(&mut st.storage);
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
        INFO,
        c"Player data: ChaCha20-Poly1305 (format v2, HKDF-SHA256 keys); passwords: Argon2id"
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
    let mut st = state();
    wipe_storage(&mut st.storage);
    st.storage = Storage::default();
    drop(st);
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
    out[0] = 0;
    let needed = player_data_record_size(data_len);
    if output_size < needed {
        clog!(
            ERROR,
            c"Output buffer too small for encrypted player data: %zu < %zu bytes",
            output_size,
            needed
        );
        return false;
    }
    let mut nonce = [0u8; NONCE_BYTES];
    if getrandom::getrandom(&mut nonce).is_err() {
        clog!(ERROR, c"The operating system random generator failed");
        return false;
    }
    let mut sealed = Zeroizing::new(Vec::with_capacity(data_len + TAG_BYTES));
    sealed.extend_from_slice(input);
    let cipher = player_data_cipher(&key.secret, player_id);
    if cipher
        .encrypt_in_place(
            Nonce::from_slice(&nonce),
            &player_data_aad(player_id),
            &mut *sealed,
        )
        .is_err()
    {
        clog!(ERROR, c"Player data encryption failed");
        return false;
    }
    let header = PLAYER_DATA_HEADER.len();
    out[..header].copy_from_slice(PLAYER_DATA_HEADER);
    let mut at = header;
    for &b in nonce.iter().chain(sealed.iter()) {
        out[at..at + 2].copy_from_slice(&hex_pair(b));
        at += 2;
    }
    out[at] = 0;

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
    // SAFETY: `encrypted_len` bytes before the terminator.
    let input = unsafe { core::slice::from_raw_parts(encrypted_data.cast::<u8>(), encrypted_len) };
    let versioned = input.starts_with(MAGIC);
    let limit = if versioned {
        player_data_record_size(MAX_DATA - 1)
    } else {
        MAX_DATA * 2
    };
    if encrypted_len >= limit {
        clog!(ERROR, c"Encrypted data too large: %zu bytes", encrypted_len);
        return false;
    }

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
    if versioned {
        let Some(len) = open_v2(player_id, input, &key, out) else {
            return false;
        };
        st.storage.decryptions_performed = st.storage.decryptions_performed.wrapping_add(1);
        clog!(
            DEBUG,
            c"Decrypted %zu bytes for player %llu",
            len,
            player_id as c_ulonglong
        );
        return true;
    }
    clog!(
        WARN,
        c"Read legacy (XOR) player data for player %llu; save it again to migrate it to format v2",
        player_id as c_ulonglong
    );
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

/// Opens a v2 record into `out` (always NUL-terminated); the plaintext
/// length, or `None` after logging why.
fn open_v2(player_id: u64, input: &[u8], key: &Key, out: &mut [u8]) -> Option<usize> {
    out[0] = 0;
    if !input.starts_with(PLAYER_DATA_HEADER) {
        clog!(ERROR, c"Unsupported player data format version");
        return None;
    }
    let body = hex_decode(&input[PLAYER_DATA_HEADER.len()..]).map(Zeroizing::new);
    let Some(mut body) = body.filter(|b| b.len() >= NONCE_BYTES + TAG_BYTES) else {
        clog!(ERROR, c"Malformed player data record");
        return None;
    };
    let mut sealed = Zeroizing::new(body.split_off(NONCE_BYTES));
    let cipher = player_data_cipher(&key.secret, player_id);
    if cipher
        .decrypt_in_place(
            Nonce::from_slice(&body),
            &player_data_aad(player_id),
            &mut *sealed,
        )
        .is_err()
    {
        clog!(
            ERROR,
            c"Player data failed authentication for player %llu",
            player_id as c_ulonglong
        );
        return None;
    }
    if sealed.len() >= out.len() {
        clog!(
            ERROR,
            c"Output buffer too small for decrypted player data: %zu bytes",
            out.len()
        );
        return None;
    }
    out[..sealed.len()].copy_from_slice(&sealed);
    out[sealed.len()] = 0;
    Some(sealed.len())
}

/// `bool encryption_player_data_is_legacy(const char *encrypted_data)`: true
/// for a non-empty record without the versioned header (C's XOR format).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn encryption_player_data_is_legacy(encrypted_data: *const c_char) -> bool {
    if encrypted_data.is_null() {
        return false;
    }
    // SAFETY: a C string.
    let data = unsafe { core::ffi::CStr::from_ptr(encrypted_data) }.to_bytes();
    !data.is_empty() && !data.starts_with(MAGIC)
}

/// `bool encryption_migrate_player_data(uint64_t player_id,
/// const char *encrypted_data, char *migrated_output, size_t output_size)`:
/// decrypts a record in either format and writes it again as v2.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn encryption_migrate_player_data(
    player_id: u64,
    encrypted_data: *const c_char,
    migrated_output: *mut c_char,
    output_size: usize,
) -> bool {
    if encrypted_data.is_null() || migrated_output.is_null() || output_size == 0 {
        return false;
    }
    let mut plain = Zeroizing::new([0u8; MAX_DATA + 1]);
    // SAFETY: the caller's contract, and a buffer of `MAX_DATA + 1` bytes.
    unsafe {
        encryption_decrypt_player_data(
            player_id,
            encrypted_data,
            plain.as_mut_ptr().cast(),
            plain.len(),
        ) && encryption_encrypt_player_data(
            player_id,
            plain.as_ptr().cast(),
            migrated_output,
            output_size,
        )
    }
}

/// Argon2id of `password` with SHA-256(domain || `salt`), as 64 hex
/// characters and a NUL; `None` for an empty salt.
fn argon2_hex(password: &[u8], salt: &[u8]) -> Option<Zeroizing<[u8; HEX_OUT]>> {
    if salt.is_empty() {
        return None;
    }
    let salt32 = Sha256::new_with_prefix(PASSWORD_SALT_DOMAIN)
        .chain_update(salt)
        .finalize();
    let params = Params::new(ARGON2_M_KIB, ARGON2_T, 1, Some(32)).ok()?;
    let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut raw = Zeroizing::new([0u8; 32]);
    argon
        .hash_password_into(password, &salt32, raw.as_mut())
        .ok()?;
    let mut out = Zeroizing::new([0u8; HEX_OUT]);
    for (i, &b) in raw.iter().enumerate() {
        out[i * 2..i * 2 + 2].copy_from_slice(&hex_pair(b));
    }
    Some(out)
}

/// The legacy 32-byte additive hex hash of `password` with `salt` (C's
/// `derive_key_from_password`); `None` for an empty salt. Only verified,
/// never written.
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
    let Some(hex) = argon2_hex(password, salt) else {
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
    let Some(hex) = argon2_hex(password, salt) else {
        return false;
    };
    if bool::from(hex[..HEX_OUT - 1].ct_eq(stored)) {
        return true;
    }
    let legacy = hash_hex(password, salt).map(Zeroizing::new);
    if legacy.is_some_and(|l| bool::from(l[..HEX_OUT - 1].ct_eq(stored))) {
        clog!(
            WARN,
            c"Verified a legacy (additive) password hash; hash the password again to upgrade it"
        );
        return true;
    }
    false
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
    // The legacy generator still advances, as in C, so the legacy key
    // schedule (used to read v1 data) stays the C one; its bytes are unused.
    let mut bytes = [0u8; SALT_SIZE];
    state().random_bytes(&mut bytes);
    if getrandom::getrandom(&mut bytes).is_err() {
        clog!(ERROR, c"The operating system random generator failed");
        return false;
    }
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
