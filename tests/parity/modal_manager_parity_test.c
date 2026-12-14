/*
 * modal_manager_parity_test.c
 *
 * Runs the original modal dialog manager (src/engine/ui/modal_manager.c,
 * built with its 27 exports renamed to c_ref_*) and the Rust port
 * (rust/engine_ui_modal_manager) side by side. The manager calls only the
 * unified allocator, the unified logger and libc free; the first two are
 * recording stubs defined here and shared by both sides (the logger formats
 * each message), free is the real one.
 *
 * Per seed, up to three managers per side plus each side's global manager go
 * through random create, destroy, push, pop, get_top, get_count,
 * has_active_modal, remove, clear, the five backdrop setters, handle_event
 * (random event types and NULL), update (random dt including 0, negatives,
 * NaN and infinities), allocate_z_index, set_base_z_index, set_z_index_step,
 * both render functions, is_blocking_input, get_backdrop_fade,
 * get_top_z_index, get_global, init_global, shutdown_global, direct pokes of
 * fields no setter reaches (intercept_events, fade, opacity, count of the
 * z-index state), and NULL arguments. Dialogs are fake pointers into one
 * array shared by both sides. After every operation the driver compares the
 * return value, the full recorded call stream (each allocation with size,
 * strategy and flags; each formatted log line with level and category) and
 * every field of every live manager, floats by bits (any NaN matches any NaN),
 * padding bytes, and every entry of the dialog array up to its capacity.
 * Allocation failure is injected into create (growth failure is not: C
 * crashes there). Odd seeds fill fresh allocations with 0xA5 instead of
 * zeros, so the never-initialised tail of a grown dialog array is compared
 * too.
 */

#include "include/core/logger.h"
#include "include/core/memory.h"
#include "ui/modal_manager.h"

#include <math.h>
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
#define OPS 400
#define SLOTS 3
#define NDLG 7

_Static_assert(sizeof(Vec4) == 16 && _Alignof(Vec4) == 16, "Vec4 layout");
_Static_assert(sizeof(ModalBackdrop) == 32, "ModalBackdrop layout");
_Static_assert(offsetof(ModalBackdrop, opacity) == 16, "ModalBackdrop layout");
_Static_assert(offsetof(ModalBackdrop, intercept_events) == 20, "ModalBackdrop layout");
_Static_assert(offsetof(ModalBackdrop, fade) == 24, "ModalBackdrop layout");
_Static_assert(sizeof(ModalManager) == 80, "ModalManager layout");
_Static_assert(offsetof(ModalManager, count) == 8, "ModalManager layout");
_Static_assert(offsetof(ModalManager, capacity) == 12, "ModalManager layout");
_Static_assert(offsetof(ModalManager, backdrop) == 16, "ModalManager layout");
_Static_assert(offsetof(ModalManager, base_z_index) == 48, "ModalManager layout");
_Static_assert(offsetof(ModalManager, z_index_step) == 52, "ModalManager layout");
_Static_assert(offsetof(ModalManager, next_z_index) == 56, "ModalManager layout");
_Static_assert(offsetof(ModalManager, intercept_events) == 60, "ModalManager layout");
_Static_assert(offsetof(ModalManager, backdrop_visible) == 61, "ModalManager layout");
_Static_assert(offsetof(ModalManager, animation_speed) == 64, "ModalManager layout");
_Static_assert(offsetof(UIEvent, type) == 0, "UIEvent layout");

ModalManager *c_ref_modal_manager_get_global(void);
ModalManager *c_ref_modal_manager_create(void);
void c_ref_modal_manager_destroy(ModalManager *manager);
void c_ref_modal_manager_init_global(void);
void c_ref_modal_manager_shutdown_global(void);
void c_ref_modal_manager_push(ModalManager *manager, UIDialog *dialog);
UIDialog *c_ref_modal_manager_pop(ModalManager *manager);
UIDialog *c_ref_modal_manager_get_top(const ModalManager *manager);
uint32_t c_ref_modal_manager_get_count(const ModalManager *manager);
bool c_ref_modal_manager_has_active_modal(const ModalManager *manager);
bool c_ref_modal_manager_remove(ModalManager *manager, UIDialog *dialog);
void c_ref_modal_manager_clear(ModalManager *manager);
void c_ref_modal_manager_set_backdrop_color(ModalManager *manager, Vec4 color);
void c_ref_modal_manager_set_backdrop_opacity(ModalManager *manager, float opacity);
void c_ref_modal_manager_set_backdrop_visible(ModalManager *manager, bool visible);
void c_ref_modal_manager_set_backdrop_intercept_events(ModalManager *manager, bool intercept);
void c_ref_modal_manager_set_animation_speed(ModalManager *manager, float speed);
bool c_ref_modal_manager_handle_event(ModalManager *manager, UIEvent *event);
void c_ref_modal_manager_update(ModalManager *manager, float dt);
uint32_t c_ref_modal_manager_allocate_z_index(ModalManager *manager);
void c_ref_modal_manager_set_base_z_index(ModalManager *manager, uint32_t base_index);
void c_ref_modal_manager_set_z_index_step(ModalManager *manager, uint32_t step);
void c_ref_modal_manager_render_backdrop(ModalManager *manager, uint32_t layer);
void c_ref_modal_manager_render_dialogs(ModalManager *manager);
bool c_ref_modal_manager_is_blocking_input(const ModalManager *manager);
float c_ref_modal_manager_get_backdrop_fade(const ModalManager *manager);
uint32_t c_ref_modal_manager_get_top_z_index(const ModalManager *manager);

#define API(side, fn, ...) ((side) == 0 ? c_ref_##fn(__VA_ARGS__) : fn(__VA_ARGS__))
#define API0(side, fn) ((side) == 0 ? c_ref_##fn() : fn())

/* ---- random numbers ---- */
static uint64_t g_rng;
static uint32_t next_u32(void) {
    g_rng ^= g_rng << 13;
    g_rng ^= g_rng >> 7;
    g_rng ^= g_rng << 17;
    return (uint32_t)(g_rng >> 16);
}
static uint32_t below(uint32_t n) { return n ? next_u32() % n : 0; }

static float rand_float(void) {
    switch (below(12)) {
    case 0: return 0.0f;
    case 1: return -0.0f;
    case 2: return below(2) ? INFINITY : -INFINITY;
    case 3: {
        uint32_t bits = 0x7fc00000u | below(0x400000u) | (below(2) ? 0x80000000u : 0u);
        float f;
        memcpy(&f, &bits, 4);
        return f; /* NaN with a payload */
    }
    case 4: return ldexpf((float)(below(2000) + 1), (int)below(260) - 150); /* subnormals too */
    case 5: return 3.0e38f;
    case 6: return -(float)below(100);
    case 7: return (float)below(64) / 64.0f;
    case 8: return (float)below(100000) / 7.0f;
    default: return (float)below(4000) * 0.001f - 1.0f;
    }
}

static uint32_t rand_u32(void) {
    switch (below(6)) {
    case 0: return 0;
    case 1: return 0xFFFFFFFFu - below(64);
    case 2: return next_u32() | (next_u32() << 16);
    default: return below(5000);
    }
}

static uint32_t fbits(float f) {
    uint32_t b;
    memcpy(&b, &f, 4);
    return b;
}
static uint32_t fkey(float f) { return isnan(f) ? 0x7fc00000u : fbits(f); }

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
static int g_alloc_count[2];
static int g_fail_alloc_in[2]; /* fail the n-th next unified_memory_alloc (1 = next) */

static ModalManager *g_mgr[2][SLOTS];
static ModalManager *g_glob[2];
static UIEvent g_event[2];
static char g_dialog_store[NDLG]; /* fake dialogs, shared by both sides */

static UIDialog *dlg(uint32_t k) { return k < NDLG ? (UIDialog *)&g_dialog_store[k] : NULL; }

/* Manager/array pointer token: 0 NULL, 1000+i the newest allocation at that
 * address (free is not intercepted, so an address may be reused; the newest
 * index matches on both sides because both allocate in the same order). */
static long long tok(const void *p) {
    if (!p) return 0;
    for (int i = g_alloc_count[g_side] - 1; i >= 0; i--)
        if (g_allocs[g_side][i] == p) return 1000 + i;
    return 1;
}
/* Dialog-array entry token: 0 NULL, 1+k fake dialog k, else the raw value
 * (the fill pattern of a never-written entry). */
static long long dtok(const void *p) {
    if (!p) return 0;
    for (int k = 0; k < NDLG; k++)
        if (p == &g_dialog_store[k]) return 1 + k;
    return (long long)(uintptr_t)p;
}

/* ---- call recording ---- */
enum { R_ALLOC = 1, R_LOG };

typedef struct {
    int fn;
    long long a[4];
    char s[300];
} Rec;

#define LOG_CAP 4096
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
    if (g_fail_alloc_in[g_side] > 0 && --g_fail_alloc_in[g_side] == 0) {
        if (r) r->a[3] = -1;
        return NULL;
    }
    void *p = malloc(size);
    memset(p, g_fill_pattern ? 0xA5 : 0, size);
    if (g_alloc_count[g_side] < ALLOC_CAP) g_allocs[g_side][g_alloc_count[g_side]++] = p;
    if (r) r->a[3] = tok(p);
    return p;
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

/* ---- state comparison ---- */
static void compare_logs(void) {
    same_i(g_nlog[0], g_nlog[1], "call count");
    int n = g_nlog[0] < g_nlog[1] ? g_nlog[0] : g_nlog[1];
    if (n > LOG_CAP) n = LOG_CAP;
    for (int i = 0; i < n; i++) {
        Rec *c = &g_log[0][i], *r = &g_log[1][i];
        same_i(c->fn, r->fn, "call fn");
        for (int k = 0; k < 4; k++) same_i(c->a[k], r->a[k], "call arg");
        same_s(c->s, r->s, "log text");
    }
    g_nlog[0] = g_nlog[1] = 0;
}

static void compare_mgr(ModalManager *c, ModalManager *r, const char *which) {
    (void)which;
    same_i(c == NULL, r == NULL, "manager null");
    if (!c || !r) return;
    g_side = 0;
    long long tc = tok(c->dialogs);
    g_side = 1;
    long long tr = tok(r->dialogs);
    same_i(tc, tr, "dialogs ptr");
    same_i(c->count, r->count, "count");
    same_i(c->capacity, r->capacity, "capacity");
    for (int k = 0; k < 4; k++) same_i(fkey(c->backdrop.color.e[k]), fkey(r->backdrop.color.e[k]), "backdrop.color");
    same_i(fkey(c->backdrop.opacity), fkey(r->backdrop.opacity), "backdrop.opacity");
    same_i(c->backdrop.intercept_events, r->backdrop.intercept_events, "backdrop.intercept");
    same_i(fkey(c->backdrop.fade), fkey(r->backdrop.fade), "backdrop.fade");
    same_i(c->base_z_index, r->base_z_index, "base_z_index");
    same_i(c->z_index_step, r->z_index_step, "z_index_step");
    same_i(c->next_z_index, r->next_z_index, "next_z_index");
    same_i(c->intercept_events, r->intercept_events, "intercept_events");
    same_i(c->backdrop_visible, r->backdrop_visible, "backdrop_visible");
    same_i(fkey(c->animation_speed), fkey(r->animation_speed), "animation_speed");
    /* padding: after fade, after the two flags, after animation_speed */
    const unsigned char *bc = (const unsigned char *)c, *br = (const unsigned char *)r;
    static const int pad[][2] = {{44, 48}, {62, 64}, {68, 80}};
    for (int p = 0; p < 3; p++)
        for (int b = pad[p][0]; b < pad[p][1]; b++) same_i(bc[b], br[b], "padding");
    if (c->dialogs && r->dialogs && c->capacity == r->capacity)
        for (uint32_t i = 0; i < c->capacity; i++)
            same_i(dtok(c->dialogs[i]), dtok(r->dialogs[i]), "dialogs[i]");
}

static void compare_all(void) {
    compare_logs();
    for (int k = 0; k < SLOTS; k++) compare_mgr(g_mgr[0][k], g_mgr[1][k], "slot");
    compare_mgr(g_glob[0], g_glob[1], "global");
}

/* The manager an op works on: a slot (possibly NULL), NULL, or the global. */
static ModalManager *pick(int side, uint32_t which) {
    if (which < SLOTS) return g_mgr[side][which];
    if (which == SLOTS) return NULL;
    return g_glob[side];
}

static void run_seed(int seed) {
    g_seed = seed;
    g_rng = 0x9E3779B97F4A7C15ull ^ ((uint64_t)seed * 0x100000001B3ull);
    for (int i = 0; i < 4; i++) next_u32();
    g_fill_pattern = seed & 1;
    for (int s = 0; s < 2; s++) {
        g_alloc_count[s] = 0;
        g_fail_alloc_in[s] = 0;
        g_nlog[s] = 0;
        for (int k = 0; k < SLOTS; k++) g_mgr[s][k] = NULL;
    }

    for (g_step = 0; g_step < OPS; g_step++) {
        uint32_t op = below(40);
        uint32_t which = below(SLOTS + 2);
        long long res[2] = {0, 0};

        if (op == 0) {
            g_op = "create";
            uint32_t k = below(SLOTS);
            if (g_mgr[0][k]) continue;
            int fail = below(6) == 0;
            for (int s = 0; s < 2; s++) {
                g_side = s;
                g_fail_alloc_in[s] = fail;
                g_mgr[s][k] = API0(s, modal_manager_create);
                g_fail_alloc_in[s] = 0;
                res[s] = tok(g_mgr[s][k]);
            }
        } else if (op == 1) {
            g_op = "destroy";
            uint32_t k = below(SLOTS + 1); /* SLOTS: NULL */
            for (int s = 0; s < 2; s++) {
                g_side = s;
                API(s, modal_manager_destroy, k < SLOTS ? g_mgr[s][k] : NULL);
                if (k < SLOTS) g_mgr[s][k] = NULL;
            }
        } else if (op <= 10) {
            g_op = "push";
            uint32_t d = below(NDLG + 1);
            for (int s = 0; s < 2; s++) {
                g_side = s;
                API(s, modal_manager_push, pick(s, which), dlg(d));
            }
        } else if (op <= 13) {
            g_op = "pop";
            for (int s = 0; s < 2; s++) {
                g_side = s;
                res[s] = dtok(API(s, modal_manager_pop, pick(s, which)));
            }
        } else if (op == 14) {
            g_op = "get_top/count/active";
            for (int s = 0; s < 2; s++) {
                g_side = s;
                ModalManager *m = pick(s, which);
                res[s] = dtok(API(s, modal_manager_get_top, m)) * 1000000 +
                         (long long)API(s, modal_manager_get_count, m) * 10 +
                         API(s, modal_manager_has_active_modal, m);
            }
        } else if (op <= 17) {
            g_op = "remove";
            uint32_t d = below(NDLG + 1);
            for (int s = 0; s < 2; s++) {
                g_side = s;
                res[s] = API(s, modal_manager_remove, pick(s, which), dlg(d));
            }
        } else if (op == 18) {
            g_op = "clear";
            for (int s = 0; s < 2; s++) {
                g_side = s;
                API(s, modal_manager_clear, pick(s, which));
            }
        } else if (op == 19) {
            g_op = "set_backdrop_color";
            Vec4 v = {.x = rand_float(), .y = rand_float(), .z = rand_float(), .w = rand_float()};
            for (int s = 0; s < 2; s++) {
                g_side = s;
                API(s, modal_manager_set_backdrop_color, pick(s, which), v);
            }
        } else if (op == 20) {
            g_op = "set_backdrop_opacity";
            float f = rand_float();
            for (int s = 0; s < 2; s++) {
                g_side = s;
                API(s, modal_manager_set_backdrop_opacity, pick(s, which), f);
            }
        } else if (op == 21) {
            g_op = "set_visible/intercept";
            uint32_t v = below(4);
            for (int s = 0; s < 2; s++) {
                g_side = s;
                if (v & 2)
                    API(s, modal_manager_set_backdrop_visible, pick(s, which), v & 1);
                else
                    API(s, modal_manager_set_backdrop_intercept_events, pick(s, which), v & 1);
            }
        } else if (op == 22) {
            g_op = "set_animation_speed";
            float f = rand_float();
            for (int s = 0; s < 2; s++) {
                g_side = s;
                API(s, modal_manager_set_animation_speed, pick(s, which), f);
            }
        } else if (op == 23) {
            g_op = "handle_event";
            int null_ev = below(4) == 0;
            uint32_t type = below(3) ? below(25) : next_u32();
            for (int s = 0; s < 2; s++) {
                g_side = s;
                memset(&g_event[s], 0, sizeof g_event[s]);
                g_event[s].type = (UIEventType)type;
                res[s] = API(s, modal_manager_handle_event, pick(s, which),
                             null_ev ? NULL : &g_event[s]);
            }
        } else if (op <= 26) {
            g_op = "update";
            float dt = below(2) ? rand_float() : (float)(below(40) + 1) / 64.0f;
            for (int s = 0; s < 2; s++) {
                g_side = s;
                API(s, modal_manager_update, pick(s, which), dt);
            }
        } else if (op == 27) {
            g_op = "allocate_z_index";
            for (int s = 0; s < 2; s++) {
                g_side = s;
                res[s] = API(s, modal_manager_allocate_z_index, pick(s, which));
            }
        } else if (op == 28) {
            g_op = "set_base/step";
            uint32_t v = rand_u32();
            int base = below(2);
            for (int s = 0; s < 2; s++) {
                g_side = s;
                if (base)
                    API(s, modal_manager_set_base_z_index, pick(s, which), v);
                else
                    API(s, modal_manager_set_z_index_step, pick(s, which), v);
            }
        } else if (op <= 30) {
            g_op = "render";
            uint32_t layer = rand_u32();
            for (int s = 0; s < 2; s++) {
                g_side = s;
                API(s, modal_manager_render_backdrop, pick(s, which), layer);
                API(s, modal_manager_render_dialogs, pick(s, which));
            }
        } else if (op == 31) {
            g_op = "queries";
            for (int s = 0; s < 2; s++) {
                g_side = s;
                ModalManager *m = pick(s, which);
                res[s] = (long long)fkey(API(s, modal_manager_get_backdrop_fade, m)) * 2 +
                         API(s, modal_manager_is_blocking_input, m);
            }
            long long z[2];
            for (int s = 0; s < 2; s++) {
                g_side = s;
                z[s] = API(s, modal_manager_get_top_z_index, pick(s, which));
            }
            same_i(z[0], z[1], "get_top_z_index");
        } else if (op == 32) {
            g_op = "get_global";
            int fail = below(8) == 0;
            for (int s = 0; s < 2; s++) {
                g_side = s;
                g_fail_alloc_in[s] = fail;
                g_glob[s] = API0(s, modal_manager_get_global);
                g_fail_alloc_in[s] = 0;
                res[s] = tok(g_glob[s]);
            }
        } else if (op == 33) {
            g_op = "init_global+get_global";
            for (int s = 0; s < 2; s++) {
                g_side = s;
                API0(s, modal_manager_init_global);
                g_glob[s] = API0(s, modal_manager_get_global);
                res[s] = tok(g_glob[s]);
            }
        } else if (op == 34) {
            g_op = "shutdown_global";
            for (int s = 0; s < 2; s++) {
                g_side = s;
                API0(s, modal_manager_shutdown_global);
                g_glob[s] = NULL;
            }
        } else if (op == 35) {
            g_op = "poke";
            ModalManager *m0 = pick(0, which), *m1 = pick(1, which);
            if (!m0 || !m1) continue;
            uint32_t what = below(3);
            uint32_t v = next_u32();
            float f = rand_float();
            for (int s = 0; s < 2; s++) {
                ModalManager *m = s ? m1 : m0;
                switch (what) {
                case 0: m->intercept_events = v & 1; break;
                case 1: m->backdrop.fade = f; break;
                default: m->backdrop.opacity = f; break;
                }
            }
        } else {
            g_op = "push burst";
            uint32_t n = below(12);
            for (uint32_t i = 0; i < n; i++) {
                uint32_t d = below(NDLG);
                for (int s = 0; s < 2; s++) {
                    g_side = s;
                    API(s, modal_manager_push, pick(s, which), dlg(d));
                }
            }
        }
        same_i(res[0], res[1], "result");
        compare_all();
    }

    g_op = "teardown";
    for (int s = 0; s < 2; s++) {
        g_side = s;
        for (int k = 0; k < SLOTS; k++) {
            API(s, modal_manager_destroy, g_mgr[s][k]);
            g_mgr[s][k] = NULL;
        }
        if (seed % 3 == 0) {
            API0(s, modal_manager_shutdown_global);
            g_glob[s] = NULL;
        }
    }
    compare_all();
}

static void null_args(void) {
    g_seed = -1;
    g_step = 0;
    g_op = "null args";
    Vec4 v = {.x = 1, .y = 2, .z = 3, .w = 4};
    UIEvent ev = {0};
    long long r[2][9];
    for (int s = 0; s < 2; s++) {
        g_side = s;
        API(s, modal_manager_destroy, NULL);
        API(s, modal_manager_push, NULL, dlg(0));
        r[s][0] = dtok(API(s, modal_manager_pop, NULL));
        r[s][1] = dtok(API(s, modal_manager_get_top, NULL));
        r[s][2] = API(s, modal_manager_get_count, NULL);
        r[s][3] = API(s, modal_manager_has_active_modal, NULL);
        r[s][4] = API(s, modal_manager_remove, NULL, dlg(0));
        API(s, modal_manager_clear, NULL);
        API(s, modal_manager_set_backdrop_color, NULL, v);
        API(s, modal_manager_set_backdrop_opacity, NULL, 0.5f);
        API(s, modal_manager_set_backdrop_visible, NULL, false);
        API(s, modal_manager_set_backdrop_intercept_events, NULL, false);
        API(s, modal_manager_set_animation_speed, NULL, 1.0f);
        r[s][5] = API(s, modal_manager_handle_event, NULL, &ev);
        API(s, modal_manager_update, NULL, 1.0f);
        r[s][6] = API(s, modal_manager_allocate_z_index, NULL);
        API(s, modal_manager_set_base_z_index, NULL, 5);
        API(s, modal_manager_set_z_index_step, NULL, 5);
        API(s, modal_manager_render_backdrop, NULL, 1);
        API(s, modal_manager_render_dialogs, NULL);
        r[s][7] = API(s, modal_manager_is_blocking_input, NULL) * 1000 +
                  API(s, modal_manager_get_top_z_index, NULL);
        r[s][8] = fkey(API(s, modal_manager_get_backdrop_fade, NULL));
    }
    for (int k = 0; k < 9; k++) same_i(r[0][k], r[1][k], "null result");
    compare_logs();
}

int main(void) {
    null_args();
    for (int seed = 1; seed <= SEEDS; seed++) run_seed(seed);
    g_op = "final shutdown";
    for (int s = 0; s < 2; s++) {
        g_side = s;
        API0(s, modal_manager_shutdown_global);
    }
    compare_logs();
    printf("modal_manager parity: %d seeds x %d ops, %lu checks, %lu mismatches\n", SEEDS, OPS,
           g_checks, g_mismatches);
    if (g_mismatches && !PARITY_REPORT_ONLY) return 1;
    return 0;
}
