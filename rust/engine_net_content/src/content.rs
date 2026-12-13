//! The content-sharing system: local content packages with SHA-256 file
//! checksums, a rating and comment log, auto-sync timing and statistics.
//!
//! Every struct has the C layout from `network/content_sharing_system.h`:
//! callers allocate the system, and packages, ratings and comments live in
//! `calloc`ed arrays inside it.

use crate::c::{self, clog};
use core::ffi::{CStr, c_char, c_void};
use core::{mem, ptr};

#[cfg(test)]
mod tests;

/// `ContentType` (`CONTENT_TYPE_BLOCK` = 0 ... `CONTENT_TYPE_MUSIC` = 9).
pub type ContentType = u32;
/// `ShareStatus`.
pub type ShareStatus = u32;
/// `SHARE_STATUS_PRIVATE`.
pub const SHARE_STATUS_PRIVATE: ShareStatus = 0;
/// `SHARE_STATUS_PUBLIC`.
pub const SHARE_STATUS_PUBLIC: ShareStatus = 1;

/// `void (*)(const char *id, bool success)`: upload, download, comment and
/// rating results.
pub type ResultCallback = Option<unsafe extern "C" fn(*const c_char, bool)>;
/// `void (*)(const SearchResults *)`.
pub type SearchCallback = Option<unsafe extern "C" fn(*const SearchResults)>;

/// `ContentMetadata`.
#[repr(C)]
pub struct ContentMetadata {
    /// `id`.
    pub id: [c_char; 64],
    /// `title`.
    pub title: [c_char; 128],
    /// `description`.
    pub description: [c_char; 512],
    /// `author`.
    pub author: [c_char; 64],
    /// `version`.
    pub version: [c_char; 16],
    /// `type`.
    pub r#type: ContentType,
    /// `status`.
    pub status: ShareStatus,
    /// `file_path`.
    pub file_path: [c_char; 256],
    /// `file_size`.
    pub file_size: u64,
    /// SHA-256 hex digest plus NUL.
    pub checksum: [c_char; 65],
    /// `download_count`.
    pub download_count: u32,
    /// `view_count`.
    pub view_count: u32,
    /// `like_count`.
    pub like_count: u32,
    /// `dislike_count`.
    pub dislike_count: u32,
    /// `comment_count`.
    pub comment_count: u32,
    /// `created_time_ms`.
    pub created_time_ms: u64,
    /// `updated_time_ms`.
    pub updated_time_ms: u64,
    /// `published_time_ms`.
    pub published_time_ms: u64,
    /// `tags`.
    pub tags: [[c_char; 32]; 8],
    /// `tag_count`.
    pub tag_count: u32,
    /// `category`.
    pub category: [c_char; 64],
    /// `preview_image_path`.
    pub preview_image_path: [c_char; 256],
    /// `preview_video_path`.
    pub preview_video_path: [c_char; 256],
    /// `min_engine_version`.
    pub min_engine_version: [c_char; 16],
    /// `max_engine_version`.
    pub max_engine_version: [c_char; 16],
    /// `dependencies`.
    pub dependencies: [[c_char; 64]; 16],
    /// `dependency_count`.
    pub dependency_count: u32,
}

/// `ContentPackage`.
#[repr(C)]
pub struct ContentPackage {
    /// `metadata`.
    pub metadata: ContentMetadata,
    /// Caller-owned; freed with `free` at shutdown.
    pub package_data: *mut c_char,
    /// `package_size`.
    pub package_size: u64,
    /// `is_compressed`.
    pub is_compressed: bool,
    /// Caller-owned array of caller-owned strings; all freed at shutdown.
    pub additional_files: *mut *mut c_char,
    /// `additional_file_count`.
    pub additional_file_count: u32,
}

/// `UserProfile`.
#[repr(C)]
pub struct UserProfile {
    /// `user_id`.
    pub user_id: [c_char; 64],
    /// `username`.
    pub username: [c_char; 64],
    /// `display_name`.
    pub display_name: [c_char; 64],
    /// `email`.
    pub email: [c_char; 128],
    /// `bio`.
    pub bio: [c_char; 512],
    /// `avatar_url`.
    pub avatar_url: [c_char; 256],
    /// `content_count`.
    pub content_count: u32,
    /// `total_downloads`.
    pub total_downloads: u32,
    /// `total_likes`.
    pub total_likes: u32,
    /// `followers_count`.
    pub followers_count: u32,
    /// `following_count`.
    pub following_count: u32,
    /// `is_verified`.
    pub is_verified: bool,
    /// `is_premium`.
    pub is_premium: bool,
    /// `allow_comments`.
    pub allow_comments: bool,
    /// `allow_ratings`.
    pub allow_ratings: bool,
    /// `joined_time_ms`.
    pub joined_time_ms: u64,
    /// `last_active_time_ms`.
    pub last_active_time_ms: u64,
}

/// `Comment`.
#[repr(C)]
pub struct Comment {
    /// `comment_id`.
    pub comment_id: [c_char; 64],
    /// `content_id`.
    pub content_id: [c_char; 64],
    /// `author_id`.
    pub author_id: [c_char; 64],
    /// `author_name`.
    pub author_name: [c_char; 64],
    /// `text`.
    pub text: [c_char; 1024],
    /// Empty for top-level comments.
    pub parent_comment_id: [c_char; 64],
    /// `reply_count`.
    pub reply_count: u32,
    /// `like_count`.
    pub like_count: u32,
    /// `dislike_count`.
    pub dislike_count: u32,
    /// `is_deleted`.
    pub is_deleted: bool,
    /// `is_edited`.
    pub is_edited: bool,
    /// `is_pinned`.
    pub is_pinned: bool,
    /// `created_time_ms`.
    pub created_time_ms: u64,
    /// `updated_time_ms`.
    pub updated_time_ms: u64,
}

/// `Rating`.
#[repr(C)]
pub struct Rating {
    /// `rating_id`.
    pub rating_id: [c_char; 64],
    /// `content_id`.
    pub content_id: [c_char; 64],
    /// `user_id`.
    pub user_id: [c_char; 64],
    /// 1 to 5 stars.
    pub rating: u32,
    /// `review_text`.
    pub review_text: [c_char; 512],
    /// `is_verified_purchase`.
    pub is_verified_purchase: bool,
    /// `is_helpful`.
    pub is_helpful: bool,
    /// `created_time_ms`.
    pub created_time_ms: u64,
    /// `updated_time_ms`.
    pub updated_time_ms: u64,
}

/// `SearchFilters`.
#[repr(C)]
pub struct SearchFilters {
    /// `type_filter`.
    pub type_filter: ContentType,
    /// `status_filter`.
    pub status_filter: ShareStatus,
    /// `search_query`.
    pub search_query: [c_char; 128],
    /// `category_filter`.
    pub category_filter: [c_char; 64],
    /// `author_filter`.
    pub author_filter: [c_char; 64],
    /// `tags_filter`.
    pub tags_filter: [[c_char; 32]; 8],
    /// `tag_filter_count`.
    pub tag_filter_count: u32,
    /// `SORT_BY_NEWEST` = 0 ... `SORT_BY_RELEVANCE` = 5.
    pub sort_by: u32,
    /// `date_from_ms`.
    pub date_from_ms: u64,
    /// `date_to_ms`.
    pub date_to_ms: u64,
    /// `min_rating`.
    pub min_rating: u32,
    /// `max_rating`.
    pub max_rating: u32,
    /// `page`.
    pub page: u32,
    /// `results_per_page`.
    pub results_per_page: u32,
}

/// `SearchResults`.
#[repr(C)]
pub struct SearchResults {
    /// `results`.
    pub results: *mut ContentMetadata,
    /// `result_count`.
    pub result_count: u32,
    /// `total_results`.
    pub total_results: u32,
    /// `page`.
    pub page: u32,
    /// `results_per_page`.
    pub results_per_page: u32,
}

/// `ContentSharingSystem`.
#[repr(C)]
pub struct ContentSharingSystem {
    /// `local_content`.
    pub local_content: *mut ContentPackage,
    /// `local_content_count`.
    pub local_content_count: u32,
    /// `local_content_capacity`.
    pub local_content_capacity: u32,
    /// `remote_content`.
    pub remote_content: *mut ContentMetadata,
    /// `remote_content_count`.
    pub remote_content_count: u32,
    /// `remote_content_capacity`.
    pub remote_content_capacity: u32,
    /// `user_profiles`.
    pub user_profiles: *mut UserProfile,
    /// `user_profile_count`.
    pub user_profile_count: u32,
    /// `user_profile_capacity`.
    pub user_profile_capacity: u32,
    /// `comments`.
    pub comments: *mut Comment,
    /// `comment_count`.
    pub comment_count: u32,
    /// `comment_capacity`.
    pub comment_capacity: u32,
    /// `ratings`.
    pub ratings: *mut Rating,
    /// `rating_count`.
    pub rating_count: u32,
    /// `rating_capacity`.
    pub rating_capacity: u32,
    /// `api_endpoint`.
    pub api_endpoint: [c_char; 256],
    /// `api_key`.
    pub api_key: [c_char; 128],
    /// `is_online`.
    pub is_online: bool,
    /// `auto_sync`.
    pub auto_sync: bool,
    /// `sync_interval_ms`.
    pub sync_interval_ms: u32,
    /// `last_sync_time_ms`.
    pub last_sync_time_ms: u64,
    /// `current_user`.
    pub current_user: UserProfile,
    /// `is_logged_in`.
    pub is_logged_in: bool,
    /// `on_content_uploaded`.
    pub on_content_uploaded: ResultCallback,
    /// `on_content_downloaded`.
    pub on_content_downloaded: ResultCallback,
    /// `on_search_completed`.
    pub on_search_completed: SearchCallback,
    /// `on_comment_posted`.
    pub on_comment_posted: ResultCallback,
    /// `on_rating_submitted`.
    pub on_rating_submitted: ResultCallback,
    /// `user_data`.
    pub user_data: *mut c_void,
}

// The C sizes on the 64-bit targets the engine builds for.
#[cfg(target_pointer_width = "64")]
const _: () = {
    assert!(mem::size_of::<ContentMetadata>() == 3064);
    assert!(mem::size_of::<ContentPackage>() == 3104);
    assert!(mem::size_of::<UserProfile>() == 1128);
    assert!(mem::size_of::<Comment>() == 1376);
    assert!(mem::size_of::<Rating>() == 728);
    assert!(mem::size_of::<SearchFilters>() == 560);
    assert!(mem::size_of::<SearchResults>() == 24);
    assert!(mem::size_of::<ContentSharingSystem>() == 1664);
};

/// C `strncpy(dst, src, n)`: copies up to `n` bytes, stopping after a NUL,
/// and pads the rest of the `n` bytes with NULs.
///
/// # Safety
/// `dst` is writable for `n` bytes; `src` is readable up to its NUL or `n`
/// bytes.
unsafe fn strncpy(dst: *mut c_char, src: *const c_char, n: usize) {
    let mut i = 0;
    // SAFETY: the caller's bounds.
    unsafe {
        while i < n {
            let ch = *src.add(i);
            if ch == 0 {
                break;
            }
            *dst.add(i) = ch;
            i += 1;
        }
        while i < n {
            *dst.add(i) = 0;
            i += 1;
        }
    }
}

/// `strncpy(field, src, sizeof field - 1); field[last] = '\0';`
///
/// # Safety
/// `src` is readable up to its NUL or `N - 1` bytes.
unsafe fn copy_terminated<const N: usize>(field: &mut [c_char; N], src: *const c_char) {
    // SAFETY: `field` holds `N` bytes; the caller vouches for `src`.
    unsafe { strncpy(field.as_mut_ptr(), src, N - 1) };
    field[N - 1] = 0;
}

/// `generate_content_id`: `size - 1` characters from `rand()`, then NUL.
fn generate_content_id(id: &mut [c_char]) {
    const CHARSET: &[u8; 62] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    let last = id.len() - 1;
    for slot in &mut id[..last] {
        // SAFETY: `rand` has no preconditions.
        let r = unsafe { c::rand() } as usize;
        *slot = CHARSET[r % CHARSET.len()] as c_char;
    }
    id[last] = 0;
}

/// `ContentSha256`: the C code's own SHA-256.
struct Sha256 {
    state: [u32; 8],
    bit_len: u64,
    buffer: [u8; 64],
    buffer_len: usize,
}

const K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

impl Sha256 {
    fn new() -> Self {
        Self {
            state: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
                0x5be0cd19,
            ],
            bit_len: 0,
            buffer: [0; 64],
            buffer_len: 0,
        }
    }

    fn transform(&mut self, block: &[u8; 64]) {
        let mut w = [0u32; 64];
        for (i, word) in block.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = self.state;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ (!e & g);
            let t1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (s, v) in self.state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *s = s.wrapping_add(v);
        }
    }

    fn update(&mut self, data: &[u8]) {
        for &byte in data {
            self.buffer[self.buffer_len] = byte;
            self.buffer_len += 1;
            if self.buffer_len == 64 {
                let block = self.buffer;
                self.transform(&block);
                self.bit_len = self.bit_len.wrapping_add(512);
                self.buffer_len = 0;
            }
        }
    }

    fn finish(mut self) -> [u8; 32] {
        let mut i = self.buffer_len;
        self.buffer[i] = 0x80;
        i += 1;
        if self.buffer_len < 56 {
            self.buffer[i..56].fill(0);
        } else {
            self.buffer[i..].fill(0);
            let block = self.buffer;
            self.transform(&block);
            self.buffer[..56].fill(0);
        }
        self.bit_len = self.bit_len.wrapping_add(self.buffer_len as u64 * 8);
        self.buffer[56..].copy_from_slice(&self.bit_len.to_be_bytes());
        let block = self.buffer;
        self.transform(&block);
        let mut digest = [0u8; 32];
        for (out, s) in digest.chunks_exact_mut(4).zip(self.state) {
            out.copy_from_slice(&s.to_be_bytes());
        }
        digest
    }
}

/// `calculate_file_checksum` into a 65-byte field: the file's SHA-256 in
/// lower-case hex, or 64 `'0'`s when the file can't be opened.
///
/// # Safety
/// `file_path` is null or a C string.
unsafe fn file_checksum(file_path: *const c_char, checksum: &mut [c_char; 65]) {
    checksum[0] = 0;
    if file_path.is_null() {
        return;
    }
    // SAFETY: a C string path and a literal mode.
    let file = unsafe { c::fopen(file_path, c"rb".as_ptr()) };
    if file.is_null() {
        checksum[..64].fill(b'0' as c_char);
        checksum[64] = 0;
        return;
    }
    let mut ctx = Sha256::new();
    let mut buffer = [0u8; 4096];
    loop {
        // SAFETY: an open stream and a 4096-byte buffer.
        let read = unsafe { c::fread(buffer.as_mut_ptr().cast(), 1, buffer.len(), file) };
        if read == 0 {
            break;
        }
        ctx.update(&buffer[..read]);
    }
    // SAFETY: the stream opened above.
    unsafe { c::fclose(file) };
    const HEX: &[u8; 16] = b"0123456789abcdef";
    for (i, byte) in ctx.finish().into_iter().enumerate() {
        checksum[i * 2] = HEX[usize::from(byte >> 4)] as c_char;
        checksum[i * 2 + 1] = HEX[usize::from(byte & 0x0f)] as c_char;
    }
    checksum[64] = 0;
}

/// `make_http_request` in a build without libcurl (the only build): logs and
/// fails.
fn http_request() -> bool {
    clog!(ERROR, c"HTTP is unavailable because libcurl is not linked");
    false
}

/// Clears `system`, copies the endpoint and allocates its arrays (10 comments and 5 ratings per content slot).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn content_sharing_init(
    system: *mut ContentSharingSystem,
    api_endpoint: *const c_char,
    max_content: u32,
    max_users: u32,
) -> bool {
    if system.is_null() || api_endpoint.is_null() || max_content == 0 || max_users == 0 {
        clog!(ERROR, c"Invalid parameters for content_sharing_init");
        return false;
    }
    // SAFETY: a caller-allocated system; all-zero is a valid value.
    unsafe { ptr::write_bytes(system, 0, 1) };
    // SAFETY: as above.
    let s = unsafe { &mut *system };
    // SAFETY: a C string.
    unsafe { copy_terminated(&mut s.api_endpoint, api_endpoint) };

    let alloc = |count: u32, size: usize| -> *mut c_void {
        // SAFETY: `calloc` has no preconditions.
        unsafe { c::calloc(count as usize, size) }
    };
    // SAFETY (for the `free`s below): pointers from `calloc` above.
    s.local_content = alloc(max_content, mem::size_of::<ContentPackage>()).cast();
    s.remote_content = alloc(max_content, mem::size_of::<ContentMetadata>()).cast();
    if s.local_content.is_null() || s.remote_content.is_null() {
        clog!(ERROR, c"Failed to allocate content arrays");
        return false;
    }
    s.local_content_capacity = max_content;
    s.remote_content_capacity = max_content;

    s.user_profiles = alloc(max_users, mem::size_of::<UserProfile>()).cast();
    if s.user_profiles.is_null() {
        // SAFETY: see above.
        unsafe {
            c::free(s.local_content.cast());
            c::free(s.remote_content.cast());
        }
        clog!(ERROR, c"Failed to allocate user profiles array");
        return false;
    }
    s.user_profile_capacity = max_users;

    // `max_content * 10` and `* 5` are u32 products in C.
    let comment_capacity = max_content.wrapping_mul(10);
    let rating_capacity = max_content.wrapping_mul(5);
    s.comments = alloc(comment_capacity, mem::size_of::<Comment>()).cast();
    s.ratings = alloc(rating_capacity, mem::size_of::<Rating>()).cast();
    if s.comments.is_null() || s.ratings.is_null() {
        // SAFETY: see above.
        unsafe {
            c::free(s.local_content.cast());
            c::free(s.remote_content.cast());
            c::free(s.user_profiles.cast());
        }
        clog!(ERROR, c"Failed to allocate comments/ratings arrays");
        return false;
    }
    s.comment_capacity = comment_capacity;
    s.rating_capacity = rating_capacity;

    s.sync_interval_ms = 300_000;
    s.is_online = true;
    s.auto_sync = true;

    clog!(
        INFO,
        c"Content sharing system initialized (content: %u, users: %u)",
        max_content,
        max_users
    );
    true
}

/// Frees the arrays and any caller-owned package data, then clears `system`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn content_sharing_shutdown(system: *mut ContentSharingSystem) {
    if system.is_null() {
        return;
    }
    // SAFETY: an initialised system; every pointer freed came from `calloc`
    // here or is caller-owned memory the C contract hands over.
    unsafe {
        let s = &mut *system;
        if !s.local_content.is_null() {
            for i in 0..s.local_content_count as usize {
                let package = &mut *s.local_content.add(i);
                if !package.package_data.is_null() {
                    c::free(package.package_data.cast());
                }
                if !package.additional_files.is_null() {
                    for j in 0..package.additional_file_count as usize {
                        c::free((*package.additional_files.add(j)).cast());
                    }
                    c::free(package.additional_files.cast());
                }
            }
            c::free(s.local_content.cast());
        }
        c::free(s.remote_content.cast());
        c::free(s.user_profiles.cast());
        c::free(s.comments.cast());
        c::free(s.ratings.cast());
        ptr::write_bytes(system, 0, 1);
    }
    clog!(INFO, c"Content sharing system shutdown");
}

/// Without libcurl the login request always fails, so nobody is ever logged
/// in through here (callers may still set `is_logged_in`).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn content_sharing_login(
    system: *mut ContentSharingSystem,
    username: *const c_char,
    password: *const c_char,
) -> bool {
    if system.is_null() || username.is_null() || password.is_null() {
        return false;
    }
    if !http_request() {
        clog!(ERROR, c"Login request failed");
        return false;
    }
    unreachable!("no HTTP client is linked")
}

/// Clears the current user.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn content_sharing_logout(system: *mut ContentSharingSystem) {
    if system.is_null() {
        return;
    }
    // SAFETY: a live system.
    let s = unsafe { &mut *system };
    s.is_logged_in = false;
    // SAFETY: all-zero is a valid profile.
    unsafe { ptr::write_bytes(&mut s.current_user, 0, 1) };
    clog!(INFO, c"User logged out");
}

/// Runs auto-sync when its interval has passed and stamps the current user active.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn content_sharing_update(system: *mut ContentSharingSystem) {
    if system.is_null() {
        return;
    }
    // SAFETY: the engine clock has no preconditions.
    let now = unsafe { c::get_current_time_ms() };
    // SAFETY: a live system.
    unsafe {
        if (*system).auto_sync
            && (*system).is_online
            && now.wrapping_sub((*system).last_sync_time_ms)
                >= u64::from((*system).sync_interval_ms)
        {
            content_sharing_sync_content(system);
            (*system).last_sync_time_ms = now;
        }
        if (*system).is_logged_in {
            (*system).current_user.last_active_time_ms = now;
        }
    }
}

/// Adds a private package for `file_path`, with a fresh id, its SHA-256 and its size.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn content_sharing_create_package(
    system: *mut ContentSharingSystem,
    r#type: ContentType,
    title: *const c_char,
    description: *const c_char,
    file_path: *const c_char,
) -> *mut ContentPackage {
    if system.is_null() || title.is_null() || file_path.is_null() {
        return ptr::null_mut();
    }
    // SAFETY: a live system; the package is inside its array; the strings
    // are C strings.
    unsafe {
        let s = &mut *system;
        if s.local_content_count >= s.local_content_capacity {
            clog!(ERROR, c"Local content capacity exceeded");
            return ptr::null_mut();
        }
        let package = s.local_content.add(s.local_content_count as usize);
        ptr::write_bytes(package, 0, 1);
        let m = &mut (*package).metadata;

        generate_content_id(&mut m.id);
        copy_terminated(&mut m.title, title);
        if !description.is_null() {
            copy_terminated(&mut m.description, description);
        }
        copy_terminated(&mut m.file_path, file_path);
        m.r#type = r#type;
        m.status = SHARE_STATUS_PRIVATE;
        m.created_time_ms = c::get_current_time_ms();
        m.updated_time_ms = m.created_time_ms;
        if s.is_logged_in {
            copy_terminated(&mut m.author, s.current_user.username.as_ptr());
        }

        file_checksum(file_path, &mut m.checksum);
        let file = c::fopen(file_path, c"rb".as_ptr());
        if !file.is_null() {
            c::fseek(file, 0, c::SEEK_END);
            // `long` to `u64`, as the C assignment converts it (sign-extended
            // where `long` is 32 bits).
            #[allow(
                clippy::useless_conversion,
                reason = "`long` is `i64` on unix but `i32` on Windows"
            )]
            let size = i64::from(c::ftell(file));
            m.file_size = size as u64;
            c::fclose(file);
        }

        s.local_content_count += 1;
        clog!(DEBUG, c"Created content package: %s", title);
        package
    }
}

/// Without libcurl the upload request always fails (after the login check).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn content_sharing_upload_content(
    system: *mut ContentSharingSystem,
    package: *mut ContentPackage,
) -> bool {
    // SAFETY: a live system when non-null.
    if system.is_null() || package.is_null() || !unsafe { (*system).is_logged_in } {
        return false;
    }
    if !http_request() {
        clog!(ERROR, c"Upload request failed");
        // SAFETY: a live system and package.
        unsafe {
            if let Some(cb) = (*system).on_content_uploaded {
                cb((*package).metadata.id.as_ptr(), false);
            }
        }
        return false;
    }
    unreachable!("no HTTP client is linked")
}

/// Without libcurl the download request always fails.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn content_sharing_download_content(
    system: *mut ContentSharingSystem,
    content_id: *const c_char,
    download_path: *const c_char,
) -> bool {
    if system.is_null() || content_id.is_null() || download_path.is_null() {
        return false;
    }
    if !http_request() {
        clog!(ERROR, c"Download request failed");
        // SAFETY: a live system.
        if let Some(cb) = unsafe { (*system).on_content_downloaded } {
            // SAFETY: the caller's callback and string.
            unsafe { cb(content_id, false) };
        }
        return false;
    }
    unreachable!("no HTTP client is linked")
}

/// Without libcurl the search request always fails: no results.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn content_sharing_search(
    system: *mut ContentSharingSystem,
    filters: *const SearchFilters,
) -> *mut SearchResults {
    if system.is_null() || filters.is_null() {
        return ptr::null_mut();
    }
    if !http_request() {
        clog!(ERROR, c"Search request failed");
        return ptr::null_mut();
    }
    unreachable!("no HTTP client is linked")
}

/// Records the rating locally, then fails to send it (no libcurl).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn content_sharing_rate_content(
    system: *mut ContentSharingSystem,
    content_id: *const c_char,
    rating: u32,
    review_text: *const c_char,
) -> bool {
    if system.is_null()
        || content_id.is_null()
        || !(1..=5).contains(&rating)
        // SAFETY: a live system.
        || !unsafe { (*system).is_logged_in }
    {
        return false;
    }
    // SAFETY: a live system; the rating is inside its array.
    unsafe {
        let s = &mut *system;
        if s.rating_count >= s.rating_capacity {
            clog!(ERROR, c"Rating capacity exceeded");
            return false;
        }
        let new_rating = s.ratings.add(s.rating_count as usize);
        s.rating_count += 1;
        ptr::write_bytes(new_rating, 0, 1);
        let r = &mut *new_rating;
        generate_content_id(&mut r.rating_id);
        strncpy(r.content_id.as_mut_ptr(), content_id, 63);
        strncpy(r.user_id.as_mut_ptr(), s.current_user.user_id.as_ptr(), 63);
        r.rating = rating;
        if !review_text.is_null() {
            copy_terminated(&mut r.review_text, review_text);
        }
        r.created_time_ms = c::get_current_time_ms();
        r.is_verified_purchase = true;

        if !http_request() {
            clog!(ERROR, c"Rating request failed");
            if let Some(cb) = s.on_rating_submitted {
                cb(r.rating_id.as_ptr(), false);
            }
            return false;
        }
    }
    unreachable!("no HTTP client is linked")
}

/// Records the comment locally, then fails to send it (no libcurl).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn content_sharing_post_comment(
    system: *mut ContentSharingSystem,
    content_id: *const c_char,
    text: *const c_char,
    parent_id: *const c_char,
) -> bool {
    if system.is_null()
        || content_id.is_null()
        || text.is_null()
        // SAFETY: a live system.
        || !unsafe { (*system).is_logged_in }
    {
        return false;
    }
    // SAFETY: a live system; the comment is inside its array.
    unsafe {
        let s = &mut *system;
        if s.comment_count >= s.comment_capacity {
            clog!(ERROR, c"Comment capacity exceeded");
            return false;
        }
        let new_comment = s.comments.add(s.comment_count as usize);
        s.comment_count += 1;
        ptr::write_bytes(new_comment, 0, 1);
        let cm = &mut *new_comment;
        generate_content_id(&mut cm.comment_id);
        strncpy(cm.content_id.as_mut_ptr(), content_id, 63);
        strncpy(
            cm.author_id.as_mut_ptr(),
            s.current_user.user_id.as_ptr(),
            63,
        );
        strncpy(
            cm.author_name.as_mut_ptr(),
            s.current_user.username.as_ptr(),
            63,
        );
        copy_terminated(&mut cm.text, text);
        if !parent_id.is_null() {
            copy_terminated(&mut cm.parent_comment_id, parent_id);
        }
        cm.created_time_ms = c::get_current_time_ms();

        if !http_request() {
            clog!(ERROR, c"Comment request failed");
            if let Some(cb) = s.on_comment_posted {
                cb(cm.comment_id.as_ptr(), false);
            }
            return false;
        }
    }
    unreachable!("no HTTP client is linked")
}

/// Sets the five result callbacks.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn content_sharing_set_callbacks(
    system: *mut ContentSharingSystem,
    on_upload: ResultCallback,
    on_download: ResultCallback,
    on_search: SearchCallback,
    on_comment: ResultCallback,
    on_rating: ResultCallback,
) {
    if system.is_null() {
        return;
    }
    // SAFETY: a live system.
    let s = unsafe { &mut *system };
    s.on_content_uploaded = on_upload;
    s.on_content_downloaded = on_download;
    s.on_search_completed = on_search;
    s.on_comment_posted = on_comment;
    s.on_rating_submitted = on_rating;
    clog!(INFO, c"Content sharing callbacks set");
}

/// Turns auto-sync on or off and sets its interval.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn content_sharing_enable_auto_sync(
    system: *mut ContentSharingSystem,
    enabled: bool,
    interval_ms: u32,
) {
    if system.is_null() {
        return;
    }
    // SAFETY: a live system.
    let s = unsafe { &mut *system };
    s.auto_sync = enabled;
    s.sync_interval_ms = interval_ms;
    let state = if enabled { c"enabled" } else { c"disabled" };
    clog!(
        INFO,
        c"Auto sync %s (interval: %u ms)",
        state.as_ptr(),
        interval_ms
    );
}

/// A stub in C too: logs and reports success while online.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn content_sharing_sync_content(system: *mut ContentSharingSystem) -> bool {
    // SAFETY: a live system when non-null.
    if system.is_null() || !unsafe { (*system).is_online } {
        return false;
    }
    clog!(DEBUG, c"Syncing content with server");
    true
}

/// True when the package has a title and author and its file still has the recorded checksum.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn content_sharing_validate_package(package: *const ContentPackage) -> bool {
    if package.is_null() {
        return false;
    }
    // SAFETY: a live package whose strings are NUL-terminated.
    unsafe {
        let m = &(*package).metadata;
        if m.title[0] == 0 || m.author[0] == 0 {
            return false;
        }
        let file = c::fopen(m.file_path.as_ptr(), c"rb".as_ptr());
        if file.is_null() {
            return false;
        }
        c::fclose(file);

        let mut calculated = [0 as c_char; 65];
        file_checksum(m.file_path.as_ptr(), &mut calculated);
        if CStr::from_ptr(calculated.as_ptr()) != CStr::from_ptr(m.checksum.as_ptr()) {
            clog!(
                WARN,
                c"File checksum mismatch for: %s",
                m.file_path.as_ptr()
            );
            return false;
        }
    }
    true
}

/// Counts local and remote content, public and otherwise.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn content_sharing_get_content_statistics(
    system: *mut ContentSharingSystem,
    total_content: *mut u32,
    public_content: *mut u32,
    private_content: *mut u32,
) {
    if system.is_null()
        || total_content.is_null()
        || public_content.is_null()
        || private_content.is_null()
    {
        return;
    }
    // SAFETY: a live system and writable counts. Every write goes through
    // the pointers in the C order, so aliased outputs end up as in C.
    unsafe {
        let s = &*system;
        *total_content = s.local_content_count.wrapping_add(s.remote_content_count);
        *public_content = 0;
        *private_content = 0;
        let count = |status: ShareStatus| {
            let out = if status == SHARE_STATUS_PUBLIC {
                public_content
            } else {
                private_content
            };
            *out = (*out).wrapping_add(1);
        };
        for i in 0..s.local_content_count as usize {
            count((*s.local_content.add(i)).metadata.status);
        }
        for i in 0..s.remote_content_count as usize {
            count((*s.remote_content.add(i)).status);
        }
        clog!(
            DEBUG,
            c"Content statistics: total=%u, public=%u, private=%u",
            *total_content,
            *public_content,
            *private_content
        );
    }
}
