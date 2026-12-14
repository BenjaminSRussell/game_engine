/*
 * ui_atlas_parity_test.c
 *
 * Runs the original UI atlas (src/engine/ui/ui_atlas.c, built with its
 * thirteen exports renamed to c_ref_*) and the Rust port
 * (rust/engine_ui_atlas) side by side. Everything the atlas calls is a
 * recording stub defined here and shared by both sides: the unified allocator
 * (alloc, realloc, free), the unified logger (which formats each message) and
 * the generic HashMap (a small table that calls the atlas's own hash and
 * equality callbacks and records their results). Per seed, up to three
 * atlases per side go through random create (including sizes whose
 * width * height * channels wraps 32 bits), destroy, clear, resize, the four
 * getters, alloc (including sizes whose padding wraps), set_region_data
 * (regions from earlier allocations or random ones, clipped at the right and
 * bottom edges, random strides), add_glyph, get_glyph, debug_save and NULL
 * arguments. After every operation the driver compares the return value, the
 * full recorded call stream (each stub call with its arguments, sizes, flags,
 * pointers as allocation indices, hash values, each formatted log line),
 * every field of every live atlas, its whole pixel buffer byte for byte, and
 * its glyph table entry by entry. Floats are compared by bits. Allocation and
 * hashmap failures are injected in create and resize. Odd seeds fill fresh
 * allocations with 0xA5 instead of zeros.
 */

#include "include/core/containers/hashmap.h"
#include "include/core/logger.h"
#include "include/core/memory.h"
#include "ui/ui_atlas.h"

#include <stdarg.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifndef PARITY_REPORT_ONLY
#define PARITY_REPORT_ONLY 0
#endif

#define SEEDS 400
#define OPS 300
#define SLOTS 3

/* struct UIAtlas is private to ui_atlas.c; this copy has the same layout
 * (the Rust port pins the same offsets with const asserts, and the recorded
 * memory_alloc(sizeof(UIAtlas)) size is compared on both sides). */
typedef struct {
    uint32_t width;
    uint32_t height;
    uint32_t channels;
    uint8_t *pixels;
    uint32_t texture_id;
    uint32_t cursor_x;
    uint32_t cursor_y;
    uint32_t current_row_height;
    HashMap *glyph_cache;
} AtlasView;

_Static_assert(sizeof(UIAtlasRegion) == 44, "UIAtlasRegion layout");
_Static_assert(offsetof(UIAtlasRegion, u0) == 24, "UIAtlasRegion layout");
_Static_assert(offsetof(UIAtlasRegion, rotated) == 40, "UIAtlasRegion layout");
_Static_assert(sizeof(UIGlyphKey) == 12, "UIGlyphKey layout");
_Static_assert(sizeof(UIGlyphInfo) == 56, "UIGlyphInfo layout");
_Static_assert(offsetof(UIGlyphInfo, advance) == 52, "UIGlyphInfo layout");
_Static_assert(sizeof(void *) != 8 || sizeof(AtlasView) == 48, "UIAtlas layout");

UIAtlas *c_ref_ui_atlas_create(uint32_t width, uint32_t height, uint32_t channels);
void c_ref_ui_atlas_destroy(UIAtlas *atlas);
void c_ref_ui_atlas_clear(UIAtlas *atlas);
bool c_ref_ui_atlas_resize(UIAtlas *atlas, uint32_t new_width, uint32_t new_height);
uint32_t c_ref_ui_atlas_get_width(const UIAtlas *atlas);
uint32_t c_ref_ui_atlas_get_height(const UIAtlas *atlas);
uint32_t c_ref_ui_atlas_get_texture_id(const UIAtlas *atlas);
const uint8_t *c_ref_ui_atlas_get_data(const UIAtlas *atlas);
bool c_ref_ui_atlas_alloc(UIAtlas *atlas, uint32_t width, uint32_t height,
                          UIAtlasRegion *out_region);
void c_ref_ui_atlas_set_region_data(UIAtlas *atlas, const UIAtlasRegion *region,
                                    const uint8_t *data, uint32_t stride);
bool c_ref_ui_atlas_get_glyph(UIAtlas *atlas, UIGlyphKey key, UIGlyphInfo *out_glyph);
void c_ref_ui_atlas_add_glyph(UIAtlas *atlas, UIGlyphKey key, const UIGlyphInfo *glyph);
void c_ref_ui_atlas_debug_save(const UIAtlas *atlas, const char *filename);

#define API(side, fn, ...) ((side) == 0 ? c_ref_##fn(__VA_ARGS__) : fn(__VA_ARGS__))

/* ---- random numbers ---- */
static uint64_t g_rng;
static uint32_t next_u32(void) {
    g_rng ^= g_rng << 13;
    g_rng ^= g_rng >> 7;
    g_rng ^= g_rng << 17;
    return (uint32_t)(g_rng >> 16);
}
static uint32_t below(uint32_t n) { return n ? next_u32() % n : 0; }

static uint32_t fbits(float f) {
    uint32_t b;
    memcpy(&b, &f, 4);
    return b;
}

/* ---- comparison ---- */
static unsigned long g_checks, g_mismatches;
static int g_seed, g_step;
static const char *g_op = "";

static void mismatch(const char *what, long long c, long long r) {
    g_mismatches++;
    if (g_mismatches <= 40)
        fprintf(stderr, "MISMATCH seed %d step %d op %s: %s: C %lld, Rust %lld\n", g_seed, g_step,
                g_op, what, c, r);
}
static void same_i(long long c, long long r, const char *what) {
    g_checks++;
    if (c != r) mismatch(what, c, r);
}
static void same_s(const char *c, const char *r, const char *what) {
    g_checks++;
    if (strcmp(c, r) != 0) {
        g_mismatches++;
        if (g_mismatches <= 40)
            fprintf(stderr, "MISMATCH seed %d step %d op %s: %s: C \"%s\", Rust \"%s\"\n", g_seed,
                    g_step, g_op, what, c, r);
    }
}

/* ---- per-side state shared by the stubs ---- */
static int g_side; /* 0 = C reference, 1 = Rust */
static int g_fill_pattern;

#define ALLOC_CAP 8192
static void *g_allocs[2][ALLOC_CAP];
static size_t g_sizes[2][ALLOC_CAP];
static int g_alloc_count[2];
static int g_live[2];
static int g_fail_alloc_in[2]; /* fail the n-th next alloc/realloc (1 = next) */
static int g_fail_map[2];      /* fail the next hashmap_create */

#define MAP_CAP 1024
#define MAP_ENTRIES 64
typedef struct {
    uint32_t key_size, value_size;
    u32 (*hash)(const void *);
    bool (*equals)(const void *, const void *);
    int count;
    uint32_t hashes[MAP_ENTRIES];
    unsigned char keys[MAP_ENTRIES][32];
    unsigned char values[MAP_ENTRIES][64];
} StubMap;
static StubMap *g_maps[2][MAP_CAP];
static int g_map_count[2];
static int g_maps_live[2];

static UIAtlas *g_atlas[2][SLOTS];
static UIGlyphInfo g_glyph[2];
static UIGlyphInfo g_out_glyph[2];
static UIAtlasRegion g_region[2];

/* Pointer token: 0 NULL, 1000+i an allocation, 5000+i a map, 2 the side's
 * glyph, 3 the side's out glyph, 4 the side's region, 1 other. */
static long long tok(const void *p) {
    if (!p) return 0;
    for (int i = g_alloc_count[g_side] - 1; i >= 0; i--)
        if (g_allocs[g_side][i] == p) return 1000 + i;
    for (int i = g_map_count[g_side] - 1; i >= 0; i--)
        if ((const void *)g_maps[g_side][i] == p) return 5000 + i;
    if (p == &g_glyph[g_side]) return 2;
    if (p == &g_out_glyph[g_side]) return 3;
    if (p == &g_region[g_side]) return 4;
    return 1;
}

static size_t alloc_size(const void *p) {
    for (int i = g_alloc_count[g_side] - 1; i >= 0; i--)
        if (g_allocs[g_side][i] == p) return g_sizes[g_side][i];
    return 0;
}

/* ---- call recording ---- */
enum {
    R_ALLOC = 1, R_REALLOC, R_FREE, R_LOG, R_MAP_CREATE, R_MAP_DESTROY, R_MAP_INSERT,
    R_MAP_GET, R_MAP_CLEAR
};

typedef struct {
    int fn;
    long long a[8];
    char s[300];
} Rec;

#define LOG_CAP 256
static Rec g_log[2][LOG_CAP];
static int g_nlog[2];

static Rec *rec(int fn) {
    int n = g_nlog[g_side]++;
    if (n >= LOG_CAP) return NULL;
    Rec *r = &g_log[g_side][n];
    memset(r, 0, sizeof *r);
    r->fn = fn;
    return r;
}

static void *track(size_t size) {
    void *p = malloc(size ? size : 1);
    memset(p, g_fill_pattern ? 0xA5 : 0, size);
    if (g_alloc_count[g_side] < ALLOC_CAP) {
        g_allocs[g_side][g_alloc_count[g_side]] = p;
        g_sizes[g_side][g_alloc_count[g_side]] = size;
        g_alloc_count[g_side]++;
    }
    g_live[g_side]++;
    return p;
}

static void untrack(void *p) {
    for (int i = 0; i < g_alloc_count[g_side]; i++)
        if (g_allocs[g_side][i] == p) {
            g_allocs[g_side][i] = NULL; /* indices stay stable */
            g_live[g_side]--;
            break;
        }
    free(p);
}

static int take_failure(void) {
    return g_fail_alloc_in[g_side] > 0 && --g_fail_alloc_in[g_side] == 0;
}

/* ---- allocator and logger stubs ---- */
void *unified_memory_alloc(size_t size, MemoryStrategy strategy, MemoryFlags flags,
                           const char *file, int line, const char *function) {
    (void)file;
    (void)line;
    (void)function;
    Rec *r = rec(R_ALLOC);
    if (r) {
        r->a[0] = (long long)size;
        r->a[1] = strategy;
        r->a[2] = flags;
    }
    if (take_failure()) {
        if (r) r->a[3] = -1;
        return NULL;
    }
    void *p = track(size);
    if (r) r->a[3] = tok(p);
    return p;
}

void *unified_memory_realloc(void *ptr, size_t new_size, MemoryFlags flags, const char *file,
                             int line, const char *function) {
    (void)file;
    (void)line;
    (void)function;
    Rec *r = rec(R_REALLOC);
    if (r) {
        r->a[0] = tok(ptr);
        r->a[1] = (long long)new_size;
        r->a[2] = flags;
    }
    if (take_failure()) {
        if (r) r->a[3] = -1;
        return NULL;
    }
    size_t old = alloc_size(ptr);
    void *p = track(new_size);
    if (ptr) {
        memcpy(p, ptr, old < new_size ? old : new_size);
        untrack(ptr);
    }
    if (r) r->a[3] = tok(p);
    return p;
}

void unified_memory_free(void *ptr, const char *file, int line, const char *function) {
    (void)file;
    (void)line;
    (void)function;
    Rec *r = rec(R_FREE);
    if (r) r->a[0] = tok(ptr);
    if (!ptr) return;
    untrack(ptr);
}

void unified_logger_log(LogLevel level, LogCategory category, const char *file, int line,
                        const char *function, const char *format, ...) {
    (void)file;
    (void)line;
    (void)function;
    Rec *r = rec(R_LOG);
    if (!r) return;
    r->a[0] = level;
    r->a[1] = category;
    int n = snprintf(r->s, 100, "%s|", format);
    va_list ap;
    va_start(ap, format);
    vsnprintf(r->s + n, sizeof r->s - (size_t)n, format, ap);
    va_end(ap);
}

/* ---- HashMap stubs: a small table that calls the atlas's callbacks ---- */
HashMap *hashmap_create(u32 capacity, u32 key_size, u32 value_size, u32 (*hash_func)(const void *),
                        bool (*equals_func)(const void *, const void *)) {
    Rec *r = rec(R_MAP_CREATE);
    if (r) {
        r->a[0] = capacity;
        r->a[1] = key_size;
        r->a[2] = value_size;
        r->a[3] = hash_func != NULL;
        r->a[4] = equals_func != NULL;
    }
    if (g_fail_map[g_side]) {
        g_fail_map[g_side] = 0;
        if (r) r->a[5] = -1;
        return NULL;
    }
    StubMap *m = calloc(1, sizeof *m);
    m->key_size = key_size;
    m->value_size = value_size;
    m->hash = hash_func;
    m->equals = equals_func;
    if (g_map_count[g_side] < MAP_CAP) g_maps[g_side][g_map_count[g_side]++] = m;
    g_maps_live[g_side]++;
    if (r) r->a[5] = tok(m);
    return (HashMap *)m;
}

void hashmap_destroy(HashMap *map) {
    Rec *r = rec(R_MAP_DESTROY);
    if (r) r->a[0] = tok(map);
    if (!map) return;
    for (int i = 0; i < g_map_count[g_side]; i++)
        if (g_maps[g_side][i] == (StubMap *)map) {
            g_maps[g_side][i] = NULL;
            g_maps_live[g_side]--;
            break;
        }
    free(map);
}

/* Hashes the key and runs equals against every entry; returns the matching
 * index or -1, and records the hash, the key and a digest of the equals
 * results. */
static int map_find(StubMap *m, const void *key, Rec *r) {
    uint32_t h = m->hash(key);
    int found = -1;
    long long digest = 0;
    for (int i = 0; i < m->count; i++) {
        bool eq = m->equals(m->keys[i], key);
        digest = digest * 3 + (eq ? 2 : 1);
        if (eq && m->hashes[i] == h && found < 0) found = i;
    }
    if (r) {
        r->a[1] = h;
        uint32_t k[3];
        memcpy(k, key, sizeof k);
        r->a[2] = k[0];
        r->a[3] = k[1];
        r->a[4] = k[2];
        r->a[5] = digest;
        r->a[6] = found;
    }
    return found;
}

void hashmap_insert(HashMap *map, const void *key, const void *value) {
    Rec *r = rec(R_MAP_INSERT);
    StubMap *m = (StubMap *)map;
    if (r) {
        r->a[0] = tok(map);
        r->a[7] = tok(value);
    }
    int i = map_find(m, key, r);
    if (!value) return; /* the real hashmap would crash copying from NULL */
    if (i < 0) {
        if (m->count >= MAP_ENTRIES) return;
        i = m->count++;
        m->hashes[i] = m->hash(key);
        memcpy(m->keys[i], key, m->key_size);
    }
    memcpy(m->values[i], value, m->value_size);
}

void *hashmap_get(HashMap *map, const void *key) {
    Rec *r = rec(R_MAP_GET);
    StubMap *m = (StubMap *)map;
    if (r) r->a[0] = tok(map);
    int i = map_find(m, key, r);
    return i < 0 ? NULL : m->values[i];
}

void hashmap_clear(HashMap *map) {
    Rec *r = rec(R_MAP_CLEAR);
    if (r) r->a[0] = tok(map);
    ((StubMap *)map)->count = 0;
}

/* ---- comparisons ---- */
static void compare_logs(void) {
    same_i(g_nlog[0], g_nlog[1], "call count");
    int n = g_nlog[0] < g_nlog[1] ? g_nlog[0] : g_nlog[1];
    if (n > LOG_CAP) n = LOG_CAP;
    for (int i = 0; i < n; i++) {
        Rec *c = &g_log[0][i], *r = &g_log[1][i];
        same_i(c->fn, r->fn, "call kind");
        for (int k = 0; k < 8; k++) same_i(c->a[k], r->a[k], "call argument");
        same_s(c->s, r->s, "log text");
    }
    g_nlog[0] = g_nlog[1] = 0;
}

static void compare_region(const UIAtlasRegion *c, const UIAtlasRegion *r, const char *what) {
    same_i(c->id, r->id, what);
    same_i(c->type, r->type, what);
    same_i(c->x, r->x, what);
    same_i(c->y, r->y, what);
    same_i(c->width, r->width, what);
    same_i(c->height, r->height, what);
    same_i(fbits(c->u0), fbits(r->u0), what);
    same_i(fbits(c->v0), fbits(r->v0), what);
    same_i(fbits(c->u1), fbits(r->u1), what);
    same_i(fbits(c->v1), fbits(r->v1), what);
    same_i(c->rotated, r->rotated, what);
}

static void compare_glyph(const UIGlyphInfo *c, const UIGlyphInfo *r, const char *what) {
    compare_region(&c->region, &r->region, what);
    same_i(c->bearing_x, r->bearing_x, what);
    same_i(c->bearing_y, r->bearing_y, what);
    same_i(c->advance, r->advance, what);
}

static void compare_atlas(int slot) {
    UIAtlas *pa[2] = {g_atlas[0][slot], g_atlas[1][slot]};
    same_i(pa[0] != NULL, pa[1] != NULL, "atlas present");
    if (!pa[0] || !pa[1]) return;
    AtlasView *v[2] = {(AtlasView *)pa[0], (AtlasView *)pa[1]};
    long long t[2][2];
    size_t sz[2];
    for (int s = 0; s < 2; s++) {
        g_side = s;
        t[s][0] = tok(v[s]->pixels);
        t[s][1] = tok(v[s]->glyph_cache);
        sz[s] = alloc_size(v[s]->pixels);
    }
    same_i(t[0][0], t[1][0], "pixels pointer");
    same_i(t[0][1], t[1][1], "glyph cache pointer");
    same_i(v[0]->width, v[1]->width, "width");
    same_i(v[0]->height, v[1]->height, "height");
    same_i(v[0]->channels, v[1]->channels, "channels");
    same_i(v[0]->texture_id, v[1]->texture_id, "texture_id");
    same_i(v[0]->cursor_x, v[1]->cursor_x, "cursor_x");
    same_i(v[0]->cursor_y, v[1]->cursor_y, "cursor_y");
    same_i(v[0]->current_row_height, v[1]->current_row_height, "current_row_height");
    same_i((long long)sz[0], (long long)sz[1], "pixel buffer size");
    if (sz[0] == sz[1] && v[0]->pixels && v[1]->pixels) {
        size_t diff = 0;
        for (size_t i = 0; i < sz[0]; i++) diff += v[0]->pixels[i] != v[1]->pixels[i];
        same_i(0, (long long)diff, "pixel bytes differing");
    }
    StubMap *m[2] = {(StubMap *)v[0]->glyph_cache, (StubMap *)v[1]->glyph_cache};
    if (m[0] && m[1]) {
        same_i(m[0]->count, m[1]->count, "glyph count");
        int n = m[0]->count < m[1]->count ? m[0]->count : m[1]->count;
        for (int i = 0; i < n; i++) {
            same_i(m[0]->hashes[i], m[1]->hashes[i], "glyph hash");
            same_i(memcmp(m[0]->keys[i], m[1]->keys[i], 12), 0, "glyph key");
            compare_glyph((UIGlyphInfo *)m[0]->values[i], (UIGlyphInfo *)m[1]->values[i],
                          "glyph value");
        }
    }
}

static void compare_all(void) {
    compare_logs();
    for (int k = 0; k < SLOTS; k++) compare_atlas(k);
}

/* ---- inputs ---- */
static uint32_t rand_dim(void) {
    switch (below(16)) {
    case 0: return 0;
    case 1: return 1;
    case 2: return below(200);
    default: return below(41);
    }
}

static uint32_t rand_alloc_dim(void) {
    switch (below(24)) {
    case 0: return 0;
    case 1: return UINT32_MAX;
    case 2: return UINT32_MAX - below(4);
    case 3: return 0x80000000u + below(16);
    case 4: return below(100);
    default: return below(16);
    }
}

/* An atlas is safe for set_region_data when width * height * channels does
 * not wrap and the buffer really is that large. */
static int atlas_safe(int slot) {
    AtlasView *v = (AtlasView *)g_atlas[0][slot];
    if (!v) return 0;
    unsigned long long n = (unsigned long long)v->width * v->height * v->channels;
    return n <= (1u << 20);
}

static UIAtlasRegion g_last[SLOTS][8];
static int g_nlast[SLOTS];

static UIGlyphKey rand_key(void) {
    UIGlyphKey k;
    k.codepoint = below(8) == 0 ? next_u32() : 'A' + below(6);
    k.font_id = below(2);
    k.size = 8 + 8 * below(2);
    return k;
}

static void rand_bytes(void *p, size_t n) {
    unsigned char *b = p;
    for (size_t i = 0; i < n; i++) b[i] = (unsigned char)next_u32();
}

static void run_seed(int seed) {
    g_seed = seed;
    g_rng = 0x9E3779B97F4A7C15ull ^ ((uint64_t)seed * 0x2545F4914F6CDD1Dull);
    if (!g_rng) g_rng = 1;
    g_fill_pattern = seed & 1;
    memset(g_nlast, 0, sizeof g_nlast);

    for (g_step = 0; g_step < OPS; g_step++) {
        int slot = (int)below(SLOTS);
        uint32_t op = below(24);
        if (op < 2) {
            g_op = "create";
            uint32_t w, h, c;
            switch (below(12)) {
            case 0: w = 65536; h = 65536; c = 1; break;      /* size wraps to 0 */
            case 1: w = 65536; h = 65537; c = 1; break;      /* wraps to 65536 */
            case 2: w = 0x40000000u; h = 4; c = 2; break;    /* wraps to 0 */
            default: w = rand_dim(); h = rand_dim(); c = below(8) == 0 ? 0 : 1 + below(4); break;
            }
            int fail = below(8) == 0 ? 1 + (int)below(2) : 0;
            int fail_map = below(10) == 0;
            long long r[2];
            for (int s = 0; s < 2; s++) {
                g_side = s;
                API(s, ui_atlas_destroy, g_atlas[s][slot]);
                g_fail_alloc_in[s] = fail;
                g_fail_map[s] = fail_map;
                g_atlas[s][slot] = API(s, ui_atlas_create, w, h, c);
                r[s] = tok(g_atlas[s][slot]);
                g_fail_alloc_in[s] = 0;
                g_fail_map[s] = 0;
            }
            same_i(r[0], r[1], "create result");
            g_nlast[slot] = 0;
        } else if (op == 2) {
            g_op = "destroy";
            int null_a = below(8) == 0;
            for (int s = 0; s < 2; s++) {
                g_side = s;
                API(s, ui_atlas_destroy, null_a ? NULL : g_atlas[s][slot]);
                if (!null_a) g_atlas[s][slot] = NULL;
            }
            if (!null_a) g_nlast[slot] = 0;
        } else if (op == 3) {
            g_op = "clear";
            int null_a = below(10) == 0;
            for (int s = 0; s < 2; s++) {
                g_side = s;
                if (null_a || g_atlas[s][slot])
                    API(s, ui_atlas_clear, null_a ? NULL : g_atlas[s][slot]);
            }
            g_nlast[slot] = 0;
        } else if (op == 4) {
            g_op = "resize";
            if (!g_atlas[0][slot] || !g_atlas[1][slot]) continue;
            uint32_t w = rand_dim(), h = rand_dim();
            int fail = below(6) == 0;
            long long r[2];
            for (int s = 0; s < 2; s++) {
                g_side = s;
                g_fail_alloc_in[s] = fail;
                r[s] = API(s, ui_atlas_resize, g_atlas[s][slot], w, h);
                g_fail_alloc_in[s] = 0;
            }
            same_i(r[0], r[1], "resize result");
            if (r[0]) g_nlast[slot] = 0;
        } else if (op == 5) {
            g_op = "getters";
            int null_a = below(6) == 0;
            long long r[2][4];
            for (int s = 0; s < 2; s++) {
                g_side = s;
                UIAtlas *a = null_a ? NULL : g_atlas[s][slot];
                r[s][0] = API(s, ui_atlas_get_width, a);
                r[s][1] = API(s, ui_atlas_get_height, a);
                r[s][2] = API(s, ui_atlas_get_texture_id, a);
                r[s][3] = tok(API(s, ui_atlas_get_data, a));
            }
            for (int k = 0; k < 4; k++) same_i(r[0][k], r[1][k], "getter");
        } else if (op < 12) {
            g_op = "alloc";
            uint32_t w = rand_alloc_dim(), h = rand_alloc_dim();
            int null_a = below(16) == 0, null_out = below(16) == 0;
            UIAtlasRegion pre;
            rand_bytes(&pre, sizeof pre);
            pre.rotated = below(2);
            long long r[2];
            for (int s = 0; s < 2; s++) {
                g_side = s;
                if (!null_a && !g_atlas[s][slot]) {
                    r[s] = -7;
                    continue;
                }
                g_region[s] = pre;
                r[s] = API(s, ui_atlas_alloc, null_a ? NULL : g_atlas[s][slot], w, h,
                           null_out ? NULL : &g_region[s]);
            }
            same_i(r[0], r[1], "alloc result");
            compare_region(&g_region[0], &g_region[1], "alloc region");
            if (r[0] == 1 && !null_a && !null_out) {
                g_last[slot][g_nlast[slot] % 8] = g_region[0];
                g_nlast[slot]++;
            }
        } else if (op < 16) {
            g_op = "set_region_data";
            if (!g_atlas[0][slot] || !g_atlas[1][slot] || !atlas_safe(slot)) continue;
            AtlasView *v = (AtlasView *)g_atlas[0][slot];
            UIAtlasRegion reg;
            memset(&reg, 0, sizeof reg);
            int n = g_nlast[slot] < 8 ? g_nlast[slot] : 8;
            if (n && below(3)) reg = g_last[slot][below((uint32_t)n)];
            else {
                reg.x = below(v->width + 1);
                reg.y = below(v->height + 4);
                reg.width = below(41);
                reg.height = below(41);
            }
            if (reg.x > v->width || reg.width > 64 || reg.height > 64) continue;
            uint32_t row = reg.width * v->channels;
            uint32_t stride = below(3) == 0 ? row : below(row + 9);
            size_t size = (size_t)reg.height * stride + row + 1;
            unsigned char *data = malloc(size);
            rand_bytes(data, size);
            uint32_t which = below(20);
            for (int s = 0; s < 2; s++) {
                g_side = s;
                g_region[s] = reg;
                API(s, ui_atlas_set_region_data, which == 0 ? NULL : g_atlas[s][slot],
                    which == 1 ? NULL : &g_region[s], which == 2 ? NULL : data, stride);
            }
            free(data);
        } else if (op < 19) {
            g_op = "add_glyph";
            UIGlyphKey key = rand_key();
            UIGlyphInfo g;
            rand_bytes(&g, sizeof g);
            g.region.rotated = below(2);
            int null_a = below(16) == 0, null_g = below(16) == 0;
            for (int s = 0; s < 2; s++) {
                g_side = s;
                if (!null_a && !g_atlas[s][slot]) continue;
                g_glyph[s] = g;
                API(s, ui_atlas_add_glyph, null_a ? NULL : g_atlas[s][slot], key,
                    null_g ? NULL : &g_glyph[s]);
            }
        } else if (op < 23) {
            g_op = "get_glyph";
            UIGlyphKey key = rand_key();
            UIGlyphInfo pre;
            rand_bytes(&pre, sizeof pre);
            pre.region.rotated = below(2);
            int null_a = below(16) == 0, null_out = below(8) == 0;
            long long r[2];
            for (int s = 0; s < 2; s++) {
                g_side = s;
                if (!null_a && !g_atlas[s][slot]) {
                    r[s] = -7;
                    continue;
                }
                g_out_glyph[s] = pre;
                r[s] = API(s, ui_atlas_get_glyph, null_a ? NULL : g_atlas[s][slot], key,
                           null_out ? NULL : &g_out_glyph[s]);
            }
            same_i(r[0], r[1], "get_glyph result");
            compare_glyph(&g_out_glyph[0], &g_out_glyph[1], "get_glyph out");
        } else {
            g_op = "debug_save";
            static const char *names[] = {"atlas.png", "", "debug/ui atlas 100%.tga"};
            const char *name = names[below(3)];
            int null_a = below(2);
            for (int s = 0; s < 2; s++) {
                g_side = s;
                API(s, ui_atlas_debug_save, null_a ? NULL : g_atlas[s][slot], name);
            }
        }
        compare_all();
    }

    g_op = "teardown";
    for (int k = 0; k < SLOTS; k++)
        for (int s = 0; s < 2; s++) {
            g_side = s;
            API(s, ui_atlas_destroy, g_atlas[s][k]);
            g_atlas[s][k] = NULL;
        }
    compare_all();
    same_i(g_live[0], 0, "C leaks");
    same_i(g_live[1], 0, "Rust leaks");
    same_i(g_maps_live[0], 0, "C map leaks");
    same_i(g_maps_live[1], 0, "Rust map leaks");
    for (int s = 0; s < 2; s++) {
        g_alloc_count[s] = 0;
        g_map_count[s] = 0;
    }
}

static void null_args(void) {
    g_seed = -1;
    g_step = 0;
    g_op = "null args";
    long long r[2][8];
    UIGlyphKey key = {.codepoint = 'A', .font_id = 1, .size = 16};
    for (int s = 0; s < 2; s++) {
        g_side = s;
        API(s, ui_atlas_destroy, NULL);
        API(s, ui_atlas_clear, NULL);
        r[s][0] = API(s, ui_atlas_get_width, NULL);
        r[s][1] = API(s, ui_atlas_get_height, NULL);
        r[s][2] = API(s, ui_atlas_get_texture_id, NULL);
        r[s][3] = tok(API(s, ui_atlas_get_data, NULL));
        r[s][4] = API(s, ui_atlas_alloc, NULL, 1, 1, &g_region[s]);
        API(s, ui_atlas_set_region_data, NULL, &g_region[s], (const uint8_t *)"x", 1);
        r[s][5] = API(s, ui_atlas_get_glyph, NULL, key, &g_out_glyph[s]);
        API(s, ui_atlas_add_glyph, NULL, key, &g_glyph[s]);
        API(s, ui_atlas_debug_save, NULL, "null.png");
        r[s][6] = r[s][7] = 0;
    }
    for (int k = 0; k < 8; k++) same_i(r[0][k], r[1][k], "null result");
    compare_logs();
}

int main(void) {
    null_args();
    for (int seed = 1; seed <= SEEDS; seed++) run_seed(seed);
    printf("ui_atlas parity: %d seeds x %d ops, %lu checks, %lu mismatches\n", SEEDS, OPS,
           g_checks, g_mismatches);
    if (g_mismatches && !PARITY_REPORT_ONLY) return 1;
    return 0;
}
