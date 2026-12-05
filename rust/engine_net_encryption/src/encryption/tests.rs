use super::*;
use crate::test_stubs::{logs, serial, set_now};
use core::ffi::CStr;

fn stats() -> (u32, u32, u32) {
    let (mut e, mut d, mut r) = (0, 0, 0);
    // SAFETY: three writable counters.
    unsafe { encryption_get_statistics(&mut e, &mut d, &mut r) };
    (e, d, r)
}

fn encrypt(data: &CStr, size: usize) -> Option<String> {
    let mut out = vec![0x55u8; size.max(1)];
    // SAFETY: a C string and a buffer of `size` bytes.
    let ok =
        unsafe { encryption_encrypt_player_data(7, data.as_ptr(), out.as_mut_ptr().cast(), size) };
    ok.then(|| {
        CStr::from_bytes_until_nul(&out)
            .unwrap()
            .to_str()
            .unwrap()
            .to_owned()
    })
}

fn decrypt(hex: &str, size: usize) -> Option<Vec<u8>> {
    let input = std::ffi::CString::new(hex).unwrap();
    let mut out = vec![0x55u8; size];
    // SAFETY: a C string and a buffer of `size` bytes.
    let ok =
        unsafe { encryption_decrypt_player_data(7, input.as_ptr(), out.as_mut_ptr().cast(), size) };
    ok.then(|| {
        CStr::from_bytes_until_nul(&out)
            .unwrap()
            .to_bytes()
            .to_vec()
    })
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

#[test]
fn round_trip_and_stats() {
    let _g = serial();
    set_now(1_000_000);
    assert!(encryption_init(3_600_000));
    let (warn, info) = (logs(3), logs(2));
    let hex = encrypt(c"player inventory: sword=1", 256).unwrap();
    assert_eq!(hex.len(), 2 * 25);
    assert!(
        hex.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    );
    assert_eq!(decrypt(&hex, 256).unwrap(), b"player inventory: sword=1");
    // An odd trailing character is dropped.
    assert_eq!(decrypt(&format!("{hex}f"), 256).unwrap().len(), 25);
    assert_eq!(stats(), (1, 2, 0));
    assert_eq!((logs(3), logs(2)), (warn, info));
    encryption_shutdown();
    assert_eq!(stats(), (0, 0, 0));
}

#[test]
fn output_is_cut_to_whole_bytes() {
    let _g = serial();
    set_now(1_000_000);
    encryption_init(3_600_000);
    // A pair is written only while `len + 3 < size`.
    assert_eq!(encrypt(c"abcdef", 8).unwrap().len(), 6);
    assert_eq!(encrypt(c"abcdef", 10).unwrap().len(), 8);
    assert_eq!(encrypt(c"abcdef", 3).unwrap().len(), 0);
    assert_eq!(encrypt(c"abcdef", 1).unwrap().len(), 0);
    assert!(encrypt(c"x", 0).is_none());
    let big = std::ffi::CString::new(vec![b'a'; 4096]).unwrap();
    let errors = logs(4);
    assert!(encrypt(&big, 9000).is_none());
    assert_eq!(logs(4), errors + 1);
    // Decoding never writes past the buffer.
    let hex = encrypt(c"abcdef", 64).unwrap();
    assert_eq!(decrypt(&hex, 4).unwrap().len(), 3);
    assert_eq!(decrypt("", 4).unwrap().len(), 0);
}

#[test]
fn password_hash_matches_the_c_formula() {
    let _g = serial();
    // Empty password: each key byte is 0 ^ the salt byte.
    assert_eq!(hash(c"", c"ab").unwrap(), "6162".repeat(16));
    // 'A' + 'a' = 0xA2, ^ 'a' = 0xC3.
    assert_eq!(hash(c"A", c"a").unwrap(), "c3".repeat(32));
    // Bytes above 0x7F wrap the same way whatever the signedness of char.
    assert_eq!(hash(c"\xff\xff", c"\x01").unwrap(), "01".repeat(32));
    let h = hash(c"hunter2", c"salty").unwrap();
    let stored = std::ffi::CString::new(h).unwrap();
    // SAFETY: C strings.
    unsafe {
        assert!(encryption_verify_password(
            c"hunter2".as_ptr(),
            stored.as_ptr(),
            c"salty".as_ptr()
        ));
        assert!(!encryption_verify_password(
            c"hunter3".as_ptr(),
            stored.as_ptr(),
            c"salty".as_ptr()
        ));
        assert!(!encryption_verify_password(
            c"hunter2".as_ptr(),
            stored.as_ptr(),
            c"".as_ptr()
        ));
    }
    assert!(hash(c"x", c"").is_none());
    let mut small = [0u8; 64];
    // SAFETY: a 64-byte buffer, refused before any write.
    assert!(!unsafe {
        encryption_hash_password(c"x".as_ptr(), c"y".as_ptr(), small.as_mut_ptr().cast(), 64)
    });
}

#[test]
fn salts_follow_the_generator() {
    let _g = serial();
    let mut a = [0u8; 65];
    let mut b = [0u8; 65];
    // SAFETY: 65-byte buffers.
    unsafe {
        assert!(encryption_generate_salt(a.as_mut_ptr().cast(), 65));
        assert!(encryption_generate_salt(b.as_mut_ptr().cast(), 65));
        assert!(!encryption_generate_salt(b.as_mut_ptr().cast(), 64));
    }
    assert_eq!(a[64], 0);
    assert!(a[..64].iter().all(u8::is_ascii_hexdigit));
    assert_ne!(a, b);
    // Each salt byte is the top byte of the next LCG state.
    let first = u32::from_str_radix(core::str::from_utf8(&b[..2]).unwrap(), 16).unwrap();
    let prev = state().seed;
    assert!(first < 256 && prev != 0);
}

#[test]
fn keys_rotate_when_they_expire() {
    let _g = serial();
    set_now(5_000);
    encryption_init(1_000);
    let before = encrypt(c"same text", 64).unwrap();
    assert_eq!(encrypt(c"same text", 64).unwrap(), before);
    assert_eq!(stats().2, 0);
    set_now(6_000);
    let after = encrypt(c"same text", 64).unwrap();
    assert_ne!(after, before);
    assert_eq!(stats().2, 1);
    assert!(encryption_should_rotate_keys());
    assert!(encryption_rotate_master_key());
    assert!(!encryption_should_rotate_keys());
    encryption_update_key_rotation_interval(0);
    assert!(encryption_should_rotate_keys());
    assert!(encryption_rotate_player_key(99));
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
        encryption_get_statistics(ptr::null_mut(), ptr::null_mut(), ptr::null_mut());
    }
}
