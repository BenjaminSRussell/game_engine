use super::*;
use crate::test_stubs::{logs, serial, set_now};
use std::ffi::CString;
use std::sync::Mutex;

/// Callback results seen: (id, success).
static RESULTS: Mutex<Vec<(String, bool)>> = Mutex::new(Vec::new());

unsafe extern "C" fn record(id: *const c_char, ok: bool) {
    // SAFETY: the system passes a C string.
    let id = unsafe { CStr::from_ptr(id) }.to_string_lossy().into_owned();
    RESULTS.lock().unwrap().push((id, ok));
}

fn text(field: &[c_char]) -> String {
    // SAFETY: the fields tested are NUL-terminated.
    unsafe { CStr::from_ptr(field.as_ptr()) }
        .to_string_lossy()
        .into_owned()
}

/// A zeroed, initialised system, shut down on drop.
struct Sys(Box<ContentSharingSystem>);
impl Sys {
    fn new(max_content: u32) -> Self {
        // SAFETY: all-zero is a valid system.
        let mut s = Self(Box::new(unsafe { mem::zeroed() }));
        // SAFETY: a writable system and a C string.
        assert!(unsafe { content_sharing_init(s.p(), c"http://api".as_ptr(), max_content, 4) });
        s
    }
    fn p(&mut self) -> *mut ContentSharingSystem {
        &mut *self.0
    }
}
impl Drop for Sys {
    fn drop(&mut self) {
        // SAFETY: an initialised system.
        unsafe { content_sharing_shutdown(self.p()) };
    }
}

/// A file in the temp directory, removed on drop.
struct TempFile(CString, std::path::PathBuf);
impl TempFile {
    fn new(name: &str, contents: &[u8]) -> Self {
        let path =
            std::env::temp_dir().join(format!("engine_net_content_{}_{name}", std::process::id()));
        std::fs::write(&path, contents).unwrap();
        Self(CString::new(path.to_str().unwrap()).unwrap(), path)
    }
}
impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.1);
    }
}

fn sha256_hex(data: &[u8]) -> String {
    let mut ctx = Sha256::new();
    ctx.update(data);
    ctx.finish().iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn sha256_known_answers() {
    assert_eq!(
        sha256_hex(b""),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(
        sha256_hex(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    // 56 bytes: the length no longer fits, so padding takes a second block.
    assert_eq!(
        sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
        "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
    );
    let million = vec![b'a'; 1_000_000];
    assert_eq!(
        sha256_hex(&million),
        "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
    );
}

#[test]
fn init_sizes_and_shutdown() {
    let _g = serial();
    let errors = logs(4);
    // SAFETY: null and zero arguments are refused.
    unsafe {
        assert!(!content_sharing_init(ptr::null_mut(), c"x".as_ptr(), 1, 1));
        let mut s: ContentSharingSystem = mem::zeroed();
        assert!(!content_sharing_init(&mut s, ptr::null(), 1, 1));
        assert!(!content_sharing_init(&mut s, c"x".as_ptr(), 0, 1));
        assert!(!content_sharing_init(&mut s, c"x".as_ptr(), 1, 0));
    }
    assert_eq!(logs(4), errors + 4);

    let mut sys = Sys::new(3);
    let s = &mut *sys.0;
    assert_eq!(
        (s.local_content_capacity, s.remote_content_capacity),
        (3, 3)
    );
    assert_eq!(
        (
            s.user_profile_capacity,
            s.comment_capacity,
            s.rating_capacity
        ),
        (4, 30, 15)
    );
    assert_eq!(
        (s.sync_interval_ms, s.is_online, s.auto_sync),
        (300_000, true, true)
    );
    assert_eq!(text(&s.api_endpoint), "http://api");

    // A long endpoint is cut to 255 characters.
    let long = CString::new("e".repeat(300)).unwrap();
    // SAFETY: an initialised system.
    unsafe {
        content_sharing_shutdown(sys.p());
        assert!(content_sharing_init(sys.p(), long.as_ptr(), 1, 1));
    }
    assert_eq!(text(&sys.0.api_endpoint).len(), 255);

    // Shutdown frees caller-provided package data and zeroes the system.
    let file = TempFile::new("shutdown", b"x");
    // SAFETY: an initialised system; buffers from `calloc` handed over.
    unsafe {
        let p =
            content_sharing_create_package(sys.p(), 0, c"t".as_ptr(), ptr::null(), file.0.as_ptr());
        (*p).package_data = c::calloc(1, 16).cast();
        (*p).additional_files = c::calloc(2, mem::size_of::<*mut c_char>()).cast();
        *(*p).additional_files = c::calloc(1, 4).cast();
        *(*p).additional_files.add(1) = c::calloc(1, 4).cast();
        (*p).additional_file_count = 2;
        let info = logs(2);
        content_sharing_shutdown(sys.p());
        assert_eq!(logs(2), info + 1);
        assert!(sys.0.local_content.is_null() && sys.0.local_content_count == 0);
        assert!(content_sharing_init(sys.p(), c"x".as_ptr(), 1, 1));
    }
}

#[test]
fn packages_checksums_and_validation() {
    let _g = serial();
    let mut sys = Sys::new(2);
    let file = TempFile::new("pkg", b"abc");
    set_now(5000);
    // SAFETY: an initialised system and C strings.
    unsafe {
        sys.0.is_logged_in = true;
        strncpy(
            sys.0.current_user.username.as_mut_ptr(),
            c"maker".as_ptr(),
            63,
        );
        let long_title = CString::new("t".repeat(200)).unwrap();
        let p = content_sharing_create_package(
            sys.p(),
            4,
            long_title.as_ptr(),
            c"desc".as_ptr(),
            file.0.as_ptr(),
        );
        let m = &(*p).metadata;
        let id = text(&m.id);
        assert_eq!(id.len(), 63);
        assert!(id.bytes().all(|b| b.is_ascii_alphanumeric()));
        assert_eq!(text(&m.title).len(), 127);
        assert_eq!(
            (text(&m.description), text(&m.author)),
            ("desc".into(), "maker".into())
        );
        assert_eq!(
            (m.r#type, m.status, m.file_size),
            (4, SHARE_STATUS_PRIVATE, 3)
        );
        assert_eq!((m.created_time_ms, m.updated_time_ms), (5000, 5000));
        assert_eq!(text(&m.checksum), sha256_hex(b"abc"));
        assert!(content_sharing_validate_package(p));

        // A missing file: all-zero checksum, no size, and invalid.
        let q = content_sharing_create_package(
            sys.p(),
            0,
            c"q".as_ptr(),
            ptr::null(),
            c"/no/such/file".as_ptr(),
        );
        assert_eq!(text(&(*q).metadata.checksum), "0".repeat(64));
        assert_eq!((*q).metadata.file_size, 0);
        assert!(!content_sharing_validate_package(q));

        // Full.
        let errors = logs(4);
        assert!(
            content_sharing_create_package(sys.p(), 0, c"r".as_ptr(), ptr::null(), file.0.as_ptr())
                .is_null()
        );
        assert_eq!(logs(4), errors + 1);
        assert!(
            content_sharing_create_package(sys.p(), 0, ptr::null(), ptr::null(), file.0.as_ptr())
                .is_null()
        );

        // A changed file no longer validates.
        std::fs::write(&file.1, b"abd").unwrap();
        let warns = logs(3);
        assert!(!content_sharing_validate_package(p));
        assert_eq!(logs(3), warns + 1);
        // Missing title or author.
        (*p).metadata.author[0] = 0;
        assert!(!content_sharing_validate_package(p));
        assert!(!content_sharing_validate_package(ptr::null()));
    }
}

#[test]
fn server_requests_fail_without_http() {
    let _g = serial();
    let mut sys = Sys::new(1);
    RESULTS.lock().unwrap().clear();
    let file = TempFile::new("http", b"data");
    // SAFETY: an initialised system and C strings.
    unsafe {
        content_sharing_set_callbacks(
            sys.p(),
            Some(record),
            Some(record),
            None,
            Some(record),
            Some(record),
        );
        let errors = logs(4);
        assert!(!content_sharing_login(
            sys.p(),
            c"u".as_ptr(),
            c"p".as_ptr()
        ));
        assert_eq!(logs(4), errors + 2);
        assert!(!content_sharing_login(sys.p(), ptr::null(), c"p".as_ptr()));
        assert!(!sys.0.is_logged_in);

        let p =
            content_sharing_create_package(sys.p(), 0, c"t".as_ptr(), ptr::null(), file.0.as_ptr());
        // Not logged in: refused without a request.
        assert!(!content_sharing_upload_content(sys.p(), p));
        assert!(!content_sharing_rate_content(
            sys.p(),
            c"c".as_ptr(),
            3,
            ptr::null()
        ));
        assert!(!content_sharing_post_comment(
            sys.p(),
            c"c".as_ptr(),
            c"hi".as_ptr(),
            ptr::null()
        ));
        assert_eq!(logs(4), errors + 2);

        sys.0.is_logged_in = true;
        strncpy(sys.0.current_user.user_id.as_mut_ptr(), c"uid".as_ptr(), 63);
        strncpy(
            sys.0.current_user.username.as_mut_ptr(),
            c"name".as_ptr(),
            63,
        );
        assert!(!content_sharing_upload_content(sys.p(), p));
        assert!(!content_sharing_download_content(
            sys.p(),
            c"cid".as_ptr(),
            c"/tmp".as_ptr()
        ));
        let filters: SearchFilters = mem::zeroed();
        assert!(content_sharing_search(sys.p(), &filters).is_null());
        assert_eq!(logs(4), errors + 8);

        // Ratings and comments are stored before the request fails.
        set_now(77);
        assert!(!content_sharing_rate_content(
            sys.p(),
            c"cid".as_ptr(),
            0,
            ptr::null()
        ));
        assert!(!content_sharing_rate_content(
            sys.p(),
            c"cid".as_ptr(),
            6,
            ptr::null()
        ));
        assert!(!content_sharing_rate_content(
            sys.p(),
            c"cid".as_ptr(),
            5,
            c"great".as_ptr()
        ));
        assert_eq!(sys.0.rating_count, 1);
        let r = &*sys.0.ratings;
        assert_eq!(
            (text(&r.content_id), text(&r.user_id), text(&r.review_text)),
            ("cid".into(), "uid".into(), "great".into())
        );
        assert_eq!(
            (r.rating, r.is_verified_purchase, r.created_time_ms),
            (5, true, 77)
        );

        assert!(!content_sharing_post_comment(
            sys.p(),
            c"cid".as_ptr(),
            c"hi".as_ptr(),
            c"parent".as_ptr()
        ));
        let cm = &*sys.0.comments;
        assert_eq!(
            (
                text(&cm.author_id),
                text(&cm.author_name),
                text(&cm.text),
                text(&cm.parent_comment_id)
            ),
            ("uid".into(), "name".into(), "hi".into(), "parent".into())
        );

        let got = RESULTS.lock().unwrap().clone();
        assert_eq!(got.len(), 4);
        assert_eq!(got[0].0, text(&(*p).metadata.id));
        assert_eq!(got[1].0, "cid");
        assert_eq!(got[2].0, text(&r.rating_id));
        assert_eq!(got[3].0, text(&cm.comment_id));
        assert!(got.iter().all(|g| !g.1));

        // Capacity: 5 ratings and 10 comments per content slot.
        for _ in 0..4 {
            content_sharing_rate_content(sys.p(), c"c".as_ptr(), 1, ptr::null());
        }
        for _ in 0..9 {
            content_sharing_post_comment(sys.p(), c"c".as_ptr(), c"x".as_ptr(), ptr::null());
        }
        let errors = logs(4);
        assert!(!content_sharing_rate_content(
            sys.p(),
            c"c".as_ptr(),
            1,
            ptr::null()
        ));
        assert!(!content_sharing_post_comment(
            sys.p(),
            c"c".as_ptr(),
            c"x".as_ptr(),
            ptr::null()
        ));
        assert_eq!(logs(4), errors + 2);
        assert_eq!((sys.0.rating_count, sys.0.comment_count), (5, 10));

        content_sharing_logout(sys.p());
        assert!(!sys.0.is_logged_in && sys.0.current_user.username[0] == 0);
    }
}

#[test]
fn auto_sync_and_statistics() {
    let _g = serial();
    let mut sys = Sys::new(4);
    let file = TempFile::new("stats", b"s");
    // SAFETY: an initialised system.
    unsafe {
        content_sharing_enable_auto_sync(sys.p(), true, 1000);
        set_now(999);
        let debug = logs(1);
        content_sharing_update(sys.p());
        assert_eq!((logs(1), sys.0.last_sync_time_ms), (debug, 0));
        set_now(1000);
        content_sharing_update(sys.p());
        assert_eq!((logs(1), sys.0.last_sync_time_ms), (debug + 1, 1000));
        // A clock behind the last sync wraps and syncs, as in C.
        set_now(10);
        content_sharing_update(sys.p());
        assert_eq!(sys.0.last_sync_time_ms, 10);
        sys.0.is_logged_in = true;
        set_now(20);
        content_sharing_update(sys.p());
        assert_eq!(sys.0.current_user.last_active_time_ms, 20);
        sys.0.is_online = false;
        assert!(!content_sharing_sync_content(sys.p()));
        content_sharing_enable_auto_sync(sys.p(), false, 5);
        assert!(!sys.0.auto_sync && sys.0.sync_interval_ms == 5);

        for status in [SHARE_STATUS_PUBLIC, 0, 4] {
            let p = content_sharing_create_package(
                sys.p(),
                0,
                c"t".as_ptr(),
                ptr::null(),
                file.0.as_ptr(),
            );
            (*p).metadata.status = status;
        }
        sys.0.remote_content_count = 2;
        (*sys.0.remote_content).status = SHARE_STATUS_PUBLIC;
        let (mut total, mut public, mut private) = (9, 9, 9);
        content_sharing_get_content_statistics(sys.p(), &mut total, &mut public, &mut private);
        assert_eq!((total, public, private), (5, 2, 3));
        // Aliased outputs are written in the C order.
        let mut one = 0;
        content_sharing_get_content_statistics(sys.p(), &mut one, &mut one, &mut one);
        assert_eq!(one, 5);
    }
}
