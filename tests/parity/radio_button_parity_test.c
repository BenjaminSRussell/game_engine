/*
 * radio_button_parity_test.c
 *
 * Runs the original radio button widget (src/engine/ui/widgets/radio_button.c,
 * built with its ten exports renamed to c_ref_*) and the Rust port
 * (rust/engine_ui_radio_button) side by side. Everything the widget calls is a
 * recording stub defined here and shared by both sides: the widget base
 * functions from widget.c (a copy of their behaviour), the unified allocator
 * and the unified logger (which formats each message). Per seed, up to five
 * radio buttons per side go through random create, destroy, set_selected,
 * is_selected, set_group, set_label, set_colors, set_circle_size,
 * set_on_selected, get_widget, the five function-table entries (handle_event
 * with random mouse and key events, render, layout, measure, destroy), direct
 * changes to the widget base (enabled, visible, focusable, focused, state,
 * size, min/max size, a children array) and NULL arguments. The buttons are
 * moved between two parent widgets (and none); each parent's children array
 * also holds a NULL entry and a plain non-radio widget, so selecting a button
 * exercises the sibling deselection. Selection callbacks record their
 * arguments and, at random, re-enter set_selected, clear themselves, shrink
 * the parent's child_count mid-loop or change a button's group. After every
 * operation the driver compares the return value, the full recorded call
 * stream (each stub call with its arguments, floats by bits, pointers as
 * allocation indices, each formatted log line, each callback with its
 * arguments) and every field of every live button, floats by bits. Allocation
 * failures are injected for both allocations in create. Odd seeds fill fresh
 * allocations with 0xA5 instead of zeros; those seeds always set the
 * selection callback straight after create (even seeds do so half the time),
 * because C leaves it uninitialised (the port sets it to NULL).
 */

#include "include/core/logger.h"
#include "include/core/memory.h"
#include "ui/widgets/radio_button.h"

#include <float.h>
#include <limits.h>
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
#define SLOTS 5
#define PARENTS 2

_Static_assert(sizeof(Vec2) == 16 && _Alignof(Vec2) == 16, "Vec2 layout");
_Static_assert(sizeof(Vec4) == 16 && _Alignof(Vec4) == 16, "Vec4 layout");
_Static_assert(sizeof(Widget) == 352, "Widget layout");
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
_Static_assert(offsetof(Widget, render) == 312, "Widget layout");
_Static_assert(offsetof(Widget, handle_event) == 336, "Widget layout");
_Static_assert(sizeof(UIEvent) == 96, "UIEvent layout");
_Static_assert(offsetof(UIEvent, mouse.position) == 32, "UIEvent layout");
_Static_assert(offsetof(UIEvent, mouse.button) == 64, "UIEvent layout");
_Static_assert(offsetof(UIEvent, keyboard.key_code) == 32, "UIEvent layout");
_Static_assert(offsetof(UIEvent, handled) == 80, "UIEvent layout");
_Static_assert(sizeof(UIRadioButton) == 464, "UIRadioButton layout");
_Static_assert(offsetof(UIRadioButton, selected) == 352, "UIRadioButton layout");
_Static_assert(offsetof(UIRadioButton, group_id) == 356, "UIRadioButton layout");
_Static_assert(offsetof(UIRadioButton, label) == 360, "UIRadioButton layout");
_Static_assert(offsetof(UIRadioButton, circle_size) == 368, "UIRadioButton layout");
_Static_assert(offsetof(UIRadioButton, text_padding) == 372, "UIRadioButton layout");
_Static_assert(offsetof(UIRadioButton, circle_color) == 384, "UIRadioButton layout");
_Static_assert(offsetof(UIRadioButton, selected_color) == 400, "UIRadioButton layout");
_Static_assert(offsetof(UIRadioButton, text_color) == 416, "UIRadioButton layout");
_Static_assert(offsetof(UIRadioButton, hover_color) == 432, "UIRadioButton layout");
_Static_assert(offsetof(UIRadioButton, on_selected) == 448, "UIRadioButton layout");
_Static_assert(offsetof(UIRadioButton, user_data) == 456, "UIRadioButton layout");

UIRadioButton *c_ref_ui_radio_button_create(const char *name, const char *label, int group_id);
void c_ref_ui_radio_button_destroy(UIRadioButton *radio);
void c_ref_ui_radio_button_set_selected(UIRadioButton *radio, bool selected);
bool c_ref_ui_radio_button_is_selected(const UIRadioButton *radio);
void c_ref_ui_radio_button_set_group(UIRadioButton *radio, int group_id);
void c_ref_ui_radio_button_set_label(UIRadioButton *radio, const char *label);
void c_ref_ui_radio_button_set_colors(UIRadioButton *radio, Vec4 circle, Vec4 selected, Vec4 text);
void c_ref_ui_radio_button_set_circle_size(UIRadioButton *radio, float size);
void c_ref_ui_radio_button_set_on_selected(UIRadioButton *radio, RadioButtonSelectedCallback callback,
                                           void *user_data);
Widget *c_ref_ui_radio_button_get_widget(UIRadioButton *radio);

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
    case 5: return 3.0e38f;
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

#define ALLOC_CAP 4096
static void *g_allocs[2][ALLOC_CAP];
static int g_alloc_count[2];
static int g_live[2];
static int g_fail_alloc_in[2];   /* fail the n-th next unified_memory_alloc (1 = next) */
static int g_fail_widget_in[2];  /* fail the n-th next widget_create */
static uint32_t g_next_id[2];

static UIRadioButton *g_box[2][SLOTS];
static Widget g_parent[2][PARENTS];
static Widget g_plain[2];
static Widget *g_kids[2][PARENTS][SLOTS + 2];
static UIEvent g_event[2];

/* Pointer token: 0 NULL, 1000+i a live allocation, 2 the side's event, 3+p parent p,
 * 10 the plain sibling, 1 other. */
static long long tok(const void *p) {
    if (!p) return 0;
    for (int i = g_alloc_count[g_side] - 1; i >= 0; i--)
        if (g_allocs[g_side][i] == p) return 1000 + i;
    if (p == &g_event[g_side]) return 2;
    for (int k = 0; k < PARENTS; k++)
        if (p == &g_parent[g_side][k]) return 3 + k;
    if (p == &g_plain[g_side]) return 10;
    return 1;
}

/* ---- call recording ---- */
enum {
    R_ALLOC = 1, R_FREE, R_LOG, R_W_CREATE, R_W_IS_VISIBLE, R_W_IS_ENABLED, R_W_IS_FOCUSED,
    R_W_GET_SIZE, R_W_SET_SIZE, R_W_GET_STATE, R_W_SET_STATE, R_W_SET_FOCUSED,
    R_W_CONTAINS, R_W_INV_LAYOUT, R_W_INV_REDRAW, R_CALLBACK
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
    void *p = malloc(size);
    memset(p, g_fill_pattern ? 0xA5 : 0, size);
    if (g_alloc_count[g_side] < ALLOC_CAP) g_allocs[g_side][g_alloc_count[g_side]++] = p;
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
static void inv_redraw(Widget *w) {
    w->needs_redraw = true;
    w->dirty = true;
    for (uint32_t i = 0; i < w->child_count; i++) inv_redraw(w->children[i]);
}

Widget *widget_create(const char *name) {
    Rec *r = rec(R_W_CREATE);
    if (r) snprintf(r->s, sizeof r->s, "%s", name ? name : "(null)");
    if (g_fail_widget_in[g_side] > 0 && --g_fail_widget_in[g_side] == 0) {
        if (r) r->a[0] = -1;
        return NULL;
    }
    Widget *w = unified_memory_alloc(sizeof(Widget), MEMORY_STRATEGY_TRACKED, MEMORY_FLAG_TRACK,
                                     __FILE__, __LINE__, __func__);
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

bool widget_is_visible(const Widget *w) {
    Rec *r = rec(R_W_IS_VISIBLE);
    if (r) r->a[0] = tok(w);
    return w ? w->visible : false;
}
bool widget_is_enabled(const Widget *w) {
    Rec *r = rec(R_W_IS_ENABLED);
    if (r) r->a[0] = tok(w);
    return w ? w->enabled : false;
}
bool widget_is_focused(const Widget *w) {
    Rec *r = rec(R_W_IS_FOCUSED);
    if (r) r->a[0] = tok(w);
    return w ? w->focused : false;
}
Vec2 widget_get_size(const Widget *w) {
    Rec *r = rec(R_W_GET_SIZE);
    if (r) r->a[0] = tok(w);
    if (!w) return (Vec2){.x = 0, .y = 0};
    return w->size;
}
void widget_set_size(Widget *w, Vec2 size) {
    Rec *r = rec(R_W_SET_SIZE);
    if (r) {
        r->a[0] = tok(w);
        r->a[1] = fbits(size.x);
        r->a[2] = fbits(size.y);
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
WidgetState widget_get_state(const Widget *w) {
    Rec *r = rec(R_W_GET_STATE);
    if (r) r->a[0] = tok(w);
    return w ? w->state : WIDGET_STATE_NORMAL;
}
void widget_set_state(Widget *w, WidgetState state) {
    Rec *r = rec(R_W_SET_STATE);
    if (r) {
        r->a[0] = tok(w);
        r->a[1] = state;
    }
    if (!w) return;
    w->state = state;
    inv_redraw(w);
}
void widget_set_focused(Widget *w, bool focused) {
    Rec *r = rec(R_W_SET_FOCUSED);
    if (r) {
        r->a[0] = tok(w);
        r->a[1] = focused;
    }
    if (!w || !w->focusable) return;
    if (w->focused != focused) {
        w->focused = focused;
        w->state = focused ? WIDGET_STATE_FOCUSED : WIDGET_STATE_NORMAL;
        w->dirty = true; /* widget.c also emits a focus event; no handlers here */
    }
}
bool widget_contains_point(const Widget *w, Vec2 p) {
    Rec *r = rec(R_W_CONTAINS);
    if (r) {
        r->a[0] = tok(w);
        r->a[1] = fbits(p.x);
        r->a[2] = fbits(p.y);
    }
    if (!w || !w->visible) return false;
    return p.x >= 0.0f && p.x <= w->size.x && p.y >= 0.0f && p.y <= w->size.y;
}
void widget_invalidate_layout(Widget *w) {
    Rec *r = rec(R_W_INV_LAYOUT);
    if (r) r->a[0] = tok(w);
    if (w) inv_layout(w);
}
void widget_invalidate_redraw(Widget *w) {
    Rec *r = rec(R_W_INV_REDRAW);
    if (r) r->a[0] = tok(w);
    if (w) inv_redraw(w);
}

/* ---- parents and siblings ---- */
static int g_member[SLOTS]; /* parent index of each slot's button, or -1 */
static void (*g_render_fn[2])(Widget *); /* each side's radio render function */

static void plain_render(Widget *w) { (void)w; }

/* Rebuilds both sides' parent children arrays from g_member: the members in
 * slot order (or reversed), plus a NULL entry and the plain widget at random
 * positions, and points each live button's parent at its parent. */
static void rebuild_parents(void) {
    for (int p = 0; p < PARENTS; p++) {
        int rev = below(2);
        uint32_t null_at = below(SLOTS + 2), plain_at = below(SLOTS + 2);
        int with_null = below(3) != 0, with_plain = below(3) != 0;
        for (int s = 0; s < 2; s++) {
            Widget **kids = g_kids[s][p];
            uint32_t n = 0;
            for (int i = 0; i < SLOTS; i++) {
                int k = rev ? SLOTS - 1 - i : i;
                if (g_member[k] == p && g_box[s][k]) kids[n++] = &g_box[s][k]->base;
            }
            if (with_null) {
                uint32_t at = null_at > n ? n : null_at;
                memmove(&kids[at + 1], &kids[at], (n - at) * sizeof *kids);
                kids[at] = NULL;
                n++;
            }
            if (with_plain) {
                uint32_t at = plain_at > n ? n : plain_at;
                memmove(&kids[at + 1], &kids[at], (n - at) * sizeof *kids);
                kids[at] = &g_plain[s];
                n++;
            }
            g_parent[s][p].children = kids;
            g_parent[s][p].child_count = n;
            g_parent[s][p].child_capacity = SLOTS + 2;
        }
    }
    for (int s = 0; s < 2; s++)
        for (int k = 0; k < SLOTS; k++)
            if (g_box[s][k])
                g_box[s][k]->base.parent = g_member[k] >= 0 ? &g_parent[s][g_member[k]] : NULL;
}

/* ---- selection callbacks ---- */
static int g_reenter_depth;
static int g_cb_mode; /* 0 plain, 1 re-enter once, 2 clear itself, 3 shrink parent, 4 regroup */
static uint32_t g_cb_arg;

static void on_selected_a(UIRadioButton *rb, bool selected, void *ud) {
    Rec *r = rec(R_CALLBACK);
    if (r) {
        r->a[0] = 1;
        r->a[1] = tok(rb);
        r->a[2] = selected;
        r->a[3] = (long long)(uintptr_t)ud;
        r->a[4] = rb ? rb->selected : -1;
    }
    if (g_reenter_depth > 0 || !rb) return;
    g_reenter_depth++;
    switch (g_cb_mode) {
    case 1: API(g_side, ui_radio_button_set_selected, rb, !selected); break;
    case 2: API(g_side, ui_radio_button_set_on_selected, rb, NULL, NULL); break;
    case 3:
        if (rb->base.parent) rb->base.parent->child_count = g_cb_arg % (rb->base.parent->child_count + 1);
        break;
    case 4: {
        UIRadioButton *other = g_box[g_side][g_cb_arg % SLOTS];
        if (other) API(g_side, ui_radio_button_set_group, other, (int)(g_cb_arg % 3));
        break;
    }
    default: break;
    }
    g_reenter_depth--;
}

static void on_selected_b(UIRadioButton *rb, bool selected, void *ud) {
    Rec *r = rec(R_CALLBACK);
    if (r) {
        r->a[0] = 2;
        r->a[1] = tok(rb);
        r->a[2] = selected;
        r->a[3] = (long long)(uintptr_t)ud;
        r->a[4] = rb ? rb->selected : -1;
    }
}

static RadioButtonSelectedCallback pick_cb(uint32_t k) {
    return k == 0 ? NULL : k == 1 ? on_selected_a : on_selected_b;
}
static long long cb_id(RadioButtonSelectedCallback f) {
    return f == NULL ? 0 : f == on_selected_a ? 1 : f == on_selected_b ? 2 : 99;
}

/* ---- comparing the two sides ---- */
static void compare_logs(void) {
    same_i(g_nlog[0], g_nlog[1], "call count");
    same_i(g_nlog[0] <= LOG_CAP, 1, "call log fits");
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

static void same_f(float c, float r, const char *what) { same_i(fbits(c), fbits(r), what); }
static void same_v2(Vec2 c, Vec2 r, const char *what) {
    same_f(c.x, r.x, what);
    same_f(c.y, r.y, what);
}
static void same_v4(Vec4 c, Vec4 r, const char *what) {
    for (int k = 0; k < 4; k++) same_f(c.e[k], r.e[k], what);
}
static void same_edges(BoxEdges c, BoxEdges r, const char *what) {
    same_f(c.top, r.top, what);
    same_f(c.right, r.right, what);
    same_f(c.bottom, r.bottom, what);
    same_f(c.left, r.left, what);
}
static long long tok_side(int side, const void *p) {
    int s = g_side;
    g_side = side;
    long long t = tok(p);
    g_side = s;
    return t;
}

static void compare_box(int slot) {
    UIRadioButton *c = g_box[0][slot], *r = g_box[1][slot];
    same_i(c != NULL, r != NULL, "slot live");
    if (!c || !r) return;
    const Widget *a = &c->base, *b = &r->base;
    same_i(a->id, b->id, "id");
    same_s(a->name, b->name, "name");
    same_i(a->text != NULL, b->text != NULL, "text");
    same_i(tok_side(0, a->parent), tok_side(1, b->parent), "parent");
    same_i(tok_side(0, a->children), tok_side(1, b->children), "children");
    same_i(a->child_count, b->child_count, "child_count");
    same_i(a->child_capacity, b->child_capacity, "child_capacity");
    same_v2(a->position, b->position, "position");
    same_v2(a->size, b->size, "size");
    same_v2(a->min_size, b->min_size, "min_size");
    same_v2(a->max_size, b->max_size, "max_size");
    same_v2(a->preferred_size, b->preferred_size, "preferred_size");
    same_v4(a->background_color, b->background_color, "background_color");
    same_v4(a->border_color, b->border_color, "border_color");
    same_v4(a->text_color, b->text_color, "base text_color");
    same_f(a->border_width, b->border_width, "border_width");
    same_f(a->corner_radius, b->corner_radius, "base corner_radius");
    same_f(a->opacity, b->opacity, "opacity");
    same_i(a->state, b->state, "state");
    same_i(a->visible, b->visible, "visible");
    same_i(a->enabled, b->enabled, "enabled");
    same_i(a->focused, b->focused, "focused");
    same_i(a->hoverable, b->hoverable, "hoverable");
    same_i(a->focusable, b->focusable, "focusable");
    same_i(a->draggable, b->draggable, "draggable");
    same_edges(a->margin, b->margin, "margin");
    same_edges(a->padding, b->padding, "padding");
    same_edges(a->border, b->border, "border");
    same_i(a->event_handlers != NULL, b->event_handlers != NULL, "event_handlers");
    same_i(a->handler_count, b->handler_count, "handler_count");
    same_i(a->focus_navigation, b->focus_navigation, "focus_navigation");
    same_i(a->focus_prev != NULL, b->focus_prev != NULL, "focus_prev");
    same_i(a->focus_next != NULL, b->focus_next != NULL, "focus_next");
    same_i(a->tooltip_text != NULL, b->tooltip_text != NULL, "tooltip_text");
    same_i((long long)(uintptr_t)a->user_data, (long long)(uintptr_t)b->user_data, "base user_data");
    same_i(a->dirty, b->dirty, "dirty");
    same_i(a->needs_layout, b->needs_layout, "needs_layout");
    same_i(a->needs_redraw, b->needs_redraw, "needs_redraw");
    same_i(a->z_index, b->z_index, "z_index");
    same_i(a->destroy != NULL, b->destroy != NULL, "destroy fn");
    same_i(a->render != NULL && a->render == g_render_fn[0],
           b->render != NULL && b->render == g_render_fn[1], "render fn is the radio's");
    same_i(a->layout != NULL, b->layout != NULL, "layout fn");
    same_i(a->measure != NULL, b->measure != NULL, "measure fn");
    same_i(a->handle_event != NULL, b->handle_event != NULL, "handle_event fn");
    same_i(c->selected, r->selected, "selected");
    same_i(c->group_id, r->group_id, "group_id");
    same_s(c->label, r->label, "label");
    same_f(c->circle_size, r->circle_size, "circle_size");
    same_f(c->text_padding, r->text_padding, "text_padding");
    same_v4(c->circle_color, r->circle_color, "circle_color");
    same_v4(c->selected_color, r->selected_color, "selected_color");
    same_v4(c->text_color, r->text_color, "text_color");
    same_v4(c->hover_color, r->hover_color, "hover_color");
    same_i(cb_id(c->on_selected), cb_id(r->on_selected), "on_selected");
    same_i((long long)(uintptr_t)c->user_data, (long long)(uintptr_t)r->user_data, "user_data");
}

static void compare_all(void) {
    compare_logs();
    for (int s = 0; s < SLOTS; s++) compare_box(s);
    same_i(g_live[0], g_live[1], "live allocations");
}

/* ---- random inputs ---- */
static const char *rand_text(char *buf, size_t cap) {
    switch (below(9)) {
    case 0: return NULL;
    case 1: return "";
    case 2: return "Low";
    case 3: return "Medium quality";
    case 4: return "caf\xc3\xa9 \xe2\x97\x8f"; /* UTF-8: strlen counts bytes */
    case 5: {
        size_t n = 1 + below((uint32_t)cap - 1);
        for (size_t i = 0; i < n; i++) buf[i] = (char)('a' + below(26));
        buf[n] = 0;
        return buf;
    }
    case 6: return "%s %d %n"; /* format characters are only ever arguments */
    default: {
        snprintf(buf, cap, "radio%u", below(1000));
        return buf;
    }
    }
}

static int rand_group(void) {
    switch (below(10)) {
    case 8: return -1;
    case 9: return below(2) ? INT_MIN : INT_MAX;
    default: return (int)below(2); /* mostly 0 or 1, so groups collide */
    }
}

static Vec2 rand_v2(void) { return (Vec2){.x = rand_float(), .y = rand_float()}; }
static Vec4 rand_v4(void) {
    return (Vec4){.x = rand_float(), .y = rand_float(), .z = rand_float(), .w = rand_float()};
}

static UIEvent rand_event(UIRadioButton *any) {
    UIEvent e;
    memset(&e, 0, sizeof e);
    uint32_t t = below(10);
    static const UIEventType types[] = {UI_EVENT_MOUSE_ENTER, UI_EVENT_MOUSE_LEAVE,
                                        UI_EVENT_MOUSE_DOWN,  UI_EVENT_MOUSE_UP,
                                        UI_EVENT_MOUSE_DOWN,  UI_EVENT_MOUSE_UP,
                                        UI_EVENT_KEY_PRESS,   UI_EVENT_KEY_PRESS};
    e.type = t < 8 ? types[t] : (UIEventType)below(30);
    e.timestamp = next_u32();
    e.modifiers = (UIModifiers)below(64);
    if (e.type == UI_EVENT_KEY_PRESS || (e.type >= UI_EVENT_KEY_DOWN && e.type <= UI_EVENT_KEY_UP)) {
        static const uint32_t keys[] = {32, 13, 32, 13, 10, 65, 0, 0xFFFFFFFFu, 32 + 256};
        e.keyboard.key_code = keys[below(9)];
        e.keyboard.scan_code = below(200);
        e.keyboard.repeat = below(2);
        e.keyboard.character = (char)below(128);
    } else {
        e.mouse.button = below(4) ? UI_MOUSE_BUTTON_LEFT : (UIMouseButton)below(7);
        Vec2 sz = any ? any->base.size : (Vec2){.x = 50, .y = 20};
        switch (below(6)) {
        case 0: e.mouse.position = (Vec2){.x = 0, .y = 0}; break;
        case 1: e.mouse.position = sz; break; /* the far edge counts as inside */
        case 2:
        case 3: e.mouse.position = (Vec2){.x = sz.x * 0.5f, .y = sz.y * 0.5f}; break;
        default: e.mouse.position = rand_v2(); break;
        }
        e.mouse.global_position = rand_v2();
        e.mouse.wheel_delta = rand_float();
        e.mouse.click_count = (int32_t)below(3);
    }
    return e;
}

/* ---- the operations ---- */
static unsigned long g_sibling_deselects; /* see the count in run_seed */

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
        for (int k = 0; k < SLOTS; k++) g_box[s][k] = NULL;
        memset(g_parent[s], 0, sizeof g_parent[s]);
        memset(&g_plain[s], 0, sizeof g_plain[s]);
        g_plain[s].render = plain_render;
        g_plain[s].visible = true;
    }
    for (int k = 0; k < SLOTS; k++) g_member[k] = -1;

    for (g_step = 0; g_step < OPS; g_step++) {
        int slot = (int)below(SLOTS);
        uint32_t op = below(20);
        bool was_selected[SLOTS];
        for (int k = 0; k < SLOTS; k++) was_selected[k] = g_box[0][k] && g_box[0][k]->selected;
        char tbuf[2][80];
        g_cb_mode = (int)below(5);
        g_cb_arg = next_u32();
        /* Any random inputs are drawn once and used on both sides. */
        if (op <= 1 && g_box[0][slot] == NULL) {
            g_op = "create";
            const char *name = rand_text(tbuf[0], sizeof tbuf[0]);
            const char *label = rand_text(tbuf[1], sizeof tbuf[1]);
            int group = rand_group();
            int fail = below(10) == 0 ? 1 + (int)below(2) : 0;
            uint32_t cbk = below(3);
            void *ud = (void *)(uintptr_t)below(5);
            int member = (int)below(PARENTS + 1) - 1;
            int set_cb = g_fill_pattern || below(2);
            for (int s = 0; s < 2; s++) {
                g_side = s;
                g_fail_alloc_in[s] = fail == 1 ? 1 : 0;
                g_fail_widget_in[s] = fail == 2 ? 1 : 0;
                UIRadioButton *b = API(s, ui_radio_button_create, name, label, group);
                g_fail_alloc_in[s] = g_fail_widget_in[s] = 0;
                if (b && set_cb) API(s, ui_radio_button_set_on_selected, b, pick_cb(cbk), ud);
                if (b && !g_render_fn[s]) g_render_fn[s] = b->base.render;
                g_box[s][slot] = b;
            }
            g_member[slot] = g_box[0][slot] ? member : -1;
            same_i(tok_side(0, g_box[0][slot]), tok_side(1, g_box[1][slot]), "create result");
        } else if (op <= 1 && below(3) == 0) {
            /* Destroy a third of the time, so most slots stay live. */
            g_op = "destroy";
            int null_arg = below(8) == 0;
            for (int s = 0; s < 2; s++) {
                g_side = s;
                API(s, ui_radio_button_destroy, null_arg ? NULL : g_box[s][slot]);
                if (!null_arg) g_box[s][slot] = NULL;
            }
            if (!null_arg) g_member[slot] = -1;
        } else if (op <= 4) {
            g_op = "set_selected";
            bool v = below(4) != 0;
            for (int s = 0; s < 2; s++) {
                g_side = s;
                API(s, ui_radio_button_set_selected, g_box[s][slot], v);
            }
        } else if (op == 5) {
            g_op = "is_selected";
            bool res[2];
            for (int s = 0; s < 2; s++) {
                g_side = s;
                res[s] = API(s, ui_radio_button_is_selected, g_box[s][slot]);
            }
            same_i(res[0], res[1], "is_selected");
        } else if (op == 6) {
            g_op = "set_group";
            int group = rand_group();
            for (int s = 0; s < 2; s++) {
                g_side = s;
                API(s, ui_radio_button_set_group, g_box[s][slot], group);
            }
        } else if (op == 7) {
            g_op = "set_label";
            const char *label = rand_text(tbuf[0], sizeof tbuf[0]);
            /* The button's own label: safe in the port only (C frees it before
             * copying), so C gets an equal string in a separate buffer. */
            int own = below(6) == 0 && g_box[0][slot] && g_box[1][slot];
            for (int s = 0; s < 2; s++) {
                g_side = s;
                const char *arg = label;
                if (own && s == 0) {
                    arg = NULL;
                    if (g_box[0][slot]->label) {
                        snprintf(tbuf[1], sizeof tbuf[1], "%s", g_box[0][slot]->label);
                        arg = tbuf[1];
                    }
                } else if (own) {
                    arg = g_box[1][slot]->label;
                }
                API(s, ui_radio_button_set_label, g_box[s][slot], arg);
            }
        } else if (op == 8) {
            g_op = "set_colors";
            Vec4 a = rand_v4(), b = rand_v4(), c = rand_v4();
            for (int s = 0; s < 2; s++) {
                g_side = s;
                API(s, ui_radio_button_set_colors, g_box[s][slot], a, b, c);
            }
        } else if (op == 9) {
            g_op = "set_circle_size";
            float v = rand_float();
            for (int s = 0; s < 2; s++) {
                g_side = s;
                API(s, ui_radio_button_set_circle_size, g_box[s][slot], v);
            }
        } else if (op == 10) {
            g_op = "set_on_selected";
            RadioButtonSelectedCallback f = pick_cb(below(3));
            void *ud = (void *)(uintptr_t)below(1000);
            for (int s = 0; s < 2; s++) {
                g_side = s;
                API(s, ui_radio_button_set_on_selected, g_box[s][slot], f, ud);
            }
        } else if (op == 11) {
            g_op = "get_widget";
            long long t[2];
            for (int s = 0; s < 2; s++) {
                g_side = s;
                Widget *w = API(s, ui_radio_button_get_widget, g_box[s][slot]);
                t[s] = tok(w);
                if (w && (void *)w != (void *)g_box[s][slot]) t[s] = -5;
            }
            same_i(t[0], t[1], "get_widget");
        } else if (op <= 14) {
            g_op = "handle_event";
            if (!g_box[0][slot] || !g_box[1][slot]) continue;
            UIEvent e = rand_event(g_box[0][slot]);
            int which = below(12); /* 0: NULL widget, 1: NULL event */
            bool res[2];
            for (int s = 0; s < 2; s++) {
                g_side = s;
                g_event[s] = e;
                Widget *w = &g_box[s][slot]->base;
                res[s] = w->handle_event(which == 0 ? NULL : w, which == 1 ? NULL : &g_event[s]);
            }
            same_i(res[0], res[1], "handle_event result");
            same_i(g_event[0].handled, g_event[1].handled, "event handled");
            same_i(memcmp(&g_event[0], &g_event[1], sizeof(UIEvent)), 0, "event bytes");
        } else if (op == 15) {
            g_op = "render";
            if (!g_box[0][slot] || !g_box[1][slot]) continue;
            int null_w = below(8) == 0;
            for (int s = 0; s < 2; s++) {
                g_side = s;
                Widget *w = &g_box[s][slot]->base;
                w->render(null_w ? NULL : w);
            }
        } else if (op == 16) {
            g_op = "layout";
            if (!g_box[0][slot] || !g_box[1][slot]) continue;
            int null_w = below(8) == 0;
            int reset = below(2);
            Vec2 sz = (Vec2){.x = below(3) ? 0.0f : rand_float(), .y = below(3) ? 0.0f : rand_float()};
            float aw = rand_float(), ah = rand_float();
            for (int s = 0; s < 2; s++) {
                g_side = s;
                Widget *w = &g_box[s][slot]->base;
                if (reset) w->size = sz;
                w->layout(null_w ? NULL : w, aw, ah);
            }
        } else if (op == 17) {
            g_op = "measure";
            if (!g_box[0][slot] || !g_box[1][slot]) continue;
            int null_w = below(8) == 0;
            float aw = rand_float(), ah = rand_float();
            Size m[2];
            for (int s = 0; s < 2; s++) {
                g_side = s;
                Widget *w = &g_box[s][slot]->base;
                m[s] = w->measure(null_w ? NULL : w, aw, ah);
            }
            same_v2(m[0], m[1], "measure");
        } else if (op == 18) {
            g_op = "destroy_fn";
            if (!g_box[0][slot] || !g_box[1][slot]) continue;
            int null_w = below(4) == 0;
            for (int s = 0; s < 2; s++) {
                g_side = s;
                Widget *w = &g_box[s][slot]->base;
                w->destroy(null_w ? NULL : w);
            }
        } else {
            g_op = "poke base";
            if (!g_box[0][slot] || !g_box[1][slot]) continue;
            uint32_t what = below(11);
            uint32_t v = next_u32();
            Vec2 vec = rand_v2();
            if (what >= 9) {
                g_op = "move parent";
                g_member[slot] = (int)(v % (PARENTS + 1)) - 1;
            } else {
                for (int s = 0; s < 2; s++) {
                    g_side = s;
                    Widget *w = &g_box[s][slot]->base;
                    switch (what) {
                    case 0: w->enabled = v & 1; break;
                    case 1: w->visible = v & 1; break;
                    case 2: w->focusable = v & 1; break;
                    case 3: w->focused = v & 1; break;
                    case 4: w->state = (WidgetState)(v % 8); break;
                    case 5: w->size = vec; break;
                    case 6: w->min_size = vec; break;
                    case 7: w->max_size = vec; break;
                    default:
                        if (!w->children)
                            w->children = unified_memory_alloc(4 * sizeof(Widget *),
                                                               MEMORY_STRATEGY_TRACKED,
                                                               MEMORY_FLAG_TRACK, __FILE__,
                                                               __LINE__, __func__);
                        break;
                    }
                }
            }
        }
        /* Coverage: count buttons (C side) other than the one operated on that the
         * operation deselected. */
        for (int k = 0; k < SLOTS; k++)
            if (k != slot && was_selected[k] && g_box[0][k] && !g_box[0][k]->selected)
                g_sibling_deselects++;
        rebuild_parents();
        compare_all();
    }

    /* Tear down: destroy everything, then nothing may be left allocated. */
    g_op = "teardown";
    for (int k = 0; k < SLOTS; k++) {
        g_member[k] = -1;
        for (int s = 0; s < 2; s++) {
            g_side = s;
            API(s, ui_radio_button_destroy, g_box[s][k]);
            g_box[s][k] = NULL;
        }
    }
    compare_all();
    same_i(g_live[0], 0, "C leaks");
    same_i(g_live[1], 0, "Rust leaks");
}

static void null_args(void) {
    g_seed = -1;
    g_step = 0;
    g_op = "null args";
    Vec4 v = {.x = 1, .y = 2, .z = 3, .w = 4};
    long long r[2][2];
    for (int s = 0; s < 2; s++) {
        g_side = s;
        API(s, ui_radio_button_destroy, NULL);
        API(s, ui_radio_button_set_selected, NULL, true);
        r[s][0] = API(s, ui_radio_button_is_selected, NULL);
        API(s, ui_radio_button_set_group, NULL, 4);
        API(s, ui_radio_button_set_label, NULL, "x");
        API(s, ui_radio_button_set_colors, NULL, v, v, v);
        API(s, ui_radio_button_set_circle_size, NULL, 3.0f);
        API(s, ui_radio_button_set_on_selected, NULL, on_selected_a, NULL);
        r[s][1] = tok(API(s, ui_radio_button_get_widget, NULL));
    }
    for (int k = 0; k < 2; k++) same_i(r[0][k], r[1][k], "null result");
    compare_logs();
}

int main(void) {
    null_args();
    for (int seed = 1; seed <= SEEDS; seed++) run_seed(seed);
    printf("radio_button parity: %d seeds x %d ops, %lu checks, %lu mismatches"
           " (%lu sibling deselections)\n",
           SEEDS, OPS, g_checks, g_mismatches, g_sibling_deselects);
    if (g_mismatches && !PARITY_REPORT_ONLY) return 1;
    return 0;
}
