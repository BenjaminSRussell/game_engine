/*
 * ui_animation_parity_test.c
 *
 * Runs the original UI animation module (src/engine/ui/ui_animation.c, built
 * with its thirty exports renamed to c_ref_*) and the Rust port
 * (rust/engine_ui_animation) side by side. Each side keeps its own active
 * list. Everything the module calls is a recording stub defined here and
 * shared by both sides: the widget.c setters and getters (writing the widget
 * fields), the unified allocator (with failure injection; freed blocks are
 * quarantined until the end of the seed so pointer tokens stay stable) and
 * the unified logger (which formats each message).
 *
 * Phase 1, the easing sweep: for every easing type (0..15, including the
 * custom bezier with random control points and two unknown types) and
 * thousands of t values in [0, 1] plus boundary and special values, a float
 * tween 0 -> 1 is bound to a float, played and updated by exactly t, so the
 * bound float is the eased value; it is compared by bits.
 *
 * Phase 2, random operations: per seed (400 seeds x 250 operations), up to SLOTS animations per side go
 * through random create, destroy, cancel, set_float/vec2/vec4, set_easing,
 * set_bezier_curve, bind_float/vec2/vec4, add_keyframe_float/vec2/vec4,
 * set_delay, set_loop, set_callback, play, stop, pause, resume, chain,
 * update (with completion callbacks that destroy their animation, create a
 * new one, replay it or clear their callback), ui_animate_fade/move/resize,
 * ui_transition_screen (every type, with and without a current screen),
 * auto_destroy changes, destroy_all, init and NULL arguments. After every
 * operation the driver compares the return value, the full recorded call
 * stream (each stub call with its arguments, floats by bits, pointers as
 * allocation indices, each formatted log line, each callback with its
 * arguments), every field of every animation ever allocated (keyframes
 * included), the widgets and the bound float/Vec2/Vec4 targets. Floats are
 * compared by bits, except that any NaN matches any NaN (fkey). Only the x/y
 * lanes of Vec2 values are compared where C leaves the upper lanes
 * uninitialised (see the crate docs).
 *
 * The driver keeps to what the C code can do safely: it never destroys an
 * animation that another one still sequences (C would free it twice), never
 * chains to an animation that is already sequenced, never fades a NULL
 * widget and never makes the transition's own allocation fail (C writes
 * through it unchecked).
 */

#include "include/core/logger.h"
#include "include/core/memory/unified_memory_allocator.h"
#include "ui/ui_animation.h"
#include "ui/widgets/widget.h"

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
#define OPS 250
#define SLOTS 6
#define NW 3

_Static_assert(sizeof(Vec2) == 16 && _Alignof(Vec2) == 16, "Vec2 layout");
_Static_assert(sizeof(Vec4) == 16 && _Alignof(Vec4) == 16, "Vec4 layout");
_Static_assert(sizeof(Widget) == 352, "Widget layout");
_Static_assert(offsetof(Widget, position) == 48, "Widget layout");
_Static_assert(offsetof(Widget, size) == 64, "Widget layout");
_Static_assert(offsetof(Widget, background_color) == 128, "Widget layout");
_Static_assert(offsetof(Widget, opacity) == 184, "Widget layout");
_Static_assert(offsetof(Widget, visible) == 192, "Widget layout");
_Static_assert(offsetof(Widget, handle_event) == 336, "Widget layout");
_Static_assert(sizeof(UIKeyframe) == 48, "UIKeyframe layout");
_Static_assert(offsetof(UIKeyframe, value) == 16, "UIKeyframe layout");
_Static_assert(offsetof(UIKeyframe, easing) == 32, "UIKeyframe layout");
_Static_assert(sizeof(UIAnimation) == 160, "UIAnimation layout");
_Static_assert(offsetof(UIAnimation, custom_target) == 16, "UIAnimation layout");
_Static_assert(offsetof(UIAnimation, easing) == 24, "UIAnimation layout");
_Static_assert(offsetof(UIAnimation, bezier_p2_y) == 40, "UIAnimation layout");
_Static_assert(offsetof(UIAnimation, values) == 48, "UIAnimation layout");
_Static_assert(offsetof(UIAnimation, keyframes) == 80, "UIAnimation layout");
_Static_assert(offsetof(UIAnimation, keyframe_capacity) == 92, "UIAnimation layout");
_Static_assert(offsetof(UIAnimation, duration) == 96, "UIAnimation layout");
_Static_assert(offsetof(UIAnimation, delay) == 104, "UIAnimation layout");
_Static_assert(offsetof(UIAnimation, is_playing) == 108, "UIAnimation layout");
_Static_assert(offsetof(UIAnimation, auto_destroy) == 113, "UIAnimation layout");
_Static_assert(offsetof(UIAnimation, on_complete) == 120, "UIAnimation layout");
_Static_assert(offsetof(UIAnimation, user_data) == 128, "UIAnimation layout");
_Static_assert(offsetof(UIAnimation, next_in_sequence) == 136, "UIAnimation layout");
_Static_assert(offsetof(UIAnimation, next) == 144, "UIAnimation layout");

void c_ref_ui_animation_init(void);
void c_ref_ui_animation_shutdown(void);
void c_ref_ui_animation_update(float delta_time);
UIAnimation *c_ref_ui_animation_create(Widget *target, UIAnimationProperty property, float duration);
void c_ref_ui_animation_destroy(UIAnimation *anim);
void c_ref_ui_animation_destroy_all(void);
void c_ref_ui_animation_chain(UIAnimation *first, UIAnimation *next);
void c_ref_ui_animation_set_float(UIAnimation *anim, float start, float end);
void c_ref_ui_animation_set_vec2(UIAnimation *anim, Vec2 start, Vec2 end);
void c_ref_ui_animation_set_vec4(UIAnimation *anim, Vec4 start, Vec4 end);
void c_ref_ui_animation_set_easing(UIAnimation *anim, UIEasingType easing);
void c_ref_ui_animation_set_bezier_curve(UIAnimation *anim, float p1x, float p1y, float p2x,
                                         float p2y);
void c_ref_ui_animation_bind_float(UIAnimation *anim, float *target);
void c_ref_ui_animation_bind_vec2(UIAnimation *anim, Vec2 *target);
void c_ref_ui_animation_bind_vec4(UIAnimation *anim, Vec4 *target);
void c_ref_ui_animation_add_keyframe_float(UIAnimation *anim, float time, float value,
                                           UIEasingType easing);
void c_ref_ui_animation_add_keyframe_vec2(UIAnimation *anim, float time, Vec2 value,
                                          UIEasingType easing);
void c_ref_ui_animation_add_keyframe_vec4(UIAnimation *anim, float time, Vec4 value,
                                          UIEasingType easing);
void c_ref_ui_animation_set_delay(UIAnimation *anim, float delay);
void c_ref_ui_animation_set_loop(UIAnimation *anim, bool loop, bool ping_pong);
void c_ref_ui_animation_set_callback(UIAnimation *anim, UIAnimationCallback callback,
                                     void *user_data);
void c_ref_ui_animation_play(UIAnimation *anim);
void c_ref_ui_animation_stop(UIAnimation *anim);
void c_ref_ui_animation_pause(UIAnimation *anim);
void c_ref_ui_animation_resume(UIAnimation *anim);
void c_ref_ui_animation_cancel(UIAnimation *anim);
UIAnimation *c_ref_ui_animate_fade(Widget *widget, float target_opacity, float duration,
                                   UIEasingType easing);
UIAnimation *c_ref_ui_animate_move(Widget *widget, Vec2 target_pos, float duration,
                                   UIEasingType easing);
UIAnimation *c_ref_ui_animate_resize(Widget *widget, Vec2 target_size, float duration,
                                     UIEasingType easing);
void c_ref_ui_transition_screen(Widget *current_screen, Widget *next_screen, UITransitionType type,
                                float duration);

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

static float from_bits(uint32_t b) {
    float f;
    memcpy(&f, &b, 4);
    return f;
}
static uint32_t fbits(float f) {
    uint32_t b;
    memcpy(&b, &f, 4);
    return b;
}
static uint32_t fkey(float f) { return isnan(f) ? 0x7fc00000u : fbits(f); }

static float rand_special(void) {
    switch (below(8)) {
    case 0: return 0.0f;
    case 1: return -0.0f;
    case 2: return below(2) ? INFINITY : -INFINITY;
    case 3: return from_bits(0x7fc00000u | below(0x400000u) | (below(2) ? 0x80000000u : 0u));
    case 4: return ldexpf((float)(below(2000) + 1), (int)below(260) - 150);
    case 5: return 3.0e38f;
    case 6: return 1.0f;
    default: return -1.0f;
    }
}
static float rand_float(void) {
    switch (below(10)) {
    case 0: return rand_special();
    case 1: return (float)below(100000) / 7.0f - 5000.0f;
    case 2: return (float)below(64);
    default: return (float)below(4000) * 0.25f - 500.0f;
    }
}
/* A time or a curve parameter: mostly in [-0.25, 1.25]. */
static float rand_unit(void) {
    switch (below(16)) {
    case 0: return rand_special();
    case 1: return 0.0f;
    case 2: return 1.0f;
    case 3: return 0.5f;
    case 4: return (float)below(1u << 24) / (float)(1u << 24) * 1.5f - 0.25f;
    default: return (float)below(1u << 20) / (float)(1u << 20);
    }
}
static float rand_dur(void) {
    switch (below(16)) {
    case 0: return rand_special();
    case 1: return 0.0f;
    case 2: return 0.00005f;
    case 3: return -(float)below(3);
    default: return 0.05f + (float)below(2000) / 1000.0f;
    }
}
static float rand_dt(void) {
    switch (below(24)) {
    case 0: return rand_special();
    case 1: return 0.0f;
    case 2: return -0.1f;
    case 3: return 5.0f;
    case 4: return 0.016f;
    default: return (float)(below(600) + 1) / 1000.0f;
    }
}
/* A Vec2 with all sixteen bytes defined. `(Vec2){.x = x, .y = y}` leaves the
 * upper eight bytes of the union unspecified, and C copies whole unions. */
static Vec2 v2(float x, float y) {
    Vec2 r;
    memset(&r, 0, sizeof r);
    r.x = x;
    r.y = y;
    return r;
}
static Vec2 rand_v2(void) { return v2(rand_float(), rand_float()); }
static Vec4 rand_v4(void) {
    return (Vec4){.x = rand_float(), .y = rand_float(), .z = rand_float(), .w = rand_float()};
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
static void same_f(float c, float r, const char *what) { same_i(fkey(c), fkey(r), what); }

/* ---- per-side state shared by the stubs ---- */
static int g_side; /* 0 = C reference, 1 = Rust */
static int g_fill_pattern;

#define ALLOC_CAP 8192
typedef struct {
    void *p;
    size_t size;
    int dead;
} Block;
static Block g_blocks[2][ALLOC_CAP];
static int g_nblocks[2];
static int g_live[2];
static int g_fail_alloc_in[2]; /* fail the n-th next alloc/realloc (1 = next) */

static Widget g_w[2][NW];
static float g_tf[2][2];
static Vec2 g_tv2[2][2];
static Vec4 g_tv4[2][2];
static UIAnimation *g_an[2][SLOTS];

/* Pointer token: 0 NULL, 1000+i allocation i (live or freed), 10+i widget i,
 * 20.. bound targets, 5000+v small integers (user data), 1 anything else. */
static long long tok(const void *p) {
    if (!p) return 0;
    for (int i = g_nblocks[g_side] - 1; i >= 0; i--)
        if (g_blocks[g_side][i].p == p) return 1000 + i;
    for (int i = 0; i < NW; i++)
        if (p == &g_w[g_side][i]) return 10 + i;
    for (int i = 0; i < 2; i++) {
        if (p == &g_tf[g_side][i]) return 20 + i;
        if (p == &g_tv2[g_side][i]) return 22 + i;
        if (p == &g_tv4[g_side][i]) return 24 + i;
    }
    if ((uintptr_t)p < 4096) return 5000 + (long long)(uintptr_t)p;
    return 1;
}

/* ---- call recording ---- */
enum {
    R_ALLOC = 1, R_REALLOC, R_FREE, R_LOG, R_OPACITY, R_GET_POS, R_SET_POS, R_GET_SIZE,
    R_SET_SIZE, R_BG, R_TEXT, R_BORDER, R_VISIBLE, R_CALLBACK
};

typedef struct {
    int fn;
    long long a[6];
    char s[128];
} Rec;

#define LOG_CAP 2048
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

static int fail_now(void) {
    return g_fail_alloc_in[g_side] > 0 && --g_fail_alloc_in[g_side] == 0;
}

static void *new_block(size_t size) {
    void *p = malloc(size ? size : 1);
    memset(p, g_fill_pattern ? 0xA5 : 0x5A, size);
    if (g_nblocks[g_side] < ALLOC_CAP) {
        Block *b = &g_blocks[g_side][g_nblocks[g_side]++];
        b->p = p;
        b->size = size;
        b->dead = 0;
    }
    g_live[g_side]++;
    return p;
}

/* Quarantine: the block stays allocated (so its address is not reused and
 * its token stays stable) and is freed at the end of the seed. */
static void kill_block(void *ptr) {
    for (int i = 0; i < g_nblocks[g_side]; i++)
        if (g_blocks[g_side][i].p == ptr && !g_blocks[g_side][i].dead) {
            g_blocks[g_side][i].dead = 1;
            g_live[g_side]--;
            break;
        }
    for (int k = 0; k < SLOTS; k++)
        if (g_an[g_side][k] == ptr) g_an[g_side][k] = NULL;
}

static Block *find_block(const void *p) {
    for (int i = 0; i < g_nblocks[g_side]; i++)
        if (g_blocks[g_side][i].p == p) return &g_blocks[g_side][i];
    return NULL;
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
    if (fail_now()) {
        if (r) r->a[3] = -1;
        return NULL;
    }
    void *p = new_block(size);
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
    if (fail_now()) {
        if (r) r->a[3] = -1;
        return NULL;
    }
    Block *old = ptr ? find_block(ptr) : NULL;
    size_t old_size = old ? old->size : 0;
    void *p = new_block(new_size);
    if (ptr) {
        memcpy(p, ptr, old_size < new_size ? old_size : new_size);
        kill_block(ptr);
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
    if (ptr) kill_block(ptr);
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
    int n = snprintf(r->s, 64, "%s|", format);
    va_list ap;
    va_start(ap, format);
    vsnprintf(r->s + n, sizeof r->s - (size_t)n, format, ap);
    va_end(ap);
}

/* ---- widget.c stubs: record, then write the field (Vec2 x/y only) ---- */
void widget_set_opacity(Widget *w, float opacity) {
    Rec *r = rec(R_OPACITY);
    if (r) {
        r->a[0] = tok(w);
        r->a[1] = fkey(opacity);
    }
    if (w) w->opacity = opacity;
}
Vec2 widget_get_position(const Widget *w) {
    Rec *r = rec(R_GET_POS);
    if (r) r->a[0] = tok(w);
    return w ? v2(w->position.x, w->position.y) : v2(0, 0);
}
void widget_set_position(Widget *w, Vec2 p) {
    Rec *r = rec(R_SET_POS);
    if (r) {
        r->a[0] = tok(w);
        r->a[1] = fkey(p.x);
        r->a[2] = fkey(p.y);
    }
    if (w) w->position = v2(p.x, p.y);
}
Vec2 widget_get_size(const Widget *w) {
    Rec *r = rec(R_GET_SIZE);
    if (r) r->a[0] = tok(w);
    return w ? v2(w->size.x, w->size.y) : v2(0, 0);
}
void widget_set_size(Widget *w, Vec2 s) {
    Rec *r = rec(R_SET_SIZE);
    if (r) {
        r->a[0] = tok(w);
        r->a[1] = fkey(s.x);
        r->a[2] = fkey(s.y);
    }
    if (w) w->size = v2(s.x, s.y);
}
static void rec_color(int fn, Widget *w, Vec4 c, Vec4 *field) {
    Rec *r = rec(fn);
    if (r) {
        r->a[0] = tok(w);
        for (int k = 0; k < 4; k++) r->a[1 + k] = fkey(c.e[k]);
    }
    if (w) *field = c;
}
void widget_set_background_color(Widget *w, Vec4 c) {
    rec_color(R_BG, w, c, w ? &w->background_color : NULL);
}
void widget_set_text_color(Widget *w, Vec4 c) { rec_color(R_TEXT, w, c, w ? &w->text_color : NULL); }
void widget_set_border_color(Widget *w, Vec4 c) {
    rec_color(R_BORDER, w, c, w ? &w->border_color : NULL);
}
void widget_set_visible(Widget *w, bool visible) {
    Rec *r = rec(R_VISIBLE);
    if (r) {
        r->a[0] = tok(w);
        r->a[1] = visible;
    }
    if (w) w->visible = visible;
}

/* ---- completion callbacks ---- */
static int g_cb_mode; /* 0 record, 1 destroy self, 2 create one, 3 replay self, 4 clear cb */
static int g_cb_depth;

static void record_cb(int id, UIAnimation *anim, void *ud) {
    Rec *r = rec(R_CALLBACK);
    if (!r) return;
    r->a[0] = id;
    r->a[1] = tok(anim);
    r->a[2] = tok(ud);
    r->a[3] = anim ? anim->is_finished : -1;
    r->a[4] = anim ? anim->is_playing : -1;
    r->a[5] = g_cb_mode;
}

static void on_done_a(UIAnimation *anim, void *ud) {
    record_cb(1, anim, ud);
    if (g_cb_depth) return;
    g_cb_depth++;
    switch (g_cb_mode) {
    case 1: API(g_side, ui_animation_destroy, anim); break;
    case 2: API(g_side, ui_animation_create, &g_w[g_side][0], UI_ANIM_OPACITY, 1.0f); break;
    case 3: API(g_side, ui_animation_play, anim); break;
    case 4: API(g_side, ui_animation_set_callback, anim, NULL, NULL); break;
    default: break;
    }
    g_cb_depth--;
}
static void on_done_b(UIAnimation *anim, void *ud) { record_cb(2, anim, ud); }

static UIAnimationCallback pick_cb(uint32_t k) {
    return k == 0 ? NULL : k == 1 ? on_done_a : on_done_b;
}
static long long cb_id(UIAnimationCallback f) {
    return f == NULL ? 0 : f == on_done_a ? 1 : f == on_done_b ? 2 : 3;
}

/* ---- comparing the two sides ---- */
static unsigned long g_seen[R_CALLBACK + 1]; /* coverage: recorded calls by kind (C side) */
static unsigned long g_seen_cb_mode[5];

static void compare_logs(void) {
    same_i(g_nlog[0], g_nlog[1], "call count");
    int n = g_nlog[0] < g_nlog[1] ? g_nlog[0] : g_nlog[1];
    if (n > LOG_CAP) n = LOG_CAP;
    for (int i = 0; i < n; i++) {
        Rec *c = &g_log[0][i], *r = &g_log[1][i];
        if (c->fn > 0 && c->fn <= R_CALLBACK) g_seen[c->fn]++;
        if (c->fn == R_CALLBACK && c->a[0] == 1) g_seen_cb_mode[c->a[5]]++;
        char what[64];
        snprintf(what, sizeof what, "call %d fn", i);
        same_i(c->fn, r->fn, what);
        for (int k = 0; k < 6; k++) {
            snprintf(what, sizeof what, "call %d (fn %d) arg %d", i, c->fn, k);
            same_i(c->a[k], r->a[k], what);
        }
        snprintf(what, sizeof what, "call %d (fn %d) text", i, c->fn);
        same_s(c->s, r->s, what);
    }
    g_nlog[0] = g_nlog[1] = 0;
}

static long long tok_side(int side, const void *p) {
    int s = g_side;
    g_side = side;
    long long t = tok(p);
    g_side = s;
    return t;
}

static void compare_anim(const UIAnimation *c, const UIAnimation *r) {
#define TOK(field, what) same_i(tok_side(0, c->field), tok_side(1, r->field), what)
    TOK(target, "target");
    same_i(c->property, r->property, "property");
    same_i(c->mode, r->mode, "mode");
    TOK(custom_target, "custom_target");
    same_i(c->easing, r->easing, "easing");
    same_f(c->bezier_p1_x, r->bezier_p1_x, "bezier_p1_x");
    same_f(c->bezier_p1_y, r->bezier_p1_y, "bezier_p1_y");
    same_f(c->bezier_p2_x, r->bezier_p2_x, "bezier_p2_x");
    same_f(c->bezier_p2_y, r->bezier_p2_y, "bezier_p2_y");
    const float *cv = (const float *)&c->values, *rv = (const float *)&r->values;
    for (int k = 0; k < 8; k++) {
        char what[32];
        snprintf(what, sizeof what, "values lane %d", k);
        same_f(cv[k], rv[k], what);
    }
    TOK(keyframes, "keyframes");
    same_i(c->keyframe_count, r->keyframe_count, "keyframe_count");
    same_i(c->keyframe_capacity, r->keyframe_capacity, "keyframe_capacity");
    if (c->keyframes && r->keyframes && c->keyframe_count == r->keyframe_count) {
        for (uint32_t i = 0; i < c->keyframe_count; i++) {
            const UIKeyframe *a = &c->keyframes[i], *b = &r->keyframes[i];
            same_f(a->time, b->time, "keyframe time");
            for (int k = 0; k < 4; k++) same_f(a->value.v4.e[k], b->value.v4.e[k], "keyframe value");
            same_i(a->easing, b->easing, "keyframe easing");
        }
    }
    same_f(c->duration, r->duration, "duration");
    same_f(c->elapsed, r->elapsed, "elapsed");
    same_f(c->delay, r->delay, "delay");
    same_i(c->is_playing, r->is_playing, "is_playing");
    same_i(c->is_finished, r->is_finished, "is_finished");
    same_i(c->loop, r->loop, "loop");
    same_i(c->ping_pong, r->ping_pong, "ping_pong");
    same_i(c->reverse, r->reverse, "reverse");
    same_i(c->auto_destroy, r->auto_destroy, "auto_destroy");
    same_i(cb_id(c->on_complete), cb_id(r->on_complete), "on_complete");
    TOK(user_data, "user_data");
    TOK(next_in_sequence, "next_in_sequence");
    TOK(next, "next");
#undef TOK
}

static void compare_all(void) {
    compare_logs();
    same_i(g_live[0], g_live[1], "live blocks");
    same_i(g_nblocks[0], g_nblocks[1], "block count");
    int n = g_nblocks[0] < g_nblocks[1] ? g_nblocks[0] : g_nblocks[1];
    for (int i = 0; i < n; i++) {
        Block *a = &g_blocks[0][i], *b = &g_blocks[1][i];
        same_i(a->dead, b->dead, "block dead");
        same_i((long long)a->size, (long long)b->size, "block size");
        if (!a->dead && !b->dead && a->size == sizeof(UIAnimation) && b->size == a->size)
            compare_anim(a->p, b->p);
    }
    for (int k = 0; k < SLOTS; k++)
        same_i(tok_side(0, g_an[0][k]), tok_side(1, g_an[1][k]), "slot");
    for (int i = 0; i < NW; i++) {
        Widget *a = &g_w[0][i], *b = &g_w[1][i];
        same_f(a->position.x, b->position.x, "widget position");
        same_f(a->position.y, b->position.y, "widget position");
        same_f(a->size.x, b->size.x, "widget size");
        same_f(a->size.y, b->size.y, "widget size");
        same_f(a->opacity, b->opacity, "widget opacity");
        for (int k = 0; k < 4; k++) {
            same_f(a->background_color.e[k], b->background_color.e[k], "widget background");
            same_f(a->text_color.e[k], b->text_color.e[k], "widget text color");
            same_f(a->border_color.e[k], b->border_color.e[k], "widget border color");
        }
        same_i(a->visible, b->visible, "widget visible");
    }
    for (int i = 0; i < 2; i++) {
        same_f(g_tf[0][i], g_tf[1][i], "float target");
        same_f(g_tv2[0][i].x, g_tv2[1][i].x, "vec2 target");
        same_f(g_tv2[0][i].y, g_tv2[1][i].y, "vec2 target");
        for (int k = 0; k < 4; k++) same_f(g_tv4[0][i].e[k], g_tv4[1][i].e[k], "vec4 target");
    }
}

/* Does any live animation on this side sequence `p`? */
static int referenced(int side, const UIAnimation *p) {
    if (!p) return 0;
    for (int i = 0; i < g_nblocks[side]; i++) {
        Block *b = &g_blocks[side][i];
        if (b->dead || b->size != sizeof(UIAnimation)) continue;
        const UIAnimation *a = b->p;
        if (a != p && a->next_in_sequence == p) return 1;
    }
    return 0;
}

static void end_seed_memory(void) {
    for (int s = 0; s < 2; s++) {
        for (int i = 0; i < g_nblocks[s]; i++) free(g_blocks[s][i].p);
        g_nblocks[s] = 0;
        g_live[s] = 0;
        for (int k = 0; k < SLOTS; k++) g_an[s][k] = NULL;
    }
}

/* ---- phase 1: easing sweep ---- */
static float sweep_t(int i) {
    static const float fixed[] = {0.0f, 1.0f, 0.5f, 0.25f, 0.75f, 0.999999f, 1e-30f, 1.4e-45f,
                                  0.49999997f, 0.50000006f, 1.0f / 2.75f, 2.0f / 2.75f,
                                  2.5f / 2.75f, 0.99999994f};
    static const float bounds[4] = {1.0f / 2.75f, 2.0f / 2.75f, 2.5f / 2.75f, 0.5f};
    int nf = (int)(sizeof fixed / sizeof fixed[0]);
    if (i < nf) return fixed[i];
    i -= nf;
    if (i < 4097) return (float)i / 4096.0f; /* the grid k/4096, 0 and 1 included */
    i -= 4097;
    if (i < 64) /* the eight floats either side of each bounce/in-out boundary */
        return from_bits(fbits(bounds[i % 4]) + (uint32_t)(i / 4 - 8));
    return (float)below(1u << 24) / (float)(1u << 24);
}

static void easing_sweep(void) {
    g_seed = 0;
    g_op = "easing sweep";
    g_rng = 0x9e3779b97f4a7c15ull;
    const int N = 4097 + 64 + 14 + 2000;
    for (int e = 0; e < 16; e++) {
        for (int i = 0; i < N; i++) {
            g_step = e * 100000 + i;
            float t = sweep_t(i);
            if (!(t >= 0.0f && t <= 1.0f)) t = 0.0f; /* elapsed = t, so final_t = t */
            float bz[4] = {rand_unit(), rand_unit(), rand_unit(), rand_unit()};
            if (below(4)) {
                bz[0] = fabsf(bz[0]);
                bz[2] = fabsf(bz[2]);
            }
            for (int s = 0; s < 2; s++) {
                g_side = s;
                g_tf[s][0] = -7.0f;
                UIAnimation *a = API(s, ui_animation_create, NULL, UI_ANIM_OPACITY, 1.0f);
                API(s, ui_animation_bind_float, a, &g_tf[s][0]);
                API(s, ui_animation_set_float, a, 0.0f, 1.0f);
                if (e == UI_EASE_CUSTOM_BEZIER)
                    API(s, ui_animation_set_bezier_curve, a, bz[0], bz[1], bz[2], bz[3]);
                else
                    API(s, ui_animation_set_easing, a, (UIEasingType)e);
                API(s, ui_animation_play, a);
                API(s, ui_animation_update, t);
                API(s, ui_animation_destroy, a);
            }
            same_f(g_tf[0][0], g_tf[1][0], "eased value");
            compare_logs();
        }
        end_seed_memory();
    }
}

/* ---- phase 2: random operations ---- */
static void reset_world(void) {
    for (int i = 0; i < NW; i++) {
        Widget w;
        memset(&w, 0, sizeof w);
        w.position = v2((float)below(800), (float)below(600));
        w.size = v2((float)(below(400) + 1), (float)(below(300) + 1));
        if (below(10) == 0) w.size = rand_v2();
        w.opacity = below(4) ? 1.0f : rand_unit();
        w.background_color = rand_v4();
        w.text_color = rand_v4();
        w.border_color = rand_v4();
        w.visible = below(2);
        for (int s = 0; s < 2; s++) g_w[s][i] = w;
    }
    for (int i = 0; i < 2; i++) {
        float f = rand_float();
        Vec2 a = rand_v2();
        Vec4 b = rand_v4();
        for (int s = 0; s < 2; s++) {
            g_tf[s][i] = f;
            g_tv2[s][i] = a;
            g_tv4[s][i] = b;
        }
    }
}

static Widget *pick_widget(int s, uint32_t k) { return k < NW ? &g_w[s][k] : NULL; }

static void run_seed(int seed) {
    g_seed = seed;
    g_rng = 0x2545F4914F6CDD1Dull ^ ((uint64_t)seed * 0x9E3779B97F4A7C15ull);
    g_fill_pattern = seed & 1;
    reset_world();
    for (int s = 0; s < 2; s++) {
        g_side = s;
        API0(s, ui_animation_init);
    }

    for (g_step = 0; g_step < OPS; g_step++) {
        int k = (int)below(SLOTS);
        UIAnimation *A[2] = {g_an[0][k], g_an[1][k]};
        int same_live = (A[0] != NULL) == (A[1] != NULL);
        uint32_t op = below(30);
        long long ret[2] = {0, 0};

        if (!same_live) {
            /* Already reported; drop the slot so neither side is misused. */
            g_an[0][k] = g_an[1][k] = NULL;
            continue;
        }

        if (op == 0 || op == 1) {
            g_op = "create";
            Widget *w0 = pick_widget(0, below(NW + 1));
            int wi = w0 ? (int)(w0 - g_w[0]) : NW;
            UIAnimationProperty prop = (UIAnimationProperty)below(14);
            float dur = rand_dur();
            int fail = below(12) == 0;
            /* Half the time also attach a callback and start it, so more
             * animations reach completion. */
            int start = below(2);
            UIAnimationCallback cb = pick_cb(below(4) ? 1 : 2);
            for (int s = 0; s < 2; s++) {
                g_side = s;
                g_fail_alloc_in[s] = fail;
                g_an[s][k] = API(s, ui_animation_create, pick_widget(s, (uint32_t)wi), prop, dur);
                ret[s] = tok(g_an[s][k]);
                if (start) {
                    API(s, ui_animation_set_callback, g_an[s][k], cb, (void *)(uintptr_t)7);
                    API(s, ui_animation_play, g_an[s][k]);
                }
            }
        } else if (op == 2) {
            g_op = "destroy";
            int null_arg = below(8) == 0;
            int cancel = below(2);
            if (!null_arg && (referenced(0, A[0]) || referenced(1, A[1]))) continue;
            for (int s = 0; s < 2; s++) {
                g_side = s;
                UIAnimation *a = null_arg ? NULL : A[s];
                if (cancel) API(s, ui_animation_cancel, a);
                else API(s, ui_animation_destroy, a);
            }
        } else if (op == 3) {
            g_op = "set_float";
            float a = rand_float(), b = rand_float();
            for (int s = 0; s < 2; s++) {
                g_side = s;
                API(s, ui_animation_set_float, A[s], a, b);
            }
        } else if (op == 4) {
            g_op = "set_vec2";
            Vec2 a = rand_v2(), b = rand_v2();
            for (int s = 0; s < 2; s++) {
                g_side = s;
                API(s, ui_animation_set_vec2, A[s], a, b);
            }
        } else if (op == 5) {
            g_op = "set_vec4";
            Vec4 a = rand_v4(), b = rand_v4();
            for (int s = 0; s < 2; s++) {
                g_side = s;
                API(s, ui_animation_set_vec4, A[s], a, b);
            }
        } else if (op == 6) {
            g_op = "set_easing";
            UIEasingType e = (UIEasingType)below(16);
            for (int s = 0; s < 2; s++) {
                g_side = s;
                API(s, ui_animation_set_easing, A[s], e);
            }
        } else if (op == 7) {
            g_op = "set_bezier_curve";
            float p[4] = {rand_unit(), rand_unit() * 2.0f - 0.5f, rand_unit(),
                          rand_unit() * 2.0f - 0.5f};
            for (int s = 0; s < 2; s++) {
                g_side = s;
                API(s, ui_animation_set_bezier_curve, A[s], p[0], p[1], p[2], p[3]);
            }
        } else if (op == 8) {
            g_op = "bind";
            uint32_t kind = below(3), which = below(3); /* which 2 = NULL */
            for (int s = 0; s < 2; s++) {
                g_side = s;
                if (kind == 0)
                    API(s, ui_animation_bind_float, A[s], which < 2 ? &g_tf[s][which] : NULL);
                else if (kind == 1)
                    API(s, ui_animation_bind_vec2, A[s], which < 2 ? &g_tv2[s][which] : NULL);
                else
                    API(s, ui_animation_bind_vec4, A[s], which < 2 ? &g_tv4[s][which] : NULL);
            }
        } else if (op == 9 || op == 10) {
            g_op = "add_keyframe";
            uint32_t kind = below(3);
            float t = rand_unit();
            float f = rand_float();
            Vec2 a = rand_v2();
            Vec4 b = rand_v4();
            UIEasingType e = (UIEasingType)below(15);
            int fail = below(10) == 0;
            for (int s = 0; s < 2; s++) {
                g_side = s;
                g_fail_alloc_in[s] = fail;
                if (kind == 0) API(s, ui_animation_add_keyframe_float, A[s], t, f, e);
                else if (kind == 1) API(s, ui_animation_add_keyframe_vec2, A[s], t, a, e);
                else API(s, ui_animation_add_keyframe_vec4, A[s], t, b, e);
            }
        } else if (op == 11) {
            g_op = "set_delay";
            float d = below(3) ? (float)below(5) * 0.1f : rand_float();
            for (int s = 0; s < 2; s++) {
                g_side = s;
                API(s, ui_animation_set_delay, A[s], d);
            }
        } else if (op == 12) {
            g_op = "set_loop";
            bool lp = below(2), pp = below(2);
            for (int s = 0; s < 2; s++) {
                g_side = s;
                API(s, ui_animation_set_loop, A[s], lp, pp);
            }
        } else if (op == 13) {
            g_op = "set_callback";
            UIAnimationCallback cb = pick_cb(below(3));
            void *ud = below(2) ? (void *)(uintptr_t)(below(100) + 1) : NULL;
            for (int s = 0; s < 2; s++) {
                g_side = s;
                API(s, ui_animation_set_callback, A[s], cb, ud);
            }
        } else if (op == 14 || op == 15) {
            uint32_t which = below(4);
            g_op = which == 0 ? "play" : which == 1 ? "stop" : which == 2 ? "pause" : "resume";
            for (int s = 0; s < 2; s++) {
                g_side = s;
                if (which == 0) API(s, ui_animation_play, A[s]);
                else if (which == 1) API(s, ui_animation_stop, A[s]);
                else if (which == 2) API(s, ui_animation_pause, A[s]);
                else API(s, ui_animation_resume, A[s]);
            }
        } else if (op == 16) {
            g_op = "chain";
            int k2 = (int)below(SLOTS);
            UIAnimation *B[2] = {g_an[0][k2], g_an[1][k2]};
            if ((B[0] != NULL) != (B[1] != NULL)) continue;
            if (referenced(0, B[0]) || referenced(1, B[1])) continue;
            int null_first = below(10) == 0;
            for (int s = 0; s < 2; s++) {
                g_side = s;
                API(s, ui_animation_chain, null_first ? NULL : A[s], B[s]);
            }
        } else if (op >= 17 && op <= 21) {
            g_op = "update";
            int frames = (int)below(4) + 1;
            for (int f = 0; f < frames; f++) {
                float dt = rand_dt();
                g_cb_mode = (int)below(5);
                for (int s = 0; s < 2; s++) {
                    g_side = s;
                    API(s, ui_animation_update, dt);
                }
            }
        } else if (op == 22) {
            g_op = "animate helper";
            uint32_t which = below(3);
            uint32_t wi = which == 0 ? below(NW) : below(NW + 1);
            float target = rand_unit();
            Vec2 v = below(4) ? v2((float)below(500), (float)below(500)) : rand_v2();
            float dur = rand_dur();
            UIEasingType e = (UIEasingType)below(15);
            int fail = below(12) == 0;
            for (int s = 0; s < 2; s++) {
                g_side = s;
                g_fail_alloc_in[s] = fail;
                Widget *w = pick_widget(s, wi);
                UIAnimation *a = which == 0   ? API(s, ui_animate_fade, w, target, dur, e)
                                 : which == 1 ? API(s, ui_animate_move, w, v, dur, e)
                                              : API(s, ui_animate_resize, w, v, dur, e);
                g_an[s][k] = a;
                ret[s] = tok(a);
            }
        } else if (op == 23 || op == 24) {
            g_op = "transition";
            uint32_t ci = below(NW + 1), ni = below(8) == 0 ? NW : below(NW);
            UITransitionType type = (UITransitionType)below(8);
            float dur = below(4) ? (float)(below(10) + 1) * 0.1f : rand_dur();
            int fail = below(6) == 0 ? (int)below(5) + 2 : 0;
            for (int s = 0; s < 2; s++) {
                g_side = s;
                g_fail_alloc_in[s] = fail;
                API(s, ui_transition_screen, pick_widget(s, ci), pick_widget(s, ni), type, dur);
            }
        } else if (op == 25) {
            g_op = "auto_destroy";
            bool v = below(2);
            for (int s = 0; s < 2; s++)
                if (A[s]) A[s]->auto_destroy = v;
        } else if (op == 26) {
            g_op = below(2) ? "destroy_all" : "shutdown";
            if (below(4)) continue;
            for (int s = 0; s < 2; s++) {
                g_side = s;
                if (g_op[0] == 'd') API0(s, ui_animation_destroy_all);
                else API0(s, ui_animation_shutdown);
            }
        } else if (op == 27) {
            g_op = "init";
            if (below(8)) continue;
            for (int s = 0; s < 2; s++) {
                g_side = s;
                API0(s, ui_animation_init);
            }
        } else if (op == 28) {
            g_op = "null args";
            Vec2 a = v2(1, 2);
            Vec4 b = (Vec4){.x = 1, .y = 2, .z = 3, .w = 4};
            for (int s = 0; s < 2; s++) {
                g_side = s;
                API(s, ui_animation_chain, NULL, A[s]);
                API(s, ui_animation_chain, A[s], NULL);
                API(s, ui_animation_chain, A[s], A[s]);
                API(s, ui_animation_set_float, NULL, 1, 2);
                API(s, ui_animation_set_vec2, NULL, a, a);
                API(s, ui_animation_set_vec4, NULL, b, b);
                API(s, ui_animation_set_easing, NULL, UI_EASE_IN_QUAD);
                API(s, ui_animation_set_bezier_curve, NULL, 0, 0, 1, 1);
                API(s, ui_animation_bind_float, NULL, &g_tf[s][0]);
                API(s, ui_animation_bind_vec2, NULL, &g_tv2[s][0]);
                API(s, ui_animation_bind_vec4, NULL, &g_tv4[s][0]);
                API(s, ui_animation_add_keyframe_float, NULL, 0, 1, UI_EASE_LINEAR);
                API(s, ui_animation_add_keyframe_vec2, NULL, 0, a, UI_EASE_LINEAR);
                API(s, ui_animation_add_keyframe_vec4, NULL, 0, b, UI_EASE_LINEAR);
                API(s, ui_animation_set_delay, NULL, 1);
                API(s, ui_animation_set_loop, NULL, true, true);
                API(s, ui_animation_set_callback, NULL, on_done_a, NULL);
                API(s, ui_animation_play, NULL);
                API(s, ui_animation_stop, NULL);
                API(s, ui_animation_pause, NULL);
                API(s, ui_animation_resume, NULL);
                API(s, ui_animation_cancel, NULL);
                API(s, ui_animation_destroy, NULL);
                API(s, ui_transition_screen, &g_w[s][0], NULL, UI_TRANSITION_FADE, 1);
            }
        } else {
            g_op = "poke widget";
            uint32_t wi = below(NW), what = below(3);
            Vec2 v = rand_v2();
            float f = rand_unit();
            for (int s = 0; s < 2; s++) {
                Widget *w = &g_w[s][wi];
                if (what == 0) w->size = v2(v.x, v.y);
                else if (what == 1) w->position = v2(v.x, v.y);
                else w->opacity = f;
            }
        }
        for (int s = 0; s < 2; s++) g_fail_alloc_in[s] = 0;
        same_i(ret[0], ret[1], "return");
        compare_all();
    }

    g_op = "teardown";
    for (int s = 0; s < 2; s++) {
        g_side = s;
        API0(s, ui_animation_destroy_all);
    }
    compare_all();
    end_seed_memory();
}

int main(void) {
    easing_sweep();
    unsigned long sweep_checks = g_checks, sweep_mismatches = g_mismatches;
    printf("ui_animation easing sweep: 16 types, %lu checks, %lu mismatches\n", sweep_checks,
           sweep_mismatches);
    for (int seed = 1; seed <= SEEDS; seed++) run_seed(seed);
    printf("ui_animation random ops: %d seeds x %d ops, %lu checks, %lu mismatches\n", SEEDS, OPS,
           g_checks - sweep_checks, g_mismatches - sweep_mismatches);
    static const char *names[] = {"", "alloc", "realloc", "free", "log", "set_opacity",
                                  "get_position", "set_position", "get_size", "set_size",
                                  "set_background_color", "set_text_color", "set_border_color",
                                  "set_visible", "callback"};
    printf("coverage (C-side calls seen):");
    for (int i = 1; i <= R_CALLBACK; i++) printf(" %s=%lu", names[i], g_seen[i]);
    printf("\ncoverage (callback a by mode: record/destroy/create/replay/clear): %lu %lu %lu %lu %lu\n",
           g_seen_cb_mode[0], g_seen_cb_mode[1], g_seen_cb_mode[2], g_seen_cb_mode[3],
           g_seen_cb_mode[4]);
    printf("ui_animation parity: %lu checks, %lu mismatches\n", g_checks, g_mismatches);
    if (g_mismatches && !PARITY_REPORT_ONLY) return 1;
    return 0;
}
