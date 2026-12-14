/*
 * context_menu_parity_test.c
 *
 * Runs the original context menu widget (src/engine/ui/widgets/context_menu.c,
 * built with its nine exports renamed to c_ref_*) and the Rust port
 * (rust/engine_ui_context_menu) side by side. Everything the menu calls is a
 * recording stub defined here and shared by both sides: the widget base
 * functions from widget.c and the button functions from ui_button.c (copies
 * of their behaviour), the unified allocator and the unified logger (which
 * formats each message). Per seed, up to three menus per side go through
 * random create, destroy, add_item, add_separator, set_callback, show, hide,
 * is_visible, item clicks (the button's on_click as installed by add_item,
 * with selection callbacks that record, re-show the menu or clear the
 * callback), the four function-table entries (layout, measure, render,
 * destroy), direct changes to the menu and its children (width, item height,
 * colours, child sizes and size limits, visibility, focus) and NULL
 * arguments. After every operation the driver compares the return value, the
 * full recorded call stream (each stub call with its arguments, floats by
 * bits, pointers as allocation indices, each formatted log line, each
 * selection callback with its arguments) and every field of every live menu
 * and of each of its children, floats by bits. Allocation failures are
 * injected for both allocations in create and for ui_button_create in
 * add_item. (The item-data allocation in add_item and widget_create in
 * add_separator are not failed: C writes through NULL there; the Rust unit
 * tests cover the port's handling.) Odd seeds fill fresh allocations with 0xA5
 * instead of zeros; those seeds set the selection callback straight after
 * create, because C leaves it uninitialised (the port sets it to NULL).
 *
 * The menu never frees its child widgets (a C quirk the port keeps), so the
 * driver frees them itself after each destroy, identically on both sides.
 */

#include "include/core/logger.h"
#include "include/core/memory.h"
#include "ui/widgets/context_menu.h"
#include "ui/widgets/ui_button.h"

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
#define MAX_CHILDREN 12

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
_Static_assert(offsetof(Widget, needs_layout) == 297, "Widget layout");
_Static_assert(offsetof(Widget, z_index) == 300, "Widget layout");
_Static_assert(offsetof(Widget, destroy) == 304, "Widget layout");
_Static_assert(offsetof(Widget, handle_event) == 336, "Widget layout");
_Static_assert(sizeof(UIEvent) == 96, "UIEvent layout");
_Static_assert(offsetof(UIEvent, handled) == 80, "UIEvent layout");
_Static_assert(sizeof(UIButton) == 512, "UIButton layout");
_Static_assert(offsetof(UIButton, text) == 352, "UIButton layout");
_Static_assert(offsetof(UIButton, show_icon) == 376, "UIButton layout");
_Static_assert(offsetof(UIButton, normal_color) == 384, "UIButton layout");
_Static_assert(offsetof(UIButton, text_color) == 448, "UIButton layout");
_Static_assert(offsetof(UIButton, on_click) == 472, "UIButton layout");
_Static_assert(offsetof(UIButton, user_data) == 496, "UIButton layout");
_Static_assert(sizeof(UIContextMenu) == 448, "UIContextMenu layout");
_Static_assert(offsetof(UIContextMenu, active) == 352, "UIContextMenu layout");
_Static_assert(offsetof(UIContextMenu, on_select) == 360, "UIContextMenu layout");
_Static_assert(offsetof(UIContextMenu, user_data) == 368, "UIContextMenu layout");
_Static_assert(offsetof(UIContextMenu, item_height) == 376, "UIContextMenu layout");
_Static_assert(offsetof(UIContextMenu, width) == 380, "UIContextMenu layout");
_Static_assert(offsetof(UIContextMenu, bg_color) == 384, "UIContextMenu layout");
_Static_assert(offsetof(UIContextMenu, text_color) == 400, "UIContextMenu layout");
_Static_assert(offsetof(UIContextMenu, hover_color) == 416, "UIContextMenu layout");
_Static_assert(offsetof(UIContextMenu, border_color) == 432, "UIContextMenu layout");

UIContextMenu *c_ref_ui_context_menu_create(const char *name);
void c_ref_ui_context_menu_destroy(UIContextMenu *menu);
void c_ref_ui_context_menu_add_item(UIContextMenu *menu, int id, const char *label);
void c_ref_ui_context_menu_add_separator(UIContextMenu *menu);
void c_ref_ui_context_menu_set_callback(UIContextMenu *menu, ContextMenuCallback callback,
                                        void *user_data);
void c_ref_ui_context_menu_show(UIContextMenu *menu, Vec2 position);
void c_ref_ui_context_menu_hide(UIContextMenu *menu);
bool c_ref_ui_context_menu_is_visible(const UIContextMenu *menu);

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
static int g_fail_alloc_in[2];   /* fail the n-th next unified_memory_alloc (1 = next) */
static int g_fail_widget_in[2];  /* fail the n-th next widget_create */
static int g_fail_button_in[2];  /* fail the n-th next ui_button_create */
static uint32_t g_next_id[2];

static UIContextMenu *g_menu[2][SLOTS];

/* Buttons made by the ui_button_create stub, so the driver knows which
 * children are buttons. */
#define BUTTON_CAP 4096
static UIButton *g_buttons[2][BUTTON_CAP];
static int g_button_count[2];

static int is_button(int side, const Widget *w) {
    for (int i = 0; i < g_button_count[side]; i++)
        if ((const Widget *)g_buttons[side][i] == w) return 1;
    return 0;
}
static void forget_button(int side, const Widget *w) {
    for (int i = 0; i < g_button_count[side]; i++)
        if ((const Widget *)g_buttons[side][i] == w) g_buttons[side][i] = NULL;
}

/* Pointer token: 0 NULL, 1000+i a live allocation, 1 other. */
static long long tok(const void *p) {
    if (!p) return 0;
    for (int i = g_alloc_count[g_side] - 1; i >= 0; i--)
        if (g_allocs[g_side][i] == p) return 1000 + i;
    return 1;
}
static long long tok_side(int side, const void *p) {
    int s = g_side;
    g_side = side;
    long long t = tok(p);
    g_side = s;
    return t;
}

/* ---- call recording ---- */
enum {
    R_ALLOC = 1, R_FREE, R_LOG, R_W_CREATE, R_W_ADD_CHILD, R_W_SET_POS, R_W_SET_SIZE,
    R_W_SET_VISIBLE, R_W_IS_VISIBLE, R_B_CREATE, R_B_STYLE, R_B_TEXT_COLOR, R_B_ON_CLICK,
    R_CALLBACK
};

typedef struct {
    int fn;
    long long a[6];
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
    /* MinGW has no posix_memalign; malloc is 16-aligned on every target here. */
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

static void *track_alloc(size_t size) {
    return unified_memory_alloc(size, MEMORY_STRATEGY_TRACKED, MEMORY_FLAG_TRACK, __FILE__,
                                __LINE__, __func__);
}
static void track_free(void *p) { unified_memory_free(p, __FILE__, __LINE__, __func__); }

/* ---- widget.c stubs (same behaviour as widget.c for these functions) ---- */
static void inv_layout(Widget *w) {
    w->needs_layout = true;
    w->dirty = true;
    for (uint32_t i = 0; i < w->child_count; i++) inv_layout(w->children[i]);
}

static void init_widget(Widget *w, const char *name) {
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

Widget *widget_create(const char *name) {
    Rec *r = rec(R_W_CREATE);
    if (r) snprintf(r->s, sizeof r->s, "%s", name ? name : "(null)");
    if (g_fail_widget_in[g_side] > 0 && --g_fail_widget_in[g_side] == 0) {
        if (r) r->a[0] = -1;
        return NULL;
    }
    Widget *w = track_alloc(sizeof(Widget));
    if (!w) return NULL;
    init_widget(w, name);
    if (r) r->a[0] = tok(w);
    return w;
}

void widget_add_child(Widget *parent, Widget *child) {
    Rec *r = rec(R_W_ADD_CHILD);
    if (r) {
        r->a[0] = tok(parent);
        r->a[1] = tok(child);
        r->a[2] = parent ? (long long)parent->child_count : -1;
    }
    if (!parent || !child) return;
    if (parent->child_count >= parent->child_capacity) {
        uint32_t cap = parent->child_capacity == 0 ? 8 : parent->child_capacity * 2;
        Widget **n = track_alloc(cap * sizeof(Widget *)); /* memory_realloc */
        if (!n) return;
        if (parent->children) {
            memcpy(n, parent->children, parent->child_count * sizeof(Widget *));
            track_free(parent->children);
        }
        parent->children = n;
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

void widget_set_visible(Widget *w, bool visible) {
    Rec *r = rec(R_W_SET_VISIBLE);
    if (r) {
        r->a[0] = tok(w);
        r->a[1] = visible;
    }
    if (!w) return;
    if (w->visible != visible) {
        w->visible = visible;
        if (!visible && w->focused) { /* widget_release_focus */
            w->focused = false;
            w->state = WIDGET_STATE_NORMAL;
        }
        w->dirty = true;
        inv_layout(w);
    }
}

bool widget_is_visible(const Widget *w) {
    Rec *r = rec(R_W_IS_VISIBLE);
    if (r) r->a[0] = tok(w);
    return w ? w->visible : false;
}

/* ---- ui_button.c stubs ---- */
UIButton *ui_button_create(const char *name, const char *text) {
    Rec *r = rec(R_B_CREATE);
    if (r) snprintf(r->s, sizeof r->s, "%s|%s", name ? name : "(null)", text ? text : "(null)");
    if (g_fail_button_in[g_side] > 0 && --g_fail_button_in[g_side] == 0) {
        if (r) r->a[0] = -1;
        return NULL;
    }
    UIButton *b = track_alloc(sizeof(UIButton));
    if (!b) return NULL;
    memset(b, 0, sizeof *b);
    init_widget(&b->base, name ? name : "Button");
    b->style = BUTTON_STYLE_DEFAULT;
    b->size = BUTTON_SIZE_MEDIUM;
    b->corner_radius = 4.0f;
    b->text_color = (Vec4){.x = 1, .y = 1, .z = 1, .w = 1};
    b->text = strdup(text ? text : "");
    b->text_length = (uint32_t)strlen(b->text);
    if (g_button_count[g_side] < BUTTON_CAP) g_buttons[g_side][g_button_count[g_side]++] = b;
    if (r) r->a[0] = tok(b);
    return b;
}

void ui_button_set_style(UIButton *b, ButtonStyle style) {
    Rec *r = rec(R_B_STYLE);
    if (r) {
        r->a[0] = tok(b);
        r->a[1] = style;
    }
    if (b) b->style = style;
}

void ui_button_set_text_color(UIButton *b, Vec4 color) {
    Rec *r = rec(R_B_TEXT_COLOR);
    if (r) {
        r->a[0] = tok(b);
        for (int k = 0; k < 4; k++) r->a[1 + k] = fbits(color.e[k]);
    }
    if (b) b->text_color = color;
}

void ui_button_set_on_click(UIButton *b, void (*callback)(UIButton *, void *), void *user_data) {
    Rec *r = rec(R_B_ON_CLICK);
    if (r) {
        r->a[0] = tok(b);
        r->a[1] = callback != NULL;
        r->a[2] = tok(user_data);
    }
    if (!b) return;
    b->on_click = callback;
    b->user_data = user_data;
}

/* ---- selection callbacks ---- */
static int g_cb_mode; /* 0 plain, 1 re-show the menu, 2 clear the callback */

static void on_select_a(UIContextMenu *menu, int id, void *ud) {
    Rec *r = rec(R_CALLBACK);
    if (r) {
        r->a[0] = 1;
        r->a[1] = tok(menu);
        r->a[2] = id;
        r->a[3] = (long long)(uintptr_t)ud;
        r->a[4] = menu ? menu->active : -1;
        r->a[5] = menu ? menu->base.visible : -1;
    }
    if (g_cb_mode == 1) {
        API(g_side, ui_context_menu_show, menu, (Vec2){.x = 1.5f, .y = 2.5f});
    } else if (g_cb_mode == 2) {
        API(g_side, ui_context_menu_set_callback, menu, NULL, NULL);
    }
}

static void on_select_b(UIContextMenu *menu, int id, void *ud) {
    Rec *r = rec(R_CALLBACK);
    if (r) {
        r->a[0] = 2;
        r->a[1] = tok(menu);
        r->a[2] = id;
        r->a[3] = (long long)(uintptr_t)ud;
    }
}

static ContextMenuCallback pick_cb(uint32_t k) {
    return k == 0 ? NULL : k == 1 ? on_select_a : on_select_b;
}
static long long cb_id(ContextMenuCallback f) {
    return f == NULL ? 0 : f == on_select_a ? 1 : f == on_select_b ? 2 : 99;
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
        for (int k = 0; k < 6; k++) {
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

static void compare_widget(const Widget *a, const Widget *b) {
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
    same_v4(a->border_color, b->border_color, "base border_color");
    same_v4(a->text_color, b->text_color, "base text_color");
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
    same_edges(a->margin, b->margin, "margin");
    same_edges(a->padding, b->padding, "padding");
    same_edges(a->border, b->border, "border");
    same_i(a->event_handlers != NULL, b->event_handlers != NULL, "event_handlers");
    same_i(a->handler_count, b->handler_count, "handler_count");
    same_i(a->focus_navigation, b->focus_navigation, "focus_navigation");
    same_i(a->focus_prev != NULL, b->focus_prev != NULL, "focus_prev");
    same_i(a->focus_next != NULL, b->focus_next != NULL, "focus_next");
    same_i(a->tooltip_text != NULL, b->tooltip_text != NULL, "tooltip_text");
    same_i(tok_side(0, a->user_data), tok_side(1, b->user_data), "base user_data");
    same_i(a->dirty, b->dirty, "dirty");
    same_i(a->needs_layout, b->needs_layout, "needs_layout");
    same_i(a->needs_redraw, b->needs_redraw, "needs_redraw");
    same_i(a->z_index, b->z_index, "z_index");
    same_i(a->destroy != NULL, b->destroy != NULL, "destroy fn");
    same_i(a->render != NULL, b->render != NULL, "render fn");
    same_i(a->layout != NULL, b->layout != NULL, "layout fn");
    same_i(a->measure != NULL, b->measure != NULL, "measure fn");
    same_i(a->handle_event != NULL, b->handle_event != NULL, "handle_event fn");
}

static void compare_menu(int slot) {
    UIContextMenu *c = g_menu[0][slot], *r = g_menu[1][slot];
    same_i(c != NULL, r != NULL, "slot live");
    if (!c || !r) return;
    compare_widget(&c->base, &r->base);
    same_i(c->active, r->active, "active");
    same_i(cb_id(c->on_select), cb_id(r->on_select), "on_select");
    same_i((long long)(uintptr_t)c->user_data, (long long)(uintptr_t)r->user_data, "user_data");
    same_f(c->item_height, r->item_height, "item_height");
    same_f(c->width, r->width, "width");
    same_v4(c->bg_color, r->bg_color, "bg_color");
    same_v4(c->text_color, r->text_color, "text_color");
    same_v4(c->hover_color, r->hover_color, "hover_color"); /* same fill on both sides */
    same_v4(c->border_color, r->border_color, "border_color");
    if (c->base.child_count != r->base.child_count) return;
    for (uint32_t i = 0; i < c->base.child_count; i++) {
        const Widget *a = c->base.children[i], *b = r->base.children[i];
        compare_widget(a, b);
        int ba = is_button(0, a), bb = is_button(1, b);
        same_i(ba, bb, "child is button");
        if (!ba || !bb) continue;
        const UIButton *x = (const UIButton *)a, *y = (const UIButton *)b;
        same_s(x->text, y->text, "button text");
        same_i(x->style, y->style, "button style");
        same_v4(x->text_color, y->text_color, "button text_color");
        same_i(x->on_click != NULL, y->on_click != NULL, "button on_click");
        same_i(x->user_data != NULL, y->user_data != NULL, "button user_data set");
        /* Once the destroy hook has freed the item data (and cleared the base
         * copy), the button's own user_data dangles, and its address may have
         * been reused differently on each side; compare it only before. */
        if (a->user_data && b->user_data) {
            same_i(tok_side(0, x->user_data), tok_side(1, y->user_data), "button user_data");
            const long long *dx = x->user_data, *dy = y->user_data;
            same_i(tok_side(0, (const void *)(uintptr_t)dx[0]),
                   tok_side(1, (const void *)(uintptr_t)dy[0]), "item data menu");
            same_i((int)dx[1], (int)dy[1], "item data id");
        }
    }
}

static void compare_all(void) {
    compare_logs();
    for (int s = 0; s < SLOTS; s++) compare_menu(s);
    same_i(g_live[0], g_live[1], "live allocations");
}

/* ---- freeing the children the menu leaves behind ---- */
typedef struct {
    Widget *w[64];
    int n;
} Kids;

static Kids snapshot_kids(UIContextMenu *m) {
    Kids k = {.n = 0};
    if (!m) return k;
    for (uint32_t i = 0; i < m->base.child_count && k.n < 64; i++) k.w[k.n++] = m->base.children[i];
    return k;
}

static void free_kids(int side, Kids *k) {
    for (int i = 0; i < k->n; i++) {
        Widget *w = k->w[i];
        if (is_button(side, w)) {
            free(((UIButton *)w)->text);
            forget_button(side, w);
        }
        free(w->name);
        track_free(w);
    }
    k->n = 0;
}

/* ---- random inputs ---- */
static const char *rand_text(char *buf, size_t cap) {
    switch (below(9)) {
    case 0: return NULL;
    case 1: return "";
    case 2: return "Cut";
    case 3: return "Paste Special";
    case 4: return "caf\xc3\xa9 \xe2\x9c\x93";
    case 5: {
        size_t n = 1 + below((uint32_t)cap - 1);
        for (size_t i = 0; i < n; i++) buf[i] = (char)('a' + below(26));
        buf[n] = 0;
        return buf;
    }
    case 6: return "%s %d %n"; /* format characters are only ever arguments */
    default: {
        snprintf(buf, cap, "menu%u", below(1000));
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
        g_button_count[s] = 0;
        g_fail_alloc_in[s] = g_fail_widget_in[s] = g_fail_button_in[s] = 0;
        for (int k = 0; k < SLOTS; k++) g_menu[s][k] = NULL;
    }

    for (g_step = 0; g_step < OPS; g_step++) {
        int slot = (int)below(SLOTS);
        uint32_t op = below(20);
        char tbuf[80];
        g_cb_mode = (int)below(3);
        UIContextMenu *m0 = g_menu[0][slot];
        /* Any random inputs are drawn once and used on both sides. */
        if (op == 0 && m0 == NULL) {
            g_op = "create";
            const char *name = rand_text(tbuf, sizeof tbuf);
            int fail = below(10) == 0 ? 1 + (int)below(2) : 0;
            uint32_t cbk = below(3);
            void *ud = (void *)(uintptr_t)below(5);
            for (int s = 0; s < 2; s++) {
                g_side = s;
                g_fail_alloc_in[s] = fail == 1 ? 1 : 0;
                g_fail_widget_in[s] = fail == 2 ? 1 : 0;
                UIContextMenu *m = API(s, ui_context_menu_create, name);
                g_fail_alloc_in[s] = g_fail_widget_in[s] = 0;
                if (m && g_fill_pattern) API(s, ui_context_menu_set_callback, m, pick_cb(cbk), ud);
                g_menu[s][slot] = m;
            }
            same_i(tok_side(0, g_menu[0][slot]), tok_side(1, g_menu[1][slot]), "create result");
        } else if (op == 0 || op == 1) {
            g_op = "destroy";
            int null_arg = below(8) == 0;
            for (int s = 0; s < 2; s++) {
                g_side = s;
                Kids k = snapshot_kids(null_arg ? NULL : g_menu[s][slot]);
                API(s, ui_context_menu_destroy, null_arg ? NULL : g_menu[s][slot]);
                if (!null_arg) g_menu[s][slot] = NULL;
                free_kids(s, &k);
            }
        } else if (op == 2 || op == 3 || op == 4) {
            g_op = "add_item";
            if (m0 && m0->base.child_count >= MAX_CHILDREN) continue;
            int id = (int)next_u32();
            if (below(3)) id = (int)below(20) - 5;
            const char *label = rand_text(tbuf, sizeof tbuf);
            int fail = below(12) == 0;
            for (int s = 0; s < 2; s++) {
                g_side = s;
                g_fail_button_in[s] = fail;
                API(s, ui_context_menu_add_item, g_menu[s][slot], id, label);
                g_fail_button_in[s] = 0;
            }
        } else if (op == 5) {
            g_op = "add_separator";
            if (m0 && m0->base.child_count >= MAX_CHILDREN) continue;
            for (int s = 0; s < 2; s++) {
                g_side = s;
                API(s, ui_context_menu_add_separator, g_menu[s][slot]);
            }
        } else if (op == 6) {
            g_op = "set_callback";
            ContextMenuCallback f = pick_cb(below(3));
            void *ud = (void *)(uintptr_t)below(1000);
            for (int s = 0; s < 2; s++) {
                g_side = s;
                API(s, ui_context_menu_set_callback, g_menu[s][slot], f, ud);
            }
        } else if (op == 7 || op == 8) {
            g_op = "show";
            Vec2 p = rand_v2();
            for (int s = 0; s < 2; s++) {
                g_side = s;
                API(s, ui_context_menu_show, g_menu[s][slot], p);
            }
        } else if (op == 9) {
            g_op = "hide";
            for (int s = 0; s < 2; s++) {
                g_side = s;
                API(s, ui_context_menu_hide, g_menu[s][slot]);
            }
        } else if (op == 10) {
            g_op = "is_visible";
            bool res[2];
            for (int s = 0; s < 2; s++) {
                g_side = s;
                res[s] = API(s, ui_context_menu_is_visible, g_menu[s][slot]);
            }
            same_i(res[0], res[1], "is_visible");
        } else if (op == 11 || op == 12) {
            g_op = "click";
            if (!m0 || !g_menu[1][slot] || m0->base.child_count == 0) continue;
            uint32_t i = below(m0->base.child_count);
            int null_data = below(10) == 0;
            for (int s = 0; s < 2; s++) {
                g_side = s;
                Widget *w = g_menu[s][slot]->base.children[i];
                if (!is_button(s, w)) continue;
                UIButton *b = (UIButton *)w;
                /* After the destroy hook freed the item data, the button's own
                 * user_data dangles (a C quirk); the base copy is NULL then. */
                if (!b->on_click || !b->base.user_data) continue;
                b->on_click(b, null_data ? NULL : b->user_data);
            }
        } else if (op == 13) {
            g_op = "layout";
            if (!m0 || !g_menu[1][slot]) continue;
            int null_w = below(8) == 0;
            float aw = rand_float(), ah = rand_float();
            for (int s = 0; s < 2; s++) {
                g_side = s;
                Widget *w = &g_menu[s][slot]->base;
                w->layout(null_w ? NULL : w, aw, ah);
            }
        } else if (op == 14) {
            g_op = "measure";
            if (!m0 || !g_menu[1][slot]) continue;
            int null_w = below(8) == 0;
            float aw = rand_float(), ah = rand_float();
            Size res[2];
            for (int s = 0; s < 2; s++) {
                g_side = s;
                Widget *w = &g_menu[s][slot]->base;
                res[s] = w->measure(null_w ? NULL : w, aw, ah);
            }
            same_v2(res[0], res[1], "measure");
        } else if (op == 15) {
            g_op = "render";
            if (!m0 || !g_menu[1][slot]) continue;
            int null_w = below(8) == 0;
            for (int s = 0; s < 2; s++) {
                g_side = s;
                Widget *w = &g_menu[s][slot]->base;
                w->render(null_w ? NULL : w);
            }
        } else if (op == 16) {
            g_op = "destroy_fn";
            if (!m0 || !g_menu[1][slot] || below(3)) continue;
            int null_w = below(4) == 0;
            for (int s = 0; s < 2; s++) {
                g_side = s;
                Widget *w = &g_menu[s][slot]->base;
                w->destroy(null_w ? NULL : w);
            }
        } else {
            g_op = "poke";
            if (!m0 || !g_menu[1][slot]) continue;
            uint32_t what = below(12);
            uint32_t v = next_u32();
            float f = rand_float();
            Vec2 vec = rand_v2();
            Vec4 col = rand_v4();
            uint32_t ci = m0->base.child_count ? below(m0->base.child_count) : 0;
            for (int s = 0; s < 2; s++) {
                g_side = s;
                UIContextMenu *m = g_menu[s][slot];
                Widget *kid = m->base.child_count ? m->base.children[ci] : NULL;
                switch (what) {
                case 0: m->width = f; break;
                case 1: m->item_height = f; break;
                case 2: m->text_color = col; break;
                case 3: m->border_color = col; break;
                case 4: m->base.visible = v & 1; break;
                case 5: m->base.focused = v & 1; m->base.focusable = (v >> 1) & 1; break;
                case 6: m->base.min_size = vec; break;
                case 7: m->base.max_size = vec; break;
                case 8: if (kid) kid->size = vec; break;
                case 9: if (kid) kid->min_size = vec; break;
                case 10: if (kid) kid->max_size = vec; break;
                default: m->base.position = vec; break;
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
            Kids kids = snapshot_kids(g_menu[s][k]);
            API(s, ui_context_menu_destroy, g_menu[s][k]);
            g_menu[s][k] = NULL;
            free_kids(s, &kids);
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
        API(s, ui_context_menu_destroy, NULL);
        API(s, ui_context_menu_add_item, NULL, 3, "x");
        API(s, ui_context_menu_add_separator, NULL);
        API(s, ui_context_menu_set_callback, NULL, on_select_a, NULL);
        API(s, ui_context_menu_show, NULL, (Vec2){.x = 1, .y = 2});
        API(s, ui_context_menu_hide, NULL);
        r[s] = API(s, ui_context_menu_is_visible, NULL);
    }
    same_i(r[0], r[1], "null result");
    compare_logs();
}

int main(void) {
    null_args();
    for (int seed = 1; seed <= SEEDS; seed++) run_seed(seed);
    printf("context_menu parity: %d seeds x %d ops, %lu checks, %lu mismatches\n", SEEDS, OPS,
           g_checks, g_mismatches);
    if (g_mismatches && !PARITY_REPORT_ONLY) return 1;
    return 0;
}
