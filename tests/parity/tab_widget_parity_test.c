/*
 * tab_widget_parity_test.c
 *
 * Runs the original tab widget (src/engine/ui/widgets/tab_widget.c, built
 * with its four exports renamed to c_ref_*) and the Rust port
 * (rust/engine_ui_tab_widget) side by side. Everything the widget calls is a
 * recording stub defined here and shared by both sides: the widget base
 * functions from widget.c (a copy of their behaviour, children arrays
 * included), button_create / button_set_on_click from button.c, the unified
 * allocator and the unified logger (which formats each message). Per seed,
 * up to three tab widgets per side go through random create (with injected
 * allocation failures for the widget and both containers), destroy (the base
 * widget_destroy), add_tab (new pages, NULL pages, NULL widgets, re-adding a
 * page the widget already has, injected button failures), set_active_tab
 * (in and out of range), get_active_tab, the layout function with random
 * sizes (pages and buttons may carry a recording layout function), clicks on
 * the tab buttons (on the button itself and on other widgets), the destroy
 * function, and direct changes to header_height, the tab colours and the
 * containers' size limits. After every operation the driver compares the
 * return value, the full recorded call stream (each stub call with its
 * arguments, floats by bits, pointers as allocation indices, each formatted
 * log line) and every field of every live tab widget and of its whole child
 * tree, floats by bits. Odd seeds fill fresh allocations with 0xA5 instead
 * of zeros. Button failures are injected on even seeds only and never for the
 * first tab: C then reads an unused slot of the header's children array, which
 * is defined only when that slot is zeroed and the array exists.
 */

#include "include/core/logger.h"
#include "include/core/memory.h"
#include "ui/widgets/tab_widget.h"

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
#define MAX_PAGES 8

_Static_assert(sizeof(Vec2) == 16 && _Alignof(Vec2) == 16, "Vec2 layout");
_Static_assert(sizeof(Vec4) == 16 && _Alignof(Vec4) == 16, "Vec4 layout");
_Static_assert(sizeof(Widget) == 352, "Widget layout");
_Static_assert(offsetof(Widget, children) == 32, "Widget layout");
_Static_assert(offsetof(Widget, child_count) == 40, "Widget layout");
_Static_assert(offsetof(Widget, child_capacity) == 44, "Widget layout");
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
_Static_assert(sizeof(TabWidget) == 432, "TabWidget layout");
_Static_assert(offsetof(TabWidget, header_container) == 352, "TabWidget layout");
_Static_assert(offsetof(TabWidget, content_container) == 360, "TabWidget layout");
_Static_assert(offsetof(TabWidget, active_tab_index) == 368, "TabWidget layout");
_Static_assert(offsetof(TabWidget, header_height) == 372, "TabWidget layout");
_Static_assert(offsetof(TabWidget, header_background_color) == 384, "TabWidget layout");
_Static_assert(offsetof(TabWidget, active_tab_color) == 400, "TabWidget layout");
_Static_assert(offsetof(TabWidget, inactive_tab_color) == 416, "TabWidget layout");

TabWidget *c_ref_tab_widget_create(const char *name);
void c_ref_tab_widget_add_tab(TabWidget *tabs, const char *title, Widget *content);
void c_ref_tab_widget_set_active_tab(TabWidget *tabs, int32_t index);
int32_t c_ref_tab_widget_get_active_tab(const TabWidget *tabs);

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

#define ALLOC_CAP 8192
static void *g_allocs[2][ALLOC_CAP];
static int g_alloc_count[2];
static int g_live[2];
static int g_fail_alloc_in[2]; /* fail the n-th next unified_memory_alloc (1 = next) */
static uint32_t g_next_id[2];

static TabWidget *g_tabs[2][SLOTS];
static UIEvent g_event[2];

/* Pointer token: 0 NULL, 1000+i a live allocation, 2 the side's event, 1 other. */
static long long tok(const void *p) {
    if (!p) return 0;
    for (int i = g_alloc_count[g_side] - 1; i >= 0; i--)
        if (g_allocs[g_side][i] == p) return 1000 + i;
    if (p == &g_event[g_side]) return 2;
    return 1;
}

/* ---- call recording ---- */
enum {
    R_ALLOC = 1, R_FREE, R_LOG, R_W_INIT, R_W_CREATE, R_W_DESTROY, R_W_ADD_CHILD, R_W_SET_POS,
    R_W_SET_SIZE, R_W_SET_BG, R_W_SET_VISIBLE, R_W_INV_LAYOUT, R_B_CREATE, R_B_ON_CLICK,
    R_LAYOUT_CB
};

typedef struct {
    int fn;
    long long a[5];
    char s[300];
} Rec;

#define LOG_CAP 512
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
    /* malloc: MinGW has no posix_memalign; its malloc is 16-byte aligned. */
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

static void init_fields(Widget *w, const char *name) {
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
}

bool widget_init(Widget *w, const char *name) {
    Rec *r = rec(R_W_INIT);
    if (r) {
        r->a[0] = tok(w);
        snprintf(r->s, sizeof r->s, "%s", name ? name : "(null)");
    }
    if (!w) return false;
    init_fields(w, name);
    return true;
}

static Widget *create_widget(const char *name) {
    Widget *w = unified_memory_alloc(sizeof(Widget), MEMORY_STRATEGY_TRACKED, MEMORY_FLAG_TRACK,
                                     __FILE__, __LINE__, __func__);
    if (!w) return NULL;
    init_fields(w, name);
    return w;
}

Widget *widget_create(const char *name) {
    Rec *r = rec(R_W_CREATE);
    if (r) snprintf(r->s, sizeof r->s, "%s", name ? name : "(null)");
    Widget *w = create_widget(name);
    if (r) r->a[0] = w ? tok(w) : -1;
    return w;
}

static void destroy_tree(Widget *w) {
    if (!w) return;
    if (w->destroy) w->destroy(w);
    for (uint32_t i = 0; i < w->child_count; i++) destroy_tree(w->children[i]);
    if (w->children) unified_memory_free(w->children, __FILE__, __LINE__, __func__);
    free(w->name);
    free(w->text);
    free(w->tooltip_text);
    unified_memory_free(w, __FILE__, __LINE__, __func__);
}

void widget_destroy(Widget *w) {
    Rec *r = rec(R_W_DESTROY);
    if (r) r->a[0] = tok(w);
    destroy_tree(w);
}

static void remove_child(Widget *parent, Widget *child) {
    uint32_t at = UINT32_MAX;
    for (uint32_t i = 0; i < parent->child_count; i++)
        if (parent->children[i] == child) {
            at = i;
            break;
        }
    if (at == UINT32_MAX) return;
    child->parent = NULL;
    for (uint32_t i = at; i < parent->child_count - 1; i++)
        parent->children[i] = parent->children[i + 1];
    parent->child_count--;
    inv_layout(parent);
}

void widget_add_child(Widget *parent, Widget *child) {
    Rec *r = rec(R_W_ADD_CHILD);
    if (r) {
        r->a[0] = tok(parent);
        r->a[1] = tok(child);
    }
    if (!parent || !child) return;
    if (child->parent) remove_child(child->parent, child);
    if (parent->child_count >= parent->child_capacity) {
        uint32_t cap = parent->child_capacity == 0 ? 8 : parent->child_capacity * 2;
        /* memory_realloc: a new block (pattern-filled like every allocation,
         * so the unused slots hold what realloc would leave), the old slots
         * copied over, the old block freed. */
        Widget **arr = unified_memory_alloc(cap * sizeof(Widget *), MEMORY_STRATEGY_TRACKED,
                                            MEMORY_FLAG_TRACK, __FILE__, __LINE__, __func__);
        if (!arr) {
            if (r) r->a[2] = -1;
            return;
        }
        if (parent->children) {
            memcpy(arr, parent->children, parent->child_count * sizeof(Widget *));
            unified_memory_free(parent->children, __FILE__, __LINE__, __func__);
        }
        parent->children = arr;
        parent->child_capacity = cap;
    }
    child->parent = parent;
    parent->children[parent->child_count++] = child;
    inv_layout(parent);
    child->dirty = true;
}

void widget_set_position(Widget *w, Vec2 p) {
    Rec *r = rec(R_W_SET_POS);
    if (r) {
        r->a[0] = tok(w);
        r->a[1] = fbits(p.x);
        r->a[2] = fbits(p.y);
    }
    if (!w) return;
    if (w->position.x != p.x || w->position.y != p.y) {
        w->position = p;
        w->dirty = true;
        inv_layout(w);
    }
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

void widget_set_background_color(Widget *w, Vec4 color) {
    Rec *r = rec(R_W_SET_BG);
    if (r) {
        r->a[0] = tok(w);
        for (int k = 0; k < 4; k++) r->a[1 + k] = fbits(color.e[k]);
    }
    if (!w) return;
    w->background_color = color;
    inv_redraw(w);
}

void widget_set_visible(Widget *w, bool visible) {
    Rec *r = rec(R_W_SET_VISIBLE);
    if (r) {
        r->a[0] = tok(w);
        r->a[1] = visible;
    }
    if (!w) return;
    if (w->visible != visible) {
        w->visible = visible;
        if (!visible && w->focused) w->focused = false; /* widget_release_focus */
        w->dirty = true;
        inv_layout(w);
    }
}

void widget_invalidate_layout(Widget *w) {
    Rec *r = rec(R_W_INV_LAYOUT);
    if (r) r->a[0] = tok(w);
    if (w) inv_layout(w);
}

/* ---- button.c stubs ---- */
static void button_destroy_stub(Widget *w) {
    if (!w) return;
    Button *b = (Button *)w;
    free(b->label);
    b->label = NULL;
}

Button *button_create(const char *name, const char *label) {
    Rec *r = rec(R_B_CREATE);
    if (r) snprintf(r->s, sizeof r->s, "%s|%s", name ? name : "(null)", label ? label : "(null)");
    Button *b = unified_memory_alloc(sizeof(Button), MEMORY_STRATEGY_TRACKED, MEMORY_FLAG_TRACK,
                                     __FILE__, __LINE__, __func__);
    if (!b) {
        if (r) r->a[0] = -1;
        return NULL;
    }
    init_fields(&b->widget, name);
    b->widget.destroy = button_destroy_stub;
    b->label = label ? strdup(label) : NULL;
    b->on_click = NULL;
    b->on_click_user_data = NULL;
    b->normal_color = (Vec4){.x = 0.2f, .y = 0.2f, .z = 0.2f, .w = 1.0f};
    b->widget.background_color = b->normal_color;
    b->widget.focusable = true;
    if (r) r->a[0] = tok(b);
    return b;
}

void button_set_on_click(Button *b, UIEventCallback callback, void *user_data) {
    Rec *r = rec(R_B_ON_CLICK);
    if (r) {
        r->a[0] = tok(b);
        r->a[1] = callback != NULL;
        r->a[2] = tok(user_data);
    }
    if (!b) return;
    b->on_click = callback;
    b->on_click_user_data = user_data;
}

/* ---- a recording layout function for pages and buttons ---- */
static void rec_layout(Widget *w, float aw, float ah) {
    Rec *r = rec(R_LAYOUT_CB);
    if (r) {
        r->a[0] = tok(w);
        r->a[1] = fbits(aw);
        r->a[2] = fbits(ah);
    }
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

static void same_f(float c, float r, const char *what) { same_i(fbits(c), fbits(r), what); }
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
static long long fn_id(const void *f) {
    if (!f) return 0;
    if (f == (const void *)rec_layout) return 1;
    if (f == (const void *)button_destroy_stub) return 2;
    return 3; /* the tab widget's own functions (different on each side) */
}

static int is_button(const Widget *w) { return w->destroy == button_destroy_stub; }

static void compare_widget(const Widget *a, const Widget *b, int depth) {
    same_i(tok_side(0, a), tok_side(1, b), "widget");
    same_i(a->id, b->id, "id");
    same_s(a->name, b->name, "name");
    same_i(tok_side(0, a->parent), tok_side(1, b->parent), "parent");
    same_i(tok_side(0, a->children), tok_side(1, b->children), "children");
    same_i(a->child_count, b->child_count, "child_count");
    same_i(a->child_capacity, b->child_capacity, "child_capacity");
    same_v2(a->position, b->position, "position");
    same_v2(a->size, b->size, "size");
    same_v2(a->min_size, b->min_size, "min_size");
    same_v2(a->max_size, b->max_size, "max_size");
    same_v4(a->background_color, b->background_color, "background_color");
    same_i(a->visible, b->visible, "visible");
    same_i(a->focused, b->focused, "focused");
    same_i(a->focusable, b->focusable, "focusable");
    same_i(a->dirty, b->dirty, "dirty");
    same_i(a->needs_layout, b->needs_layout, "needs_layout");
    same_i(a->needs_redraw, b->needs_redraw, "needs_redraw");
    same_i(fn_id((const void *)a->destroy), fn_id((const void *)b->destroy), "destroy fn");
    same_i(fn_id((const void *)a->layout), fn_id((const void *)b->layout), "layout fn");
    same_i(a->render != NULL, b->render != NULL, "render fn");
    same_i(a->measure != NULL, b->measure != NULL, "measure fn");
    same_i(a->handle_event != NULL, b->handle_event != NULL, "handle_event fn");
    if (is_button(a) && is_button(b)) {
        const Button *x = (const Button *)a, *y = (const Button *)b;
        same_s(x->label, y->label, "button label");
        same_i(x->on_click != NULL, y->on_click != NULL, "on_click");
        same_i(tok_side(0, x->on_click_user_data), tok_side(1, y->on_click_user_data),
               "on_click user_data");
    }
    if (depth > 4 || a->child_count != b->child_count) return;
    for (uint32_t i = 0; i < a->child_count; i++)
        compare_widget(a->children[i], b->children[i], depth + 1);
}

static void compare_tabs(int slot) {
    TabWidget *c = g_tabs[0][slot], *r = g_tabs[1][slot];
    same_i(c != NULL, r != NULL, "slot live");
    if (!c || !r) return;
    compare_widget(&c->widget, &r->widget, 0);
    same_i(tok_side(0, c->header_container), tok_side(1, r->header_container), "header_container");
    same_i(tok_side(0, c->content_container), tok_side(1, r->content_container),
           "content_container");
    same_i(c->active_tab_index, r->active_tab_index, "active_tab_index");
    same_f(c->header_height, r->header_height, "header_height");
    same_i(memcmp(&c->header_background_color, &r->header_background_color, sizeof(Vec4)), 0,
           "header_background_color bytes");
    same_v4(c->active_tab_color, r->active_tab_color, "active_tab_color");
    same_v4(c->inactive_tab_color, r->inactive_tab_color, "inactive_tab_color");
}

static void compare_all(void) {
    compare_logs();
    for (int s = 0; s < SLOTS; s++) compare_tabs(s);
    same_i(g_live[0], g_live[1], "live allocations");
}

/* ---- random inputs ---- */
static const char *rand_text(char *buf, size_t cap) {
    switch (below(8)) {
    case 0: return NULL;
    case 1: return "";
    case 2: return "General";
    case 3: return "caf\xc3\xa9";
    case 4: {
        size_t n = 1 + below((uint32_t)cap - 1);
        for (size_t i = 0; i < n; i++) buf[i] = (char)('a' + below(26));
        buf[n] = 0;
        return buf;
    }
    case 5: return "%s %d %n"; /* format characters are only ever arguments */
    default: {
        snprintf(buf, cap, "tab%u", below(1000));
        return buf;
    }
    }
}

static Vec2 rand_v2(void) { return (Vec2){.x = rand_float(), .y = rand_float()}; }
static Vec4 rand_v4(void) {
    return (Vec4){.x = rand_float(), .y = rand_float(), .z = rand_float(), .w = rand_float()};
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
        g_fail_alloc_in[s] = 0;
        for (int k = 0; k < SLOTS; k++) g_tabs[s][k] = NULL;
    }

    for (g_step = 0; g_step < OPS; g_step++) {
        int slot = (int)below(SLOTS);
        uint32_t op = below(16);
        char tbuf[80];
        TabWidget *t0 = g_tabs[0][slot];
        /* Any random inputs are drawn once and used on both sides. */
        if (op == 0 && t0 == NULL) {
            g_op = "create";
            const char *name = rand_text(tbuf, sizeof tbuf);
            int fail = below(8) == 0 ? 1 + (int)below(3) : 0; /* the widget, header, content */
            for (int s = 0; s < 2; s++) {
                g_side = s;
                g_fail_alloc_in[s] = fail;
                g_tabs[s][slot] = API(s, tab_widget_create, name);
                g_fail_alloc_in[s] = 0;
            }
            same_i(tok_side(0, g_tabs[0][slot]), tok_side(1, g_tabs[1][slot]), "create result");
        } else if (op == 0 || (op == 1 && below(3) == 0)) {
            g_op = "destroy";
            for (int s = 0; s < 2; s++) {
                g_side = s;
                widget_destroy((Widget *)g_tabs[s][slot]);
                g_tabs[s][slot] = NULL;
            }
        } else if (op <= 5) {
            g_op = "add_tab";
            int pages = t0 ? (int)t0->content_container->child_count : 0;
            int headers = t0 ? (int)t0->header_container->child_count : 0;
            uint32_t kind = below(20); /* 0: NULL page, 1: NULL widget, 2-3: re-add a page */
            if (t0 && kind >= 2 && pages >= MAX_PAGES) continue;
            const char *title = rand_text(tbuf, sizeof tbuf);
            int with_layout = below(3) == 0;
            int fail_button = !g_fill_pattern && headers >= 1 && below(6) == 0;
            uint32_t readd = pages ? below((uint32_t)pages) : 0;
            for (int s = 0; s < 2; s++) {
                g_side = s;
                TabWidget *t = g_tabs[s][slot];
                Widget *page = NULL;
                if (kind == 0) {
                    page = NULL;
                } else if (kind <= 3 && kind >= 2 && t && pages > 0) {
                    page = t->content_container->children[readd];
                } else {
                    page = widget_create("Page");
                    if (page && with_layout) page->layout = rec_layout;
                }
                g_fail_alloc_in[s] = fail_button ? 1 : 0;
                API(s, tab_widget_add_tab, kind == 1 ? NULL : t, title, page);
                g_fail_alloc_in[s] = 0;
                /* A page that was not added belongs to nobody: free it. */
                if (page && !page->parent) widget_destroy(page);
            }
        } else if (op <= 8) {
            g_op = "set_active_tab";
            int pages = t0 ? (int)t0->content_container->child_count : 0;
            int32_t idx;
            switch (below(8)) {
            case 0: idx = -1 - (int32_t)below(3); break;
            case 1: idx = pages + (int32_t)below(3); break;
            case 2: idx = below(2) ? INT32_MIN : INT32_MAX; break;
            default: idx = pages ? (int32_t)below((uint32_t)pages) : 0; break;
            }
            int null_t = below(12) == 0;
            for (int s = 0; s < 2; s++) {
                g_side = s;
                API(s, tab_widget_set_active_tab, null_t ? NULL : g_tabs[s][slot], idx);
            }
        } else if (op == 9) {
            g_op = "get_active_tab";
            int null_t = below(8) == 0;
            int32_t res[2];
            for (int s = 0; s < 2; s++) {
                g_side = s;
                res[s] = API(s, tab_widget_get_active_tab, null_t ? NULL : g_tabs[s][slot]);
            }
            same_i(res[0], res[1], "get_active_tab");
        } else if (op <= 11) {
            g_op = "layout";
            if (!t0 || !g_tabs[1][slot]) continue;
            float aw = below(3) ? (float)below(2000) : rand_float();
            float ah = below(3) ? (float)below(2000) : rand_float();
            for (int s = 0; s < 2; s++) {
                g_side = s;
                Widget *w = &g_tabs[s][slot]->widget;
                w->layout(w, aw, ah);
            }
        } else if (op <= 13) {
            g_op = "click";
            if (!t0 || !g_tabs[1][slot]) continue;
            uint32_t headers = t0->header_container->child_count;
            if (!headers) continue;
            uint32_t bi = below(headers);
            uint32_t target = below(8); /* 0: another button, 1: a page, 2: the widget, else self */
            uint32_t other = below(headers);
            uint32_t pages = t0->content_container->child_count;
            uint32_t pi = pages ? below(pages) : 0;
            bool res[2];
            for (int s = 0; s < 2; s++) {
                g_side = s;
                TabWidget *t = g_tabs[s][slot];
                Button *b = (Button *)t->header_container->children[bi];
                Widget *w = &b->widget;
                if (target == 0) w = t->header_container->children[other];
                else if (target == 1 && pages) w = t->content_container->children[pi];
                else if (target == 2) w = &t->widget;
                memset(&g_event[s], 0, sizeof g_event[s]);
                g_event[s].type = UI_EVENT_MOUSE_UP;
                res[s] = b->on_click(w, &g_event[s], b->on_click_user_data);
            }
            same_i(res[0], res[1], "click result");
        } else if (op == 14) {
            g_op = "destroy_fn";
            if (!t0 || !g_tabs[1][slot]) continue;
            for (int s = 0; s < 2; s++) {
                g_side = s;
                Widget *w = &g_tabs[s][slot]->widget;
                w->destroy(w);
            }
        } else {
            g_op = "poke";
            if (!t0 || !g_tabs[1][slot]) continue;
            uint32_t what = below(7);
            float f = rand_float();
            float hh = (float)below(3) * 15.0f;
            Vec4 v = rand_v4();
            Vec2 v2 = rand_v2();
            uint32_t headers = t0->header_container->child_count;
            uint32_t bi = headers ? below(headers) : 0;
            for (int s = 0; s < 2; s++) {
                g_side = s;
                TabWidget *t = g_tabs[s][slot];
                switch (what) {
                case 0: t->header_height = f; break;
                case 1: t->active_tab_color = v; break;
                case 2: t->inactive_tab_color = v; break;
                case 3: t->header_container->min_size = v2; break;
                case 4: t->content_container->max_size = v2; break;
                case 5:
                    if (headers) {
                        Widget *b = t->header_container->children[bi];
                        b->layout = b->layout ? NULL : rec_layout;
                    }
                    break;
                default: t->header_height = hh; break;
                }
            }
        }
        compare_all();
    }

    /* Tear down: destroy everything, then nothing may be left allocated. */
    g_op = "teardown";
    for (int k = 0; k < SLOTS; k++)
        for (int s = 0; s < 2; s++) {
            g_side = s;
            widget_destroy((Widget *)g_tabs[s][k]);
            g_tabs[s][k] = NULL;
        }
    compare_all();
    same_i(g_live[0], 0, "C leaks");
    same_i(g_live[1], 0, "Rust leaks");
}

static void null_args(void) {
    g_seed = -1;
    g_step = 0;
    g_op = "null args";
    long long r[2];
    for (int s = 0; s < 2; s++) {
        g_side = s;
        API(s, tab_widget_add_tab, NULL, "x", NULL);
        API(s, tab_widget_set_active_tab, NULL, 0);
        r[s] = API(s, tab_widget_get_active_tab, NULL);
    }
    same_i(r[0], r[1], "null result");
    same_i(r[1], -1, "null get_active_tab");
    compare_logs();
}

int main(void) {
    null_args();
    for (int seed = 1; seed <= SEEDS; seed++) run_seed(seed);
    printf("tab_widget parity: %d seeds x %d ops, %lu checks, %lu mismatches\n", SEEDS, OPS,
           g_checks, g_mismatches);
    if (g_mismatches && !PARITY_REPORT_ONLY) return 1;
    return 0;
}
