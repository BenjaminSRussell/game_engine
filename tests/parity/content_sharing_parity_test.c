/*
 * content_sharing_parity_test.c
 *
 * Runs the original C content-sharing system (src/engine/network/
 * content_sharing_system.c) and the Rust port (libengine_rs,
 * rust/engine_net_content) side by side through the same random operation
 * sequences: init (with bad arguments) and shutdown, packages over real,
 * empty, missing and directory paths whose files change between steps,
 * validation, logins and logouts, uploads, downloads, searches, ratings and
 * comments up to and past capacity, callbacks, auto-sync with the clock
 * jumping both ways, and statistics (with aliased outputs).
 *
 * The C build has no libcurl, so every server request fails on both sides;
 * what is compared is everything around it. Ids come from rand(): the
 * driver calls srand() with the same seed before each side's call. The
 * driver also owns the engine clock. After every call it compares the
 * return value, both systems field by field (every stored package, rating
 * and comment byte for byte, plus the next unused slot), the callback
 * calls, how many times each side read the clock, and every log line.
 */

#include "network/content_sharing_system.h"
#include "include/core/logger.h"

#include <stdarg.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifndef PARITY_REPORT_ONLY
#define PARITY_REPORT_ONLY 0
#endif

/* ---- the original C implementation, renamed by the build ---- */
bool c_ref_content_sharing_init(ContentSharingSystem *system,
                                const char *api_endpoint, u32 max_content,
                                u32 max_users);
void c_ref_content_sharing_shutdown(ContentSharingSystem *system);
bool c_ref_content_sharing_login(ContentSharingSystem *system,
                                 const char *username, const char *password);
void c_ref_content_sharing_logout(ContentSharingSystem *system);
void c_ref_content_sharing_update(ContentSharingSystem *system);
bool c_ref_content_sharing_upload_content(ContentSharingSystem *system,
                                          ContentPackage *package);
bool c_ref_content_sharing_download_content(ContentSharingSystem *system,
                                            const char *content_id,
                                            const char *download_path);
ContentPackage *c_ref_content_sharing_create_package(
    ContentSharingSystem *system, ContentType type, const char *title,
    const char *description, const char *file_path);
SearchResults *c_ref_content_sharing_search(ContentSharingSystem *system,
                                            const SearchFilters *filters);
bool c_ref_content_sharing_rate_content(ContentSharingSystem *system,
                                        const char *content_id, u32 rating,
                                        const char *review_text);
bool c_ref_content_sharing_post_comment(ContentSharingSystem *system,
                                        const char *content_id,
                                        const char *text,
                                        const char *parent_id);
void c_ref_content_sharing_set_callbacks(
    ContentSharingSystem *system, void (*on_upload)(const char *, bool),
    void (*on_download)(const char *, bool),
    void (*on_search)(const SearchResults *),
    void (*on_comment)(const char *, bool),
    void (*on_rating)(const char *, bool));
void c_ref_content_sharing_enable_auto_sync(ContentSharingSystem *system,
                                            bool enabled, u32 interval_ms);
bool c_ref_content_sharing_sync_content(ContentSharingSystem *system);
bool c_ref_content_sharing_validate_package(const ContentPackage *package);
void c_ref_content_sharing_get_content_statistics(ContentSharingSystem *system,
                                                  u32 *total_content,
                                                  u32 *public_content,
                                                  u32 *private_content);

/* ---- comparison bookkeeping ---- */
static uint32_t g_rng = 1;
static unsigned long g_checks, g_fail;
static uint32_t g_seed, g_step;
static const char *g_op = "";

static uint32_t rnd(void) {
  uint32_t x = g_rng;
  x ^= x << 13;
  x ^= x >> 17;
  x ^= x << 5;
  return g_rng = x;
}

static uint32_t below(uint32_t n) { return n ? rnd() % n : 0; }

static void report(const char *what, unsigned long long c,
                   unsigned long long r) {
  g_fail++;
  if (g_fail <= 30)
    fprintf(stderr, "MISMATCH seed %u step %u (%s) %s: C %llu, Rust %llu\n",
            g_seed, g_step, g_op, what, c, r);
}

static void same_u64(unsigned long long c, unsigned long long r,
                     const char *what) {
  g_checks++;
  if (c != r)
    report(what, c, r);
}

static void same_bytes(const void *c, const void *r, size_t n,
                       const char *what) {
  g_checks++;
  if (memcmp(c, r, n) != 0) {
    size_t i = 0;
    while (((const uint8_t *)c)[i] == ((const uint8_t *)r)[i])
      i++;
    report(what, ((const uint8_t *)c)[i], ((const uint8_t *)r)[i]);
    if (g_fail <= 30)
      fprintf(stderr, "  first difference at byte %zu of %zu\n", i, n);
  }
}

/* ---- the shared logger, clock and callbacks ---- */
enum { SIDE_C = 0, SIDE_RUST = 1 };
static int g_side = SIDE_C;

typedef struct {
  uint64_t log_hash, callback_hash;
  uint32_t logs, clock_reads, callbacks;
  char first_log[200];
} Record;
static Record g_rec[2];

static uint64_t fnv(uint64_t h, const void *p, size_t n) {
  const uint8_t *b = p;
  for (size_t i = 0; i < n; i++)
    h = (h ^ b[i]) * 1099511628211ull;
  return h;
}

void unified_logger_log(LogLevel level, LogCategory category, const char *file,
                        int line, const char *function, const char *format,
                        ...) {
  (void)file;
  (void)line;
  (void)function;
  char text[512];
  va_list ap;
  va_start(ap, format);
  vsnprintf(text, sizeof text, format, ap);
  va_end(ap);
  Record *rec = &g_rec[g_side];
  int fields[2] = {(int)level, (int)category};
  rec->log_hash = fnv(rec->log_hash, fields, sizeof fields);
  rec->log_hash = fnv(rec->log_hash, text, strlen(text) + 1);
  if (rec->logs++ == 0) {
    size_t n = strlen(text);
    if (n >= sizeof rec->first_log)
      n = sizeof rec->first_log - 1;
    memcpy(rec->first_log, text, n);
    rec->first_log[n] = '\0';
  }
}

static uint64_t g_now_ms;

u64 get_current_time_ms(void) {
  g_rec[g_side].clock_reads++;
  return g_now_ms;
}

static void record_callback(int kind, const char *id, bool ok) {
  Record *rec = &g_rec[g_side];
  rec->callbacks++;
  rec->callback_hash = fnv(rec->callback_hash, &kind, sizeof kind);
  rec->callback_hash = fnv(rec->callback_hash, id, strlen(id) + 1);
  rec->callback_hash = fnv(rec->callback_hash, &ok, sizeof ok);
}
static void on_upload(const char *id, bool ok) { record_callback(1, id, ok); }
static void on_download(const char *id, bool ok) {
  record_callback(2, id, ok);
}
static void on_search(const SearchResults *results) {
  (void)results;
  record_callback(3, "", true);
}
static void on_comment(const char *id, bool ok) { record_callback(4, id, ok); }
static void on_rating(const char *id, bool ok) { record_callback(5, id, ok); }

static void compare_records(void) {
  same_u64(g_rec[0].clock_reads, g_rec[1].clock_reads, "clock reads");
  same_u64(g_rec[0].callbacks, g_rec[1].callbacks, "callbacks");
  same_u64(g_rec[0].callback_hash, g_rec[1].callback_hash, "callback ids");
  same_u64(g_rec[0].logs, g_rec[1].logs, "log lines");
  g_checks++;
  if (g_rec[0].log_hash != g_rec[1].log_hash) {
    report("log text", g_rec[0].log_hash, g_rec[1].log_hash);
    if (g_fail <= 30)
      fprintf(stderr, "  first C log: \"%s\"\n  first Rust log: \"%s\"\n",
              g_rec[0].first_log, g_rec[1].first_log);
  }
}

/* Each side starts its call from the same rand() state. */
static unsigned g_srand;

#define BOTH(CALL_C, CALL_R)                                                   \
  do {                                                                         \
    g_srand = rnd();                                                           \
    memset(g_rec, 0, sizeof g_rec);                                            \
    g_side = SIDE_C;                                                           \
    srand(g_srand);                                                            \
    CALL_C;                                                                    \
    g_side = SIDE_RUST;                                                        \
    srand(g_srand);                                                            \
    CALL_R;                                                                    \
    g_side = SIDE_C;                                                           \
    compare_records();                                                         \
  } while (0)

/* ---- the systems ---- */
static ContentSharingSystem g_sys[2];
static bool g_live;

static void compare_systems(void) {
  ContentSharingSystem *c = &g_sys[0], *r = &g_sys[1];
  same_u64(c->local_content == NULL, r->local_content == NULL, "local null");
  same_u64(c->local_content_count, r->local_content_count, "local count");
  same_u64(c->local_content_capacity, r->local_content_capacity,
           "local capacity");
  same_u64(c->remote_content == NULL, r->remote_content == NULL,
           "remote null");
  same_u64(c->remote_content_count, r->remote_content_count, "remote count");
  same_u64(c->remote_content_capacity, r->remote_content_capacity,
           "remote capacity");
  same_u64(c->user_profiles == NULL, r->user_profiles == NULL, "users null");
  same_u64(c->user_profile_count, r->user_profile_count, "user count");
  same_u64(c->user_profile_capacity, r->user_profile_capacity,
           "user capacity");
  same_u64(c->comments == NULL, r->comments == NULL, "comments null");
  same_u64(c->comment_count, r->comment_count, "comment count");
  same_u64(c->comment_capacity, r->comment_capacity, "comment capacity");
  same_u64(c->ratings == NULL, r->ratings == NULL, "ratings null");
  same_u64(c->rating_count, r->rating_count, "rating count");
  same_u64(c->rating_capacity, r->rating_capacity, "rating capacity");
  same_bytes(c->api_endpoint, r->api_endpoint, sizeof c->api_endpoint,
             "api endpoint");
  same_bytes(c->api_key, r->api_key, sizeof c->api_key, "api key");
  same_u64(c->is_online, r->is_online, "is online");
  same_u64(c->auto_sync, r->auto_sync, "auto sync");
  same_u64(c->sync_interval_ms, r->sync_interval_ms, "sync interval");
  same_u64(c->last_sync_time_ms, r->last_sync_time_ms, "last sync");
  same_bytes(&c->current_user, &r->current_user, sizeof c->current_user,
             "current user");
  same_u64(c->is_logged_in, r->is_logged_in, "logged in");
  same_u64((uintptr_t)c->on_content_uploaded,
           (uintptr_t)r->on_content_uploaded, "on upload");
  same_u64((uintptr_t)c->on_content_downloaded,
           (uintptr_t)r->on_content_downloaded, "on download");
  same_u64((uintptr_t)c->on_search_completed,
           (uintptr_t)r->on_search_completed, "on search");
  same_u64((uintptr_t)c->on_comment_posted, (uintptr_t)r->on_comment_posted,
           "on comment");
  same_u64((uintptr_t)c->on_rating_submitted,
           (uintptr_t)r->on_rating_submitted, "on rating");
  same_u64((uintptr_t)c->user_data, (uintptr_t)r->user_data, "user data");
  if (c->local_content_count != r->local_content_count ||
      c->comment_count != r->comment_count ||
      c->rating_count != r->rating_count ||
      c->remote_content_count != r->remote_content_count ||
      c->local_content_capacity != r->local_content_capacity ||
      c->comment_capacity != r->comment_capacity ||
      c->rating_capacity != r->rating_capacity)
    return;
  /* Every used slot, and the next one (which must still be untouched). */
  if (c->local_content && r->local_content) {
    u32 n = c->local_content_count;
    if (n < c->local_content_capacity)
      n++;
    for (u32 i = 0; i < n; i++) {
      ContentPackage *a = &c->local_content[i], *b = &r->local_content[i];
      same_bytes(&a->metadata, &b->metadata, sizeof a->metadata, "package");
      same_u64(a->package_data == NULL, b->package_data == NULL,
               "package data");
      same_u64(a->package_size, b->package_size, "package size");
      same_u64(a->is_compressed, b->is_compressed, "compressed");
      same_u64(a->additional_files == NULL, b->additional_files == NULL,
               "additional files");
      same_u64(a->additional_file_count, b->additional_file_count,
               "additional file count");
    }
  }
  if (c->remote_content && r->remote_content && c->remote_content_count)
    same_bytes(c->remote_content, r->remote_content,
               c->remote_content_count * sizeof(ContentMetadata), "remote");
  if (c->comments && r->comments) {
    u32 n = c->comment_count;
    if (n < c->comment_capacity)
      n++;
    if (n)
      same_bytes(c->comments, r->comments, n * sizeof(Comment), "comments");
  }
  if (c->ratings && r->ratings) {
    u32 n = c->rating_count;
    if (n < c->rating_capacity)
      n++;
    if (n)
      same_bytes(c->ratings, r->ratings, n * sizeof(Rating), "ratings");
  }
}

/* ---- inputs ---- */
#define FILES 8
static char g_paths[FILES + 3][64];

static void random_text(char *s, size_t n) {
  for (size_t i = 0; i < n; i++)
    s[i] = (char)(below(5) ? 32 + below(95) : 1 + below(255));
  s[n] = '\0';
}

/* NULL, or random text of a length around the fields' limits. */
static const char *maybe_text(char *buf, uint32_t null_in, size_t limit) {
  if (null_in && below(null_in) == 0)
    return NULL;
  size_t n;
  switch (below(6)) {
  case 0:
    n = 0;
    break;
  case 1:
    n = limit - 2 + below(4);
    break;
  case 2:
    n = below((uint32_t)limit + 200);
    break;
  default:
    n = below(20);
  }
  random_text(buf, n);
  return buf;
}

static void write_file(int i) {
  static const size_t sizes[] = {0,  1,  3,    55,   56,   63,   64,
                                 65, 119, 4095, 4096, 4097, 9000, 20000};
  size_t n = sizes[below(sizeof sizes / sizeof sizes[0])];
  FILE *f = fopen(g_paths[i], "wb");
  if (!f)
    return;
  for (size_t k = 0; k < n; k++)
    fputc((int)(below(3) ? below(256) : 'a'), f);
  fclose(f);
}

/* Real files, a missing file, the current directory, and an empty path. */
static const char *random_path(void) {
  uint32_t i = below(FILES + 3);
  return g_paths[i];
}

static ContentPackage *package_at(int side, uint32_t index) {
  ContentSharingSystem *s = &g_sys[side];
  if (!s->local_content || index >= s->local_content_capacity)
    return NULL;
  return &s->local_content[index];
}

static void set_user_text(size_t offset, size_t size) {
  char buf[64];
  size_t n = below(5) == 0 ? size : below(20);
  for (size_t i = 0; i < n; i++)
    buf[i] = (char)(32 + below(95));
  if (n < size)
    memset(buf + n, 0, size - n);
  for (int side = 0; side < 2; side++)
    memcpy((char *)&g_sys[side].current_user + offset, buf, size);
}

static void step(void) {
  static char a[1400], b[1400];
  ContentPackage *pc, *pr;
  bool bc = false, br = false;
  switch (below(30)) {
  case 0:
  case 1: {
    g_op = "init";
    u32 content = below(8) ? 1 + below(6) : below(2);
    u32 users = below(8) ? 1 + below(4) : 0;
    const char *endpoint = maybe_text(a, 10, 256);
    if (g_live && content && users && endpoint) {
      g_op = "shutdown before init";
      BOTH(c_ref_content_sharing_shutdown(&g_sys[0]),
           content_sharing_shutdown(&g_sys[1]));
      g_live = false;
    }
    bool null_system = below(15) == 0;
    BOTH(bc = c_ref_content_sharing_init(null_system ? NULL : &g_sys[0],
                                         endpoint, content, users),
         br = content_sharing_init(null_system ? NULL : &g_sys[1], endpoint,
                                   content, users));
    same_u64(bc, br, "init");
    if (bc)
      g_live = true;
    break;
  }
  case 2: {
    if (below(4))
      break;
    g_op = "shutdown";
    bool null_system = below(20) == 0;
    BOTH(c_ref_content_sharing_shutdown(null_system ? NULL : &g_sys[0]),
         content_sharing_shutdown(null_system ? NULL : &g_sys[1]));
    if (!null_system)
      g_live = false;
    break;
  }
  case 3: {
    g_op = "login";
    const char *user = maybe_text(a, 6, 64);
    const char *pass = maybe_text(b, 6, 64);
    bool null_system = below(10) == 0;
    BOTH(bc = c_ref_content_sharing_login(null_system ? NULL : &g_sys[0],
                                          user, pass),
         br = content_sharing_login(null_system ? NULL : &g_sys[1], user,
                                    pass));
    same_u64(bc, br, "login");
    break;
  }
  case 4:
    g_op = "logout";
    BOTH(c_ref_content_sharing_logout(&g_sys[0]),
         content_sharing_logout(&g_sys[1]));
    break;
  case 5: {
    /* The login request can't succeed, so act as a logged-in client. */
    g_op = "set user";
    bool in = below(4) != 0;
    g_sys[0].is_logged_in = g_sys[1].is_logged_in = in;
    set_user_text(offsetof(UserProfile, user_id), 64);
    set_user_text(offsetof(UserProfile, username), 64);
    break;
  }
  case 6:
  case 7: {
    g_op = "update";
    switch (below(5)) {
    case 0:
      g_now_ms = below(2) ? g_now_ms - below(100000) : 0; /* back */
      break;
    case 1:
      g_now_ms += 300000;
      break;
    default:
      g_now_ms += below(5000);
    }
    bool null_system = below(30) == 0;
    BOTH(c_ref_content_sharing_update(null_system ? NULL : &g_sys[0]),
         content_sharing_update(null_system ? NULL : &g_sys[1]));
    break;
  }
  case 8: {
    g_op = "auto sync";
    bool on = below(3) != 0;
    u32 interval = below(4) ? below(10000) : rnd();
    BOTH(c_ref_content_sharing_enable_auto_sync(&g_sys[0], on, interval),
         content_sharing_enable_auto_sync(&g_sys[1], on, interval));
    break;
  }
  case 9:
    g_op = "online";
    g_sys[0].is_online = g_sys[1].is_online = below(4) != 0;
    BOTH(bc = c_ref_content_sharing_sync_content(&g_sys[0]),
         br = content_sharing_sync_content(&g_sys[1]));
    same_u64(bc, br, "sync");
    break;
  case 10:
  case 11:
  case 12: {
    g_op = "create package";
    ContentType type = (ContentType)below(12);
    const char *title = maybe_text(a, 12, 128);
    const char *description = maybe_text(b, 4, 512);
    const char *path = below(15) ? random_path() : NULL;
    BOTH(pc = c_ref_content_sharing_create_package(&g_sys[0], type, title,
                                                   description, path),
         pr = content_sharing_create_package(&g_sys[1], type, title,
                                             description, path));
    same_u64(pc ? (uint64_t)(pc - g_sys[0].local_content) + 1 : 0,
             pr ? (uint64_t)(pr - g_sys[1].local_content) + 1 : 0,
             "created slot");
    break;
  }
  case 13: {
    g_op = "upload";
    uint32_t index = below(9);
    BOTH(bc = c_ref_content_sharing_upload_content(&g_sys[0],
                                                   package_at(0, index)),
         br = content_sharing_upload_content(&g_sys[1], package_at(1, index)));
    same_u64(bc, br, "upload");
    break;
  }
  case 14: {
    g_op = "download";
    const char *id = maybe_text(a, 8, 64);
    const char *path = maybe_text(b, 8, 64);
    BOTH(bc = c_ref_content_sharing_download_content(&g_sys[0], id, path),
         br = content_sharing_download_content(&g_sys[1], id, path));
    same_u64(bc, br, "download");
    break;
  }
  case 15: {
    g_op = "search";
    SearchFilters filters;
    memset(&filters, 0, sizeof filters);
    filters.type_filter = (ContentType)below(10);
    filters.page = below(5);
    random_text(filters.search_query, below(127));
    bool null_filters = below(5) == 0;
    SearchResults *rc, *rr;
    BOTH(rc = c_ref_content_sharing_search(&g_sys[0],
                                           null_filters ? NULL : &filters),
         rr = content_sharing_search(&g_sys[1],
                                     null_filters ? NULL : &filters));
    same_u64(rc == NULL, rr == NULL, "search");
    break;
  }
  case 16:
  case 17: {
    g_op = "rate";
    const char *id = maybe_text(a, 12, 64);
    const char *review = maybe_text(b, 3, 512);
    u32 stars = below(7);
    BOTH(bc = c_ref_content_sharing_rate_content(&g_sys[0], id, stars, review),
         br = content_sharing_rate_content(&g_sys[1], id, stars, review));
    same_u64(bc, br, "rate");
    break;
  }
  case 18:
  case 19: {
    g_op = "comment";
    char parent[400];
    const char *id = maybe_text(a, 12, 64);
    const char *text = maybe_text(b, 12, 1024);
    const char *p = maybe_text(parent, 2, 64);
    BOTH(bc = c_ref_content_sharing_post_comment(&g_sys[0], id, text, p),
         br = content_sharing_post_comment(&g_sys[1], id, text, p));
    same_u64(bc, br, "comment");
    break;
  }
  case 20: {
    g_op = "callbacks";
    uint32_t mask = rnd();
    void (*up)(const char *, bool) = (mask & 1) ? on_upload : NULL;
    void (*down)(const char *, bool) = (mask & 2) ? on_download : NULL;
    void (*search)(const SearchResults *) = (mask & 4) ? on_search : NULL;
    void (*comment)(const char *, bool) = (mask & 8) ? on_comment : NULL;
    void (*rating)(const char *, bool) = (mask & 16) ? on_rating : NULL;
    BOTH(c_ref_content_sharing_set_callbacks(&g_sys[0], up, down, search,
                                             comment, rating),
         content_sharing_set_callbacks(&g_sys[1], up, down, search, comment,
                                       rating));
    break;
  }
  case 21:
  case 22: {
    g_op = "validate";
    uint32_t index = below(9);
    BOTH(bc = c_ref_content_sharing_validate_package(package_at(0, index)),
         br = content_sharing_validate_package(package_at(1, index)));
    same_u64(bc, br, "validate");
    break;
  }
  case 23: {
    g_op = "edit package";
    uint32_t index = below(8);
    ContentPackage *p0 = package_at(0, index), *p1 = package_at(1, index);
    if (!p0 || !p1)
      break;
    switch (below(5)) {
    case 0:
      p0->metadata.author[0] = p1->metadata.author[0] =
          below(2) ? 0 : (char)(32 + below(95));
      break;
    case 1:
      p0->metadata.title[0] = p1->metadata.title[0] = below(2) ? 0 : 'T';
      break;
    case 2: {
      uint32_t k = below(65);
      p0->metadata.checksum[k] = p1->metadata.checksum[k] =
          below(2) ? 0 : (char)('0' + below(10));
      break;
    }
    default:
      p0->metadata.status = p1->metadata.status = (ShareStatus)below(5);
    }
    break;
  }
  case 24:
    g_op = "rewrite file";
    write_file((int)below(FILES));
    break;
  case 25: {
    g_op = "statistics";
    u32 c[3] = {7, 7, 7}, r[3] = {7, 7, 7};
    uint32_t form = below(6);
    if (form == 0) {
      BOTH(c_ref_content_sharing_get_content_statistics(&g_sys[0], &c[0],
                                                        &c[0], &c[0]),
           content_sharing_get_content_statistics(&g_sys[1], &r[0], &r[0],
                                                  &r[0]));
    } else if (form == 1) {
      BOTH(c_ref_content_sharing_get_content_statistics(&g_sys[0], &c[0],
                                                        NULL, &c[2]),
           content_sharing_get_content_statistics(&g_sys[1], &r[0], NULL,
                                                  &r[2]));
    } else {
      BOTH(c_ref_content_sharing_get_content_statistics(&g_sys[0], &c[0],
                                                        &c[1], &c[2]),
           content_sharing_get_content_statistics(&g_sys[1], &r[0], &r[1],
                                                  &r[2]));
    }
    same_bytes(c, r, sizeof c, "statistics");
    break;
  }
  case 26: {
    /* Remote content only arrives through the (absent) server, so fill
     * some by hand for the statistics. */
    g_op = "remote content";
    if (!g_live)
      break;
    u32 n = below(g_sys[0].remote_content_capacity + 1);
    g_sys[0].remote_content_count = g_sys[1].remote_content_count = n;
    for (u32 i = 0; i < n; i++)
      g_sys[0].remote_content[i].status = g_sys[1].remote_content[i].status =
          (ShareStatus)below(5);
    break;
  }
  default:
    break;
  }
  compare_systems();
}

int main(void) {
  for (int i = 0; i < FILES; i++)
    snprintf(g_paths[i], sizeof g_paths[i], "content_parity_%d.bin", i);
  snprintf(g_paths[FILES], sizeof g_paths[FILES],
           "content_parity_missing.bin");
  snprintf(g_paths[FILES + 1], sizeof g_paths[FILES + 1], ".");
  g_paths[FILES + 2][0] = '\0';
  remove(g_paths[FILES]);

  const uint32_t seeds = 150, steps = 1500;
  for (g_seed = 1; g_seed <= seeds; g_seed++) {
    g_rng = g_seed * 2246822519u + 77;
    g_now_ms = below(4) ? 1000000ull * below(100) : 0;
    for (int i = 0; i < FILES; i++)
      write_file(i);
    for (g_step = 0; g_step < steps; g_step++)
      step();
    g_op = "final shutdown";
    BOTH(c_ref_content_sharing_shutdown(&g_sys[0]),
         content_sharing_shutdown(&g_sys[1]));
    g_live = false;
    compare_systems();
  }
  for (int i = 0; i < FILES; i++)
    remove(g_paths[i]);
  printf("content sharing parity: %u seeds x %u steps, %lu comparisons, "
         "%lu mismatches\n",
         seeds, steps, g_checks, g_fail);
  if (g_fail && !PARITY_REPORT_ONLY)
    return 1;
  return 0;
}
