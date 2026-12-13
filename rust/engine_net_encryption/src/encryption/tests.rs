use super::*;
use crate::test_stubs::{logs, serial, set_now};
use core::ffi::CStr;

fn stats() -> (u32, u32, u32) {
    let (mut e, mut d, mut r) = (0, 0, 0);
    // SAFETY: three writable counters.
    unsafe { encryption_get_statistics(&mut e, &mut d, &mut r) };
    (e, d, r)
}

fn encrypt_for(player: u64, data: &CStr, size: usize) -> Option<String> {
    let mut out = vec![0x55u8; size.max(1)];
    // SAFETY: a C string and a buffer of `size` bytes.
    let ok = unsafe {
        encryption_encrypt_player_data(player, data.as_ptr(), out.as_mut_ptr().cast(), size)
    };
    ok.then(|| {
        CStr::from_bytes_until_nul(&out)
            .unwrap()
            .to_str()
            .unwrap()
            .to_owned()
    })
}

fn encrypt(data: &CStr, size: usize) -> Option<String> {
    encrypt_for(7, data, size)
}

fn decrypt_for(player: u64, record: &str, size: usize) -> Option<Vec<u8>> {
    let input = std::ffi::CString::new(record).unwrap();
    let mut out = vec![0x55u8; size];
    // SAFETY: a C string and a buffer of `size` bytes.
    let ok = unsafe {
        encryption_decrypt_player_data(player, input.as_ptr(), out.as_mut_ptr().cast(), size)
    };
    ok.then(|| {
        CStr::from_bytes_until_nul(&out)
            .unwrap()
            .to_bytes()
            .to_vec()
    })
}

fn decrypt(record: &str, size: usize) -> Option<Vec<u8>> {
    decrypt_for(7, record, size)
}

fn hash(password: &CStr, salt: &CStr) -> Option<String> {
    let mut out = [0u8; 80];
    // SAFETY: two C strings and an 80-byte buffer.
    let ok = unsafe {
        encryption_hash_password(
            password.as_ptr(),
            salt.as_ptr(),
            out.as_mut_ptr().cast(),
            80,
        )
    };
    ok.then(|| {
        CStr::from_bytes_until_nul(&out)
            .unwrap()
            .to_str()
            .unwrap()
            .to_owned()
    })
}

fn verify(password: &CStr, stored: &str, salt: &CStr) -> bool {
    let stored = std::ffi::CString::new(stored).unwrap();
    // SAFETY: C strings.
    unsafe { encryption_verify_password(password.as_ptr(), stored.as_ptr(), salt.as_ptr()) }
}

/// What the C code wrote: lowercase hex of the data XORed with the
/// (legacy) player key.
fn legacy_record(data: &[u8]) -> String {
    let key = state().player_key().data;
    data.iter()
        .enumerate()
        .map(|(i, &b)| format!("{:02x}", b ^ key[i % KEY_BYTES]))
        .collect()
}

fn is_legacy(record: &str) -> bool {
    let record = std::ffi::CString::new(record).unwrap();
    // SAFETY: a C string.
    unsafe { encryption_player_data_is_legacy(record.as_ptr()) }
}

/// Flips one bit of the hex digit at `at`, keeping it a hex digit.
fn flip(record: &str, at: usize) -> String {
    let mut b = record.as_bytes().to_vec();
    b[at] = if b[at] == b'0' { b'1' } else { b'0' };
    String::from_utf8(b).unwrap()
}

#[test]
fn v2_round_trip_and_stats() {
    let _g = serial();
    set_now(1_000_000);
    assert!(encryption_init(3_600_000));
    let (warn, info) = (logs(3), logs(2));
    let text = c"player inventory: sword=1";
    let record = encrypt(text, 256).unwrap();
    assert!(record.starts_with("GEPD2:"));
    assert_eq!(record.len() + 1, player_data_record_size(25));
    assert!(
        record[6..]
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    );
    assert!(!is_legacy(&record));
    assert_eq!(decrypt(&record, 256).unwrap(), text.to_bytes());
    // Uppercase hex is accepted too.
    let upper = format!("GEPD2:{}", record[6..].to_ascii_uppercase());
    assert_eq!(decrypt(&upper, 256).unwrap(), text.to_bytes());
    // A fresh nonce every time: the same data never gives the same record.
    let again = encrypt(text, 256).unwrap();
    assert_ne!(again, record);
    assert_eq!(decrypt(&again, 256).unwrap(), text.to_bytes());
    // Empty data round-trips.
    let empty = encrypt(c"", 64).unwrap();
    assert_eq!(empty.len() + 1, player_data_record_size(0));
    assert_eq!(decrypt(&empty, 1).unwrap(), b"");
    assert_eq!(stats(), (3, 4, 0));
    assert_eq!((logs(3), logs(2)), (warn, info));
    encryption_shutdown();
    assert_eq!(stats(), (0, 0, 0));
}

#[test]
fn v2_rejects_tampering_and_the_wrong_player() {
    let _g = serial();
    set_now(1_000_000);
    encryption_init(3_600_000);
    let record = encrypt(c"gold=1000", 128).unwrap();
    let errors = logs(4);
    // Nonce, ciphertext and tag bytes: every region is authenticated.
    let body = record.len() - 6;
    for at in [
        6,
        6 + 23,
        6 + 24,
        6 + 24 + 17,
        record.len() - 1,
        6 + body / 2,
    ] {
        assert!(decrypt(&flip(&record, at), 128).is_none(), "flip at {at}");
    }
    // Another player's key (HKDF per player id) does not open it.
    assert!(decrypt_for(8, &record, 128).is_none());
    // Truncated, odd length, non-hex, too short, unknown version.
    assert!(decrypt(&record[..record.len() - 2], 128).is_none());
    assert!(decrypt(&record[..record.len() - 1], 128).is_none());
    assert!(decrypt(&format!("{}zz", &record[..record.len() - 2]), 128).is_none());
    assert!(decrypt("GEPD2:00", 128).is_none());
    assert!(decrypt(&record.replacen("GEPD2:", "GEPD3:", 1), 128).is_none());
    assert!(decrypt("GEPD", 128).is_none());
    assert_eq!(logs(4), errors + 13);
    // A failed decryption leaves an empty string and is not counted.
    let mut out = [0x55u8; 16];
    let tampered = std::ffi::CString::new(flip(&record, 10)).unwrap();
    // SAFETY: a C string and a 16-byte buffer.
    assert!(!unsafe {
        encryption_decrypt_player_data(7, tampered.as_ptr(), out.as_mut_ptr().cast(), 16)
    });
    assert_eq!(out[0], 0);
    assert_eq!(stats(), (1, 0, 0));
    assert_eq!(decrypt(&record, 128).unwrap(), b"gold=1000");
}

#[test]
fn v2_buffers_must_hold_the_whole_record() {
    let _g = serial();
    set_now(1_000_000);
    encryption_init(3_600_000);
    let need = player_data_record_size(6);
    assert!(encrypt(c"abcdef", need - 1).is_none());
    assert!(encrypt(c"abcdef", 1).is_none());
    assert!(encrypt(c"x", 0).is_none());
    let record = encrypt(c"abcdef", need).unwrap();
    assert_eq!(record.len(), need - 1);
    assert!(decrypt(&record, 6).is_none());
    assert_eq!(decrypt(&record, 7).unwrap(), b"abcdef");
    // The largest input still fits, and decrypts.
    let big = std::ffi::CString::new(vec![b'a'; MAX_DATA - 1]).unwrap();
    let record = encrypt(&big, player_data_record_size(MAX_DATA - 1)).unwrap();
    assert_eq!(decrypt(&record, MAX_DATA).unwrap().len(), MAX_DATA - 1);
    let too_big = std::ffi::CString::new(vec![b'a'; MAX_DATA]).unwrap();
    let errors = logs(4);
    assert!(encrypt(&too_big, 20_000).is_none());
    assert_eq!(logs(4), errors + 1);
    assert_eq!(stats().0, 2);
}

#[test]
fn legacy_records_still_read_and_migrate() {
    let _g = serial();
    set_now(1_000_000);
    encryption_init(3_600_000);
    let legacy = legacy_record(b"level=12;xp=3400");
    assert!(is_legacy(&legacy));
    let warn = logs(3);
    assert_eq!(decrypt(&legacy, 64).unwrap(), b"level=12;xp=3400");
    assert_eq!(logs(3), warn + 1);
    // C's decoding quirks: a trailing odd character is dropped, and the
    // output is cut to the buffer.
    assert_eq!(decrypt(&format!("{legacy}f"), 64).unwrap().len(), 16);
    assert_eq!(decrypt(&legacy, 4).unwrap(), b"lev");
    assert_eq!(decrypt("", 4).unwrap().len(), 0);
    // Migration: read either format, write v2.
    let mut out = vec![0u8; 256];
    let input = std::ffi::CString::new(legacy.clone()).unwrap();
    // SAFETY: a C string and a 256-byte buffer.
    assert!(unsafe {
        encryption_migrate_player_data(7, input.as_ptr(), out.as_mut_ptr().cast(), 256)
    });
    let migrated = CStr::from_bytes_until_nul(&out)
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();
    assert!(migrated.starts_with("GEPD2:"));
    assert!(!is_legacy(&migrated));
    assert_eq!(decrypt(&migrated, 64).unwrap(), b"level=12;xp=3400");
    // A v2 record migrates to a fresh v2 record of the same data.
    let input = std::ffi::CString::new(migrated.clone()).unwrap();
    // SAFETY: as above.
    assert!(unsafe {
        encryption_migrate_player_data(7, input.as_ptr(), out.as_mut_ptr().cast(), 256)
    });
    let again = CStr::from_bytes_until_nul(&out)
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();
    assert_ne!(again, migrated);
    assert_eq!(decrypt(&again, 64).unwrap(), b"level=12;xp=3400");
    // Tampered v2 data does not migrate.
    let input = std::ffi::CString::new(flip(&migrated, 20)).unwrap();
    // SAFETY: as above.
    assert!(!unsafe {
        encryption_migrate_player_data(7, input.as_ptr(), out.as_mut_ptr().cast(), 256)
    });
    assert!(!is_legacy(""));
}

#[test]
fn passwords_use_argon2id() {
    let _g = serial();
    let h = hash(c"hunter2", c"salty").unwrap();
    assert_eq!(h.len(), 64);
    assert!(
        h.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    );
    assert_eq!(hash(c"hunter2", c"salty").unwrap(), h);
    assert_ne!(hash(c"hunter3", c"salty").unwrap(), h);
    assert_ne!(hash(c"hunter2", c"salty2").unwrap(), h);
    // Short salts and empty passwords work; an empty salt is refused.
    assert_eq!(hash(c"", c"a").unwrap().len(), 64);
    assert!(hash(c"x", c"").is_none());
    // Not the legacy formula.
    assert_ne!(hash(c"A", c"a").unwrap(), "c3".repeat(32));
    assert!(verify(c"hunter2", &h, c"salty"));
    assert!(!verify(c"hunter3", &h, c"salty"));
    assert!(!verify(c"hunter2", &h, c"salt"));
    assert!(!verify(c"hunter2", &h[..63], c"salty"));
    assert!(!verify(c"hunter2", &h.to_ascii_uppercase(), c"salty"));
    let mut small = [0u8; 64];
    // SAFETY: a 64-byte buffer, refused before any write.
    assert!(!unsafe {
        encryption_hash_password(c"x".as_ptr(), c"y".as_ptr(), small.as_mut_ptr().cast(), 64)
    });
}

#[test]
fn legacy_password_hashes_still_verify_with_a_warning() {
    let _g = serial();
    // The C formula, kept for verification only.
    assert_eq!(
        &hash_hex(b"", b"ab").unwrap()[..64],
        "6162".repeat(16).as_bytes()
    );
    assert_eq!(
        &hash_hex(b"A", b"a").unwrap()[..64],
        "c3".repeat(32).as_bytes()
    );
    assert_eq!(
        &hash_hex(b"\xff\xff", b"\x01").unwrap()[..64],
        "01".repeat(32).as_bytes()
    );
    let legacy = String::from_utf8(hash_hex(b"hunter2", b"salty").unwrap()[..64].to_vec()).unwrap();
    let warn = logs(3);
    assert!(verify(c"hunter2", &legacy, c"salty"));
    assert_eq!(logs(3), warn + 1);
    assert!(!verify(c"hunter3", &legacy, c"salty"));
    assert_eq!(logs(3), warn + 1);
}

#[test]
fn salts_come_from_the_os_and_the_legacy_generator_still_advances() {
    let _g = serial();
    let mut a = [0u8; 65];
    let mut b = [0u8; 65];
    let seed = state().seed;
    // SAFETY: 65-byte buffers.
    unsafe {
        assert!(encryption_generate_salt(a.as_mut_ptr().cast(), 65));
        assert!(encryption_generate_salt(b.as_mut_ptr().cast(), 65));
        assert!(!encryption_generate_salt(b.as_mut_ptr().cast(), 64));
    }
    assert_eq!(a[64], 0);
    assert!(
        a[..64]
            .iter()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
    );
    assert_ne!(a, b);
    assert_ne!(state().seed, seed);
}

#[test]
fn rotation_makes_old_records_unreadable() {
    let _g = serial();
    set_now(5_000);
    encryption_init(1_000);
    let before = encrypt(c"same text", 128).unwrap();
    assert_eq!(decrypt(&before, 64).unwrap(), b"same text");
    assert_eq!(stats().2, 0);
    // Expiry rotates the key on the next save.
    set_now(6_000);
    let after = encrypt(c"same text", 128).unwrap();
    assert_eq!(stats().2, 1);
    assert!(decrypt(&before, 64).is_none());
    assert_eq!(decrypt(&after, 64).unwrap(), b"same text");
    assert!(encryption_should_rotate_keys());
    // The master key is not used for player data.
    assert!(encryption_rotate_master_key());
    assert_eq!(decrypt(&after, 64).unwrap(), b"same text");
    assert!(!encryption_should_rotate_keys());
    encryption_update_key_rotation_interval(0);
    assert!(encryption_should_rotate_keys());
    assert!(encryption_rotate_player_key(99));
    assert!(decrypt(&after, 64).is_none());
    assert_eq!(stats().2, 3);
    // Time going backwards wraps, as the u64 subtraction does in C.
    encryption_update_key_rotation_interval(u64::MAX - 10_000);
    set_now(0);
    assert!(encryption_should_rotate_keys());
}

#[test]
fn null_arguments() {
    let _g = serial();
    let mut buf = [0u8; 80];
    // SAFETY: every pointer is null or valid.
    unsafe {
        assert!(!encryption_encrypt_player_data(
            1,
            ptr::null(),
            buf.as_mut_ptr().cast(),
            80
        ));
        assert!(!encryption_encrypt_player_data(
            1,
            c"a".as_ptr(),
            ptr::null_mut(),
            80
        ));
        assert!(!encryption_decrypt_player_data(
            1,
            ptr::null(),
            buf.as_mut_ptr().cast(),
            80
        ));
        assert!(!encryption_decrypt_player_data(
            1,
            c"aa".as_ptr(),
            buf.as_mut_ptr().cast(),
            0
        ));
        assert!(!encryption_hash_password(
            ptr::null(),
            c"s".as_ptr(),
            buf.as_mut_ptr().cast(),
            80
        ));
        assert!(!encryption_verify_password(
            c"a".as_ptr(),
            ptr::null(),
            c"s".as_ptr()
        ));
        assert!(!encryption_generate_salt(ptr::null_mut(), 80));
        assert!(!encryption_player_data_is_legacy(ptr::null()));
        assert!(!encryption_migrate_player_data(
            1,
            ptr::null(),
            buf.as_mut_ptr().cast(),
            80
        ));
        assert!(!encryption_migrate_player_data(
            1,
            c"aa".as_ptr(),
            buf.as_mut_ptr().cast(),
            0
        ));
        encryption_get_statistics(ptr::null_mut(), ptr::null_mut(), ptr::null_mut());
    }
}
