/*
 * scroll_view_parity_test.c
 *
 * Runs the original scroll view widget (src/engine/ui/widgets/scroll_view.c,
 * built with its nine exports renamed to c_ref_*) and the Rust port
 * (rust/engine_ui_scroll_view) side by side. Everything the widget calls is a
 * recording stub defined here and shared by both sides: the widget base
 * functions from widget.c (a copy of their behaviour), the unified allocator
 * and the unified logger (which formats each message). fmaxf/fminf are the C
 * library's on both sides.
 *
 * Per seed, up to three scroll views per side plus a pool of four plain
 * content widgets go through random create (with injected allocation
 * failures), widget_destroy, set_content (NULL, a pool widget, a
 * higher-numbered scroll view so views nest, the current content again, or a
 * widget that is already some other view's content), get_content,
 * set/get_scroll_offset, set/get_show_scrollbars (NULL out pointers too),
 * scroll_to, scroll_by, the three function-table entries (layout with random
 * content sizes and content layout hooks, handle_event with random wheel and
 * other events and modifiers, destroy through widget_destroy), API calls on
 * NULL and on plain widgets without scroll view data, and direct changes to
 * the view (size, scroll data fields). Floats are drawn from a set that
 * includes +-0, +-inf, NaNs with payloads, subnormals and huge values.
 *
 * After every operation the driver compares the return value, the full
 * recorded call stream (each stub call with its arguments, floats by bits,
 * pointers as allocation indices, each formatted log line, each content
 * layout call with its room) and every field of every live scroll view, its
 * ScrollViewData and every live pool widget, floats by bits (any two NaNs
 * count as equal; see fkey). Odd seeds fill
 * fresh allocations with 0xA5 instead of zeros.
 */

#include "include/core/logger.h"
#include "include/core/memory.h"
#include "ui/widgets/scroll_view.h"

#include <float.h>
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
#define OPS 300
#define SLOTS 3
#define POOL 4

/* The private struct from scroll_view.c, mirrored to inspect both sides. */
typedef struct {
    Widget *content;
    Vec2 scroll_offset;
    bool show_h_scrollbar;
    bool show_v_scrollbar;
    float scrollbar_width;
} SVData;

_Static_assert(sizeof(Vec2) == 16 && _Alignof(Vec2) == 16, "Vec2 layout");
_Static_assert(sizeof(Vec4) == 16 && _Alignof(Vec4) == 16, "Vec4 layout");
_Static_assert(sizeof(Widget) == 352, "Widget layout");
_Static_assert(offsetof(Widget, parent) == 24, "Widget layout");
_Static_assert(offsetof(Widget, children) == 32, "Widget layout");
_Static_assert(offsetof(Widget, child_count) == 40, "Widget layout");
_Static_assert(offsetof(Widget, position) == 48, "Widget layout");
_Static_assert(offsetof(Widget, size) == 64, "Widget layout");
_Static_assert(offsetof(Widget, background_color) == 128, "Widget layout");
_Static_assert(offsetof(Widget, state) == 188, "Widget layout");
_Static_assert(offsetof(Widget, visible) == 192, "Widget layout");
_Static_assert(offsetof(Widget, margin) == 200, "Widget layout");
_Static_assert(offsetof(Widget, event_handlers) == 248, "Widget layout");
_Static_assert(offsetof(Widget, user_data) == 288, "Widget layout");
_Static_assert(offsetof(Widget, dirty) == 296, "Widget layout");
_Static_assert(offsetof(Widget, z_index) == 300, "Widget layout");
_Static_assert(offsetof(Widget, destroy) == 304, "Widget layout");
_Static_assert(offsetof(Widget, layout) == 320, "Widget layout");
_Static_assert(offsetof(Widget, handle_event) == 336, "Widget layout");
_Static_assert(sizeof(UIEvent) == 96, "UIEvent layout");
_Static_assert(offsetof(UIEvent, modifiers) == 16, "UIEvent layout");
_Static_assert(offsetof(UIEvent, mouse.wheel_delta) == 68, "UIEvent layout");
_Static_assert(offsetof(UIEvent, handled) == 80, "UIEvent layout");
_Static_assert(sizeof(SVData) == 48, "ScrollViewData layout");
_Static_assert(offsetof(SVData, scroll_offset) == 16, "ScrollViewData layout");
_Static_assert(offsetof(SVData, show_h_scrollbar) == 32, "ScrollViewData layout");
_Static_assert(offsetof(SVData, show_v_scrollbar) == 33, "ScrollViewData layout");
_Static_assert(offsetof(SVData, scrollbar_width) == 36, "ScrollViewData layout");

Widget *c_ref_scroll_view_create(const char *name, Vec2 size);
void c_ref_scroll_view_set_content(Widget *scroll_view, Widget *content);
Widget *c_ref_scroll_view_get_content(const Widget *scroll_view);
void c_ref_scroll_view_set_scroll_offset(Widget *scroll_view, Vec2 offset);
Vec2 c_ref_scroll_view_get_scroll_offset(const Widget *scroll_view);
void c_ref_scroll_view_set_show_scrollbars(Widget *scroll_view, bool horizontal, bool vertical);
void c_ref_scroll_view_get_show_scrollbars(const Widget *scroll_view, bool *horizontal,
                                           bool *vertical);
void c_ref_scroll_view_scroll_to(Widget *scroll_view, Vec2 position);
void c_ref_scroll_view_scroll_by(Widget *scroll_view, Vec2 delta);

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
    case 5: return below(2) ? 3.0e38f : -3.0e38f;
    case 6: return -(float)below(100);
    case 7: return (float)below(64);
    case 8: return (float)below(100000) / 7.0f;
    default: return (float)below(4000) * 0.25f - 100.0f;
    }
}

static uint32_t fbits(float f) {
    uint32_t b;
    memcpy(&b, &f, 4);
    return b;
}

/* Floats are compared by bits, except that any two NaNs are equal: which NaN
 * an operation on two NaNs returns is up to the compiler (gcc itself keeps
 * the first operand's in one lane of scroll_view_scroll_by and the second's
 * in the other), so the payload and sign of such a NaN are not C behaviour. */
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
    if ((c == NULL) != (r == NULL) || (c && strcmp(c, r) != 0)) {
        g_mismatches++;
        if (g_mismatches <= 40)
            fprintf(stderr, "MISMATCH seed %d step %d op %s: %s: C \"%s\", Rust \"%s\"\n", g_seed,
                    g_step, g_op, what, c ? c : "(null)", r ? r : "(null)");
    }
}

/* ---- per-side state shared by the stubs ---- */
static int g_side; /* 0 = C reference, 1 = Rust */
static int g_fill_pattern;

#define ALLOC_CAP 8192
static void *g_allocs[2][ALLOC_CAP];
static int g_alloc_count[2];
static int g_live[2];
static int g_fail_alloc_in[2];  /* fail the n-th next unified_memory_alloc (1 = next) */
static int g_fail_widget_in[2]; /* fail the n-th next widget_create */
static uint32_t g_next_id[2];

static Widget *g_sv[2][SLOTS];
static Widget *g_pool[2][POOL];
static UIEvent g_event[2];
static Vec2 g_content_size[POOL]; /* what each pool widget's layout hook sets */

/* Pointer token: 0 NULL, 1000+i a live allocation, 2 the side's event, 1 other. */
static long long tok(const void *p) {
    if (!p) return 0;
    for (int i = g_alloc_count[g_side] - 1; i >= 0; i--)
        if (g_allocs[g_side][i] == p) return 1000 + i;
    if (p == &g_event[g_side]) return 2;
    return 1;
}
static int is_live(int side, const void *p) {
    if (!p) return 0;
    for (int i = 0; i < g_alloc_count[side]; i++)
        if (g_allocs[side][i] == p) return 1;
    return 0;
}

/* ---- call recording ---- */
enum {
    R_ALLOC = 1, R_FREE, R_LOG, R_W_CREATE, R_W_DESTROY, R_W_ADD_CHILD, R_W_REMOVE_CHILD,
    R_W_SET_POS, R_W_SET_SIZE, R_W_INV_LAYOUT, R_CONTENT_LAYOUT
};

typedef struct {
    int fn;
    long long a[5];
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
    if (g_fail_alloc_in[g_side] > 0 && --g_fail_alloc_in[g_side] == 0) {
        if (r) r->a[3] = -1;
        return NULL;
    }
    /* 16-byte aligned, like the engine allocator (ScrollViewData holds a Vec2). */
    void *p = malloc(size < 16 ? 16 : size);
    if (((uintptr_t)p & 15u) != 0) {
        fprintf(stderr, "malloc returned a pointer that is not 16-byte aligned\n");
        exit(2);
    }
    memset(p, g_fill_pattern ? 0xA5 : 0, size);
    if (g_alloc_count[g_side] < ALLOC_CAP) {
        g_allocs[g_side][g_alloc_count[g_side]++] = p;
    } else {
        fprintf(stderr, "ALLOC_CAP exceeded\n");
        exit(2);
    }
    g_live[g_side]++;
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
    for (int i = 0; i < g_alloc_count[g_side]; i++)
        if (g_allocs[g_side][i] == ptr) {
            g_allocs[g_side][i] = NULL; /* indices stay stable; addresses may be reused */
            g_live[g_side]--;
            break;
        }
    free(ptr);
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

/* ---- widget.c stubs (same behaviour as widget.c for these functions) ---- */
static void inv_layout(Widget *w) {
    w->needs_layout = true;
    w->dirty = true;
    for (uint32_t i = 0; i < w->child_count; i++) inv_layout(w->children[i]);
}

static void *raw_alloc(size_t size) {
    return unified_memory_alloc(size, MEMORY_STRATEGY_TRACKED, MEMORY_FLAG_TRACK, __FILE__,
                                __LINE__, __func__);
}
static void raw_free(void *p) { unified_memory_free(p, __FILE__, __LINE__, __func__); }

Widget *widget_create(const char *name) {
    Rec *r = rec(R_W_CREATE);
    if (r) snprintf(r->s, sizeof r->s, "%s", name ? name : "(null)");
    if (g_fail_widget_in[g_side] > 0 && --g_fail_widget_in[g_side] == 0) {
        if (r) r->a[0] = -1;
        return NULL;
    }
    Widget *w = raw_alloc(sizeof(Widget));
    if (!w) return NULL;
    memset(w, 0, sizeof(Widget));
    w->id = g_next_id[g_side]++;
    w->name = name ? strdup(name) : strdup("Widget");
    w->visible = true;
    w->enabled = true;
    w->hoverable = true;
    w->max_size = (Vec2){.x = FLT_MAX, .y = FLT_MAX};
    w->border_color = (Vec4){.x = 0, .y = 0, .z = 0, .w = 1};
    w->text_color = (Vec4){.x = 1, .y = 1, .z = 1, .w = 1};
    w->opacity = 1.0f;
    w->state = WIDGET_STATE_NORMAL;
    w->focus_navigation = UI_FOCUS_NAV_TAB;
    w->dirty = true;
    w->needs_layout = true;
    w->needs_redraw = true;
    if (r) r->a[0] = tok(w);
    return w;
}

void widget_remove_child(Widget *parent, Widget *child);

void widget_destroy(Widget *w) {
    Rec *r = rec(R_W_DESTROY);
    if (r) r->a[0] = tok(w);
    if (!w) return;
    if (w->destroy) w->destroy(w);
    for (uint32_t i = 0; i < w->child_count; i++) widget_destroy(w->children[i]);
    if (w->children) raw_free(w->children);
    free(w->name);
    free(w->text);
    free(w->tooltip_text);
    raw_free(w);
}

void widget_add_child(Widget *parent, Widget *child) {
    Rec *r = rec(R_W_ADD_CHILD);
    if (r) {
        r->a[0] = tok(parent);
        r->a[1] = tok(child);
    }
    if (!parent || !child) return;
    if (child->parent) widget_remove_child(child->parent, child);
    if (parent->child_count >= parent->child_capacity) {
        uint32_t cap = parent->child_capacity == 0 ? 8 : parent->child_capacity * 2;
        Widget **grown = raw_alloc(cap * sizeof(Widget *));
        if (!grown) return;
        if (parent->children) {
            memcpy(grown, parent->children, parent->child_count * sizeof(Widget *));
            raw_free(parent->children);
        }
        parent->children = grown;
        parent->child_capacity = cap;
    }
    child->parent = parent;
    parent->children[parent->child_count++] = child;
    inv_layout(parent);
    child->dirty = true;
}

void widget_remove_child(Widget *parent, Widget *child) {
    Rec *r = rec(R_W_REMOVE_CHILD);
    if (r) {
        r->a[0] = tok(parent);
        r->a[1] = tok(child);
    }
    if (!parent || !child) return;
    uint32_t idx = UINT32_MAX;
    for (uint32_t i = 0; i < parent->child_count; i++)
        if (parent->children[i] == child) {
            idx = i;
            break;
        }
    if (idx == UINT32_MAX) return;
    child->parent = NULL;
    for (uint32_t i = idx; i < parent->child_count - 1; i++)
        parent->children[i] = parent->children[i + 1];
    parent->child_count--;
    inv_layout(parent);
}

void widget_set_position(Widget *w, Vec2 position) {
    Rec *r = rec(R_W_SET_POS);
    if (r) {
        r->a[0] = tok(w);
        r->a[1] = fkey(position.x);
        r->a[2] = fkey(position.y);
    }
    if (!w) return;
    if (w->position.x != position.x || w->position.y != position.y) {
        w->position = position;
        w->dirty = true;
        inv_layout(w);
    }
}

void widget_set_size(Widget *w, Vec2 size) {
    Rec *r = rec(R_W_SET_SIZE);
    if (r) {
        r->a[0] = tok(w);
        r->a[1] = fkey(size.x);
        r->a[2] = fkey(size.y);
    }
    if (!w) return;
    size.x = fmaxf(w->min_size.x, fminf(w->max_size.x, size.x));
    size.y = fmaxf(w->min_size.y, fminf(w->max_size.y, size.y));
    if (w->size.x != size.x || w->size.y != size.y) {
        w->size = size;
        w->dirty = true;
        inv_layout(w);
    }
}

void widget_invalidate_layout(Widget *w) {
    Rec *r = rec(R_W_INV_LAYOUT);
    if (r) r->a[0] = tok(w);
    if (w) inv_layout(w);
}

/* ---- the pool widgets' layout hook ---- */
static int pool_index(const Widget *w) {
    for (int k = 0; k < POOL; k++)
        if (g_pool[g_side][k] == w) return k;
    return -1;
}

static void content_layout(Widget *w, float aw, float ah) {
    Rec *r = rec(R_CONTENT_LAYOUT);
    int k = pool_index(w);
    if (r) {
        r->a[0] = tok(w);
        r->a[1] = fkey(aw);
        r->a[2] = fkey(ah);
        r->a[3] = k;
    }
    if (k >= 0) w->size = g_content_size[k];
}

/* ---- comparing the two sides ---- */
static void compare_logs(void) {
    same_i(g_nlog[0], g_nlog[1], "call count");
    int n = g_nlog[0] < g_nlog[1] ? g_nlog[0] : g_nlog[1];
    if (n > LOG_CAP) n = LOG_CAP;
    for (int i = 0; i < n; i++) {
        Rec *c = &g_log[0][i], *r = &g_log[1][i];
        char what[64];
        snprintf(what, sizeof what, "call %d fn", i);
        same_i(c->fn, r->fn, what);
        for (int k = 0; k < 5; k++) {
            snprintf(what, sizeof what, "call %d (fn %d) arg %d", i, c->fn, k);
            same_i(c->a[k], r->a[k], what);
        }
        snprintf(what, sizeof what, "call %d (fn %d) text", i, c->fn);
        same_s(c->s, r->s, what);
    }
    g_nlog[0] = g_nlog[1] = 0;
}

static void same_f(float c, float r, const char *what) { same_i(fkey(c), fkey(r), what); }
static void same_v2(Vec2 c, Vec2 r, const char *what) {
    same_f(c.x, r.x, what);
    same_f(c.y, r.y, what);
}
static void same_v4(Vec4 c, Vec4 r, const char *what) {
    for (int k = 0; k < 4; k++) same_f(c.e[k], r.e[k], what);
}
static long long tok_side(int side, const void *p) {
    int s = g_side;
    g_side = side;
    long long t = tok(p);
    g_side = s;
    return t;
}

static void compare_widget(const Widget *a, const Widget *b) {
    same_i(a != NULL, b != NULL, "widget live");
    if (!a || !b) return;
    same_i(a->id, b->id, "id");
    same_s(a->name, b->name, "name");
    same_i(a->text != NULL, b->text != NULL, "text");
    same_i(tok_side(0, a->parent), tok_side(1, b->parent), "parent");
    same_i(tok_side(0, a->children), tok_side(1, b->children), "children");
    same_i(a->child_count, b->child_count, "child_count");
    same_i(a->child_capacity, b->child_capacity, "child_capacity");
    for (uint32_t i = 0; i < a->child_count && i < b->child_count; i++)
        same_i(tok_side(0, a->children[i]), tok_side(1, b->children[i]), "child");
    same_v2(a->position, b->position, "position");
    same_v2(a->size, b->size, "size");
    same_v2(a->min_size, b->min_size, "min_size");
    same_v2(a->max_size, b->max_size, "max_size");
    same_v2(a->preferred_size, b->preferred_size, "preferred_size");
    same_v4(a->background_color, b->background_color, "background_color");
    same_v4(a->border_color, b->border_color, "border_color");
    same_v4(a->text_color, b->text_color, "text_color");
    same_f(a->border_width, b->border_width, "border_width");
    same_f(a->corner_radius, b->corner_radius, "corner_radius");
    same_f(a->opacity, b->opacity, "opacity");
    same_i(a->state, b->state, "state");
    same_i(a->visible, b->visible, "visible");
    same_i(a->enabled, b->enabled, "enabled");
    same_i(a->focused, b->focused, "focused");
    same_i(a->hoverable, b->hoverable, "hoverable");
    same_i(a->focusable, b->focusable, "focusable");
    same_i(a->draggable, b->draggable, "draggable");
    same_i(a->event_handlers != NULL, b->event_handlers != NULL, "event_handlers");
    same_i(a->handler_count, b->handler_count, "handler_count");
    same_i(a->focus_navigation, b->focus_navigation, "focus_navigation");
    same_i(a->tooltip_text != NULL, b->tooltip_text != NULL, "tooltip_text");
    same_i(tok_side(0, a->user_data), tok_side(1, b->user_data), "user_data");
    same_i(a->dirty, b->dirty, "dirty");
    same_i(a->needs_layout, b->needs_layout, "needs_layout");
    same_i(a->needs_redraw, b->needs_redraw, "needs_redraw");
    same_i(a->z_index, b->z_index, "z_index");
    same_i(a->destroy != NULL, b->destroy != NULL, "destroy fn");
    same_i(a->render != NULL, b->render != NULL, "render fn");
    same_i(a->layout == content_layout, b->layout == content_layout, "layout is pool hook");
    same_i(a->layout != NULL, b->layout != NULL, "layout fn");
    same_i(a->measure != NULL, b->measure != NULL, "measure fn");
    same_i(a->handle_event != NULL, b->handle_event != NULL, "handle_event fn");

    const SVData *c = a->user_data, *r = b->user_data;
    if (c && r && a->destroy && b->destroy) {
        same_i(tok_side(0, c->content), tok_side(1, r->content), "content");
        same_v2(c->scroll_offset, r->scroll_offset, "scroll_offset");
        same_i(c->show_h_scrollbar, r->show_h_scrollbar, "show_h_scrollbar");
        same_i(c->show_v_scrollbar, r->show_v_scrollbar, "show_v_scrollbar");
        same_f(c->scrollbar_width, r->scrollbar_width, "scrollbar_width");
    }
}

static void compare_all(void) {
    compare_logs();
    for (int s = 0; s < SLOTS; s++) compare_widget(g_sv[0][s], g_sv[1][s]);
    for (int k = 0; k < POOL; k++) compare_widget(g_pool[0][k], g_pool[1][k]);
    same_i(g_live[0], g_live[1], "live allocations");
}

/* After a destroy: forget widgets that are gone, and clear any scroll view's
 * content pointer that now dangles (it was moved to a view that was then
 * destroyed). Both sides get the same treatment. */
static void sanitize(void) {
    for (int s = 0; s < 2; s++) {
        for (int i = 0; i < SLOTS; i++)
            if (g_sv[s][i] && !is_live(s, g_sv[s][i])) g_sv[s][i] = NULL;
        for (int k = 0; k < POOL; k++)
            if (g_pool[s][k] && !is_live(s, g_pool[s][k])) g_pool[s][k] = NULL;
        for (int i = 0; i < SLOTS; i++) {
            Widget *w = g_sv[s][i];
            if (!w || !w->user_data) continue;
            SVData *d = w->user_data;
            if (d->content && !is_live(s, d->content)) d->content = NULL;
        }
    }
}

/* ---- random inputs ---- */
static const char *rand_name(char *buf, size_t cap) {
    switch (below(5)) {
    case 0: return NULL;
    case 1: return "";
    case 2: return "scroll %s %d";
    default: snprintf(buf, cap, "sv%u", below(1000)); return buf;
    }
}

static Vec2 rand_v2(void) { return (Vec2){.x = rand_float(), .y = rand_float()}; }

static void make_pool(int k) {
    char buf[32];
    snprintf(buf, sizeof buf, "content%d", k);
    uint32_t hook = below(4); /* 0: leaf without a layout hook */
    for (int s = 0; s < 2; s++) {
        g_side = s;
        Widget *w = widget_create(buf);
        if (w && hook) w->layout = content_layout;
        g_pool[s][k] = w;
    }
}

/* ---- the operations ---- */
static void run_seed(int seed) {
    g_seed = seed;
    g_rng = 0x9E3779B97F4A7C15ull ^ ((uint64_t)seed * 0x2545F4914F6CDD1Dull);
    if (!g_rng) g_rng = 1;
    g_fill_pattern = seed & 1;
    for (int s = 0; s < 2; s++) {
        g_alloc_count[s] = 0;
        g_live[s] = 0;
        g_next_id[s] = 1;
        g_nlog[s] = 0;
        g_fail_alloc_in[s] = g_fail_widget_in[s] = 0;
        for (int k = 0; k < SLOTS; k++) g_sv[s][k] = NULL;
        for (int k = 0; k < POOL; k++) g_pool[s][k] = NULL;
    }
    for (int k = 0; k < POOL; k++) g_content_size[k] = rand_v2();

    for (g_step = 0; g_step < OPS; g_step++) {
        int slot = (int)below(SLOTS);
        uint32_t op = below(20);
        char nbuf[40];
        /* Random inputs are drawn once and used on both sides. */
        if ((op == 0 || op == 1) && g_sv[0][slot] == NULL) {
            g_op = "create";
            const char *name = rand_name(nbuf, sizeof nbuf);
            Vec2 size = below(3) ? (Vec2){.x = (float)below(400), .y = (float)below(400)}
                                 : rand_v2();
            int fail = below(10) == 0 ? 1 + (int)below(2) : 0;
            for (int s = 0; s < 2; s++) {
                g_side = s;
                g_fail_widget_in[s] = fail == 1 ? 1 : 0;
                g_fail_alloc_in[s] = fail == 2 ? 2 : 0; /* the data, after the widget */
                g_sv[s][slot] = API(s, scroll_view_create, name, size);
                g_fail_alloc_in[s] = g_fail_widget_in[s] = 0;
            }
            same_i(tok_side(0, g_sv[0][slot]), tok_side(1, g_sv[1][slot]), "create result");
        } else if (op == 0) {
            g_op = "destroy";
            /* A nested view is destroyed with its parent only (widget_destroy
             * does not unlink it from the parent's children). */
            if (g_sv[0][slot] && g_sv[0][slot]->parent) continue;
            for (int s = 0; s < 2; s++) {
                g_side = s;
                widget_destroy(g_sv[s][slot]);
            }
            sanitize();
        } else if (op == 1) {
            g_op = "pool";
            int k = (int)below(POOL);
            if (g_pool[0][k] && !g_pool[0][k]->parent && below(2)) {
                for (int s = 0; s < 2; s++) {
                    g_side = s;
                    widget_destroy(g_pool[s][k]);
                }
                sanitize();
            } else if (!g_pool[0][k]) {
                make_pool(k);
            } else {
                g_content_size[k] = below(2) ? (Vec2){.x = (float)below(900),
                                                      .y = (float)below(900)}
                                             : rand_v2();
            }
        } else if (op == 2 || op == 3 || op == 4) {
            g_op = "set_content";
            uint32_t kind = below(6);
            int k = (int)below(POOL);
            int j = (int)below(SLOTS);
            int null_view = below(12) == 0;
            for (int s = 0; s < 2; s++) {
                g_side = s;
                Widget *sv = null_view ? NULL : g_sv[s][slot];
                Widget *content = NULL;
                if (kind == 1 || kind == 2) content = g_pool[s][k];
                else if (kind == 3) content = g_sv[s][j];
                else if (kind == 4 && g_sv[s][slot])
                    content = API(s, scroll_view_get_content, g_sv[s][slot]);
                else if (kind == 5 && g_sv[s][j])
                    content = API(s, scroll_view_get_content, g_sv[s][j]);
                /* A scroll view may only hold a higher-numbered view, so the
                 * widget tree never has a cycle. */
                for (int i = 0; i < SLOTS; i++)
                    if (content && content == g_sv[s][i] && i <= slot) content = NULL;
                API(s, scroll_view_set_content, sv, content);
            }
        } else if (op == 5) {
            g_op = "get_content";
            long long t[2];
            int plain = below(5) == 0;
            for (int s = 0; s < 2; s++) {
                g_side = s;
                Widget *w = plain ? g_pool[s][slot % POOL] : g_sv[s][slot];
                t[s] = tok(API(s, scroll_view_get_content, w));
            }
            same_i(t[0], t[1], "get_content");
        } else if (op == 6 || op == 7) {
            g_op = "set_scroll_offset";
            Vec2 o = below(2) ? rand_v2() : (Vec2){.x = (float)below(600), .y = (float)below(600)};
            int plain = below(8) == 0;
            for (int s = 0; s < 2; s++) {
                g_side = s;
                Widget *w = plain ? g_pool[s][slot % POOL] : g_sv[s][slot];
                API(s, scroll_view_set_scroll_offset, w, o);
            }
        } else if (op == 8) {
            g_op = "get_scroll_offset";
            Vec2 o[2];
            int plain = below(8) == 0;
            for (int s = 0; s < 2; s++) {
                g_side = s;
                Widget *w = plain ? g_pool[s][slot % POOL] : g_sv[s][slot];
                o[s] = API(s, scroll_view_get_scroll_offset, w);
            }
            same_v2(o[0], o[1], "get_scroll_offset");
        } else if (op == 9) {
            g_op = "set_show_scrollbars";
            bool h = below(2), v = below(2);
            int plain = below(8) == 0;
            for (int s = 0; s < 2; s++) {
                g_side = s;
                Widget *w = plain ? g_pool[s][slot % POOL] : g_sv[s][slot];
                API(s, scroll_view_set_show_scrollbars, w, h, v);
            }
        } else if (op == 10) {
            g_op = "get_show_scrollbars";
            uint32_t nulls = below(4);
            bool init_h = below(2), init_v = below(2);
            int plain = below(8) == 0;
            bool out[2][2];
            for (int s = 0; s < 2; s++) {
                g_side = s;
                Widget *w = plain ? g_pool[s][slot % POOL] : g_sv[s][slot];
                out[s][0] = init_h;
                out[s][1] = init_v;
                API(s, scroll_view_get_show_scrollbars, w, (nulls & 1) ? NULL : &out[s][0],
                    (nulls & 2) ? NULL : &out[s][1]);
            }
            same_i(out[0][0], out[1][0], "show h");
            same_i(out[0][1], out[1][1], "show v");
        } else if (op == 11) {
            g_op = "scroll_to";
            Vec2 o = rand_v2();
            for (int s = 0; s < 2; s++) {
                g_side = s;
                API(s, scroll_view_scroll_to, g_sv[s][slot], o);
            }
        } else if (op == 12) {
            g_op = "scroll_by";
            Vec2 d = below(2) ? rand_v2() : (Vec2){.x = (float)below(80) - 40.0f,
                                                   .y = (float)below(80) - 40.0f};
            int plain = below(8) == 0;
            for (int s = 0; s < 2; s++) {
                g_side = s;
                Widget *w = plain ? g_pool[s][slot % POOL] : g_sv[s][slot];
                API(s, scroll_view_scroll_by, w, d);
            }
        } else if (op == 13 || op == 14 || op == 15) {
            g_op = "layout";
            if (!g_sv[0][slot]) continue;
            float aw = rand_float(), ah = rand_float();
            for (int s = 0; s < 2; s++) {
                g_side = s;
                Widget *w = g_sv[s][slot];
                w->layout(w, aw, ah);
            }
        } else if (op == 16 || op == 17) {
            g_op = "handle_event";
            if (!g_sv[0][slot]) continue;
            UIEvent e;
            memset(&e, 0, sizeof e);
            e.type = below(4) ? UI_EVENT_MOUSE_WHEEL : (UIEventType)below(30);
            e.timestamp = next_u32();
            e.modifiers = (UIModifiers)below(64);
            e.mouse.position = rand_v2();
            e.mouse.global_position = rand_v2();
            e.mouse.button = (UIMouseButton)below(4);
            e.mouse.wheel_delta = below(2) ? rand_float() : (float)((int)below(7) - 3);
            e.mouse.click_count = (int32_t)below(3);
            bool res[2];
            for (int s = 0; s < 2; s++) {
                g_side = s;
                g_event[s] = e;
                Widget *w = g_sv[s][slot];
                res[s] = w->handle_event(w, &g_event[s]);
            }
            same_i(res[0], res[1], "handle_event result");
            same_i(memcmp(&g_event[0], &g_event[1], sizeof(UIEvent)), 0, "event bytes");
        } else if (op == 18) {
            g_op = "null view";
            Vec2 o = rand_v2();
            long long t[2];
            Vec2 got[2];
            for (int s = 0; s < 2; s++) {
                g_side = s;
                API(s, scroll_view_set_content, NULL, g_pool[s][0]);
                t[s] = tok(API(s, scroll_view_get_content, NULL));
                API(s, scroll_view_set_scroll_offset, NULL, o);
                got[s] = API(s, scroll_view_get_scroll_offset, NULL);
                API(s, scroll_view_set_show_scrollbars, NULL, false, false);
                bool h = true, v = false;
                API(s, scroll_view_get_show_scrollbars, NULL, &h, &v);
                same_i(h, true, "null get h");
                same_i(v, false, "null get v");
                API(s, scroll_view_scroll_to, NULL, o);
                API(s, scroll_view_scroll_by, NULL, o);
            }
            same_i(t[0], t[1], "null get_content");
            same_v2(got[0], got[1], "null get_scroll_offset");
            same_i(fbits(got[0].x) | fbits(got[0].y), 0, "null offset is zero");
        } else {
            g_op = "poke";
            if (!g_sv[0][slot]) continue;
            uint32_t what = below(6);
            Vec2 vec = below(2) ? rand_v2() : (Vec2){.x = (float)below(400), .y = (float)below(400)};
            float f = below(2) ? rand_float() : (float)below(30);
            uint32_t b = next_u32();
            for (int s = 0; s < 2; s++) {
                g_side = s;
                Widget *w = g_sv[s][slot];
                SVData *d = w->user_data;
                switch (what) {
                case 0: w->size = vec; break;
                case 1: d->scrollbar_width = f; break;
                case 2: d->show_h_scrollbar = b & 1; d->show_v_scrollbar = (b >> 1) & 1; break;
                case 3: d->scroll_offset.x = vec.x; d->scroll_offset.y = vec.y; break;
                case 4: w->needs_layout = false; w->dirty = false; break;
                default: w->size = (Vec2){.x = 0, .y = 0}; break;
                }
            }
        }
        compare_all();
    }

    /* Tear down: destroy every view (which takes its content with it), then
     * the pool widgets that are left; nothing may stay allocated. */
    g_op = "teardown";
    for (int k = 0; k < SLOTS; k++) {
        for (int s = 0; s < 2; s++) {
            g_side = s;
            /* A nested view goes with its parent. */
            if (g_sv[s][k] && !g_sv[s][k]->parent) widget_destroy(g_sv[s][k]);
        }
        sanitize();
    }
    for (int k = 0; k < SLOTS; k++)
        for (int s = 0; s < 2; s++) {
            g_side = s;
            if (g_sv[s][k]) widget_destroy(g_sv[s][k]);
            g_sv[s][k] = NULL;
        }
    sanitize();
    for (int k = 0; k < POOL; k++)
        for (int s = 0; s < 2; s++) {
            g_side = s;
            widget_destroy(g_pool[s][k]);
            g_pool[s][k] = NULL;
        }
    compare_all();
    same_i(g_live[0], 0, "C leaks");
    same_i(g_live[1], 0, "Rust leaks");
}

int main(void) {
    for (int seed = 1; seed <= SEEDS; seed++) run_seed(seed);
    printf("scroll_view parity: %d seeds x %d ops, %lu checks, %lu mismatches\n", SEEDS, OPS,
           g_checks, g_mismatches);
    if (g_mismatches && !PARITY_REPORT_ONLY) return 1;
    return 0;
}
