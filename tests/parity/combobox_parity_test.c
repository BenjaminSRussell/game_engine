/*
 * combobox_parity_test.c
 *
 * Runs the original combo box widget (src/engine/ui/widgets/combobox.c, built
 * with its ten exports renamed to c_ref_*) and the Rust port
 * (rust/engine_ui_combobox) side by side. Everything the widget calls is a
 * recording stub defined here and shared by both sides: the widget base
 * functions from widget.c (a copy of their behaviour: create, destroy with
 * children and handlers, the child list, the setters, handler registration)
 * and the unified allocator. Per seed, up to three combo boxes per side go
 * through random create, widget_destroy, add_item, remove_item, clear_items,
 * select_index, get_selected_index, get_selected_text, set_on_select,
 * set_max_height and toggle, clicks dispatched to the combo box, its arrow
 * and its dropdown rows (and non-click events), direct calls of the destroy
 * hook, changes to the list container's size limits, and NULL arguments. The
 * selection callback can re-enter (add, remove, clear, toggle, unset).
 * After every operation the driver compares the return value, the full
 * recorded call stream (each stub call with its arguments, floats by bits,
 * pointers as allocation indices, strings by value, each selection callback
 * with its arguments) and every field of every live combo box's data and
 * widget tree, floats by bits. Allocation failures are injected in create and
 * in the item array growth. Odd seeds fill fresh allocations with 0xA5
 * instead of zeros.
 */

#include "include/core/memory.h"
#include "ui/widgets/combobox.h"

#include <float.h>
#include <math.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifndef PARITY_REPORT_ONLY
#define PARITY_REPORT_ONLY 0
#endif

#define SEEDS 300
#define OPS 250
#define SLOTS 3

_Static_assert(sizeof(Vec2) == 16 && _Alignof(Vec2) == 16, "Vec2 layout");
_Static_assert(sizeof(Vec4) == 16 && _Alignof(Vec4) == 16, "Vec4 layout");
_Static_assert(sizeof(Widget) == 352, "Widget layout");
_Static_assert(offsetof(Widget, parent) == 24, "Widget layout");
_Static_assert(offsetof(Widget, children) == 32, "Widget layout");
_Static_assert(offsetof(Widget, child_count) == 40, "Widget layout");
_Static_assert(offsetof(Widget, position) == 48, "Widget layout");
_Static_assert(offsetof(Widget, size) == 64, "Widget layout");
_Static_assert(offsetof(Widget, background_color) == 128, "Widget layout");
_Static_assert(offsetof(Widget, text_color) == 160, "Widget layout");
_Static_assert(offsetof(Widget, border_width) == 176, "Widget layout");
_Static_assert(offsetof(Widget, state) == 188, "Widget layout");
_Static_assert(offsetof(Widget, visible) == 192, "Widget layout");
_Static_assert(offsetof(Widget, hoverable) == 195, "Widget layout");
_Static_assert(offsetof(Widget, margin) == 200, "Widget layout");
_Static_assert(offsetof(Widget, event_handlers) == 248, "Widget layout");
_Static_assert(offsetof(Widget, user_data) == 288, "Widget layout");
_Static_assert(offsetof(Widget, dirty) == 296, "Widget layout");
_Static_assert(offsetof(Widget, z_index) == 300, "Widget layout");
_Static_assert(offsetof(Widget, destroy) == 304, "Widget layout");
_Static_assert(offsetof(Widget, handle_event) == 336, "Widget layout");
_Static_assert(sizeof(UIEvent) == 96, "UIEvent layout");
_Static_assert(offsetof(UIEvent, mouse.position) == 32, "UIEvent layout");
_Static_assert(offsetof(UIEvent, handled) == 80, "UIEvent layout");
_Static_assert(offsetof(UIEvent, stop_propagation) == 82, "UIEvent layout");
_Static_assert(sizeof(UIEventHandler) == 40, "UIEventHandler layout");
_Static_assert(offsetof(UIEventHandler, callback) == 8, "UIEventHandler layout");
_Static_assert(offsetof(UIEventHandler, user_data) == 16, "UIEventHandler layout");
_Static_assert(offsetof(UIEventHandler, active) == 24, "UIEventHandler layout");
_Static_assert(offsetof(UIEventHandler, next) == 32, "UIEventHandler layout");
_Static_assert(sizeof(ComboBoxData) == 72, "ComboBoxData layout");
_Static_assert(offsetof(ComboBoxData, item_count) == 8, "ComboBoxData layout");
_Static_assert(offsetof(ComboBoxData, item_capacity) == 12, "ComboBoxData layout");
_Static_assert(offsetof(ComboBoxData, selected_index) == 16, "ComboBoxData layout");
_Static_assert(offsetof(ComboBoxData, is_open) == 20, "ComboBoxData layout");
_Static_assert(offsetof(ComboBoxData, max_dropdown_height) == 24, "ComboBoxData layout");
_Static_assert(offsetof(ComboBoxData, label_widget) == 32, "ComboBoxData layout");
_Static_assert(offsetof(ComboBoxData, button_widget) == 40, "ComboBoxData layout");
_Static_assert(offsetof(ComboBoxData, list_container) == 48, "ComboBoxData layout");
_Static_assert(offsetof(ComboBoxData, on_select) == 56, "ComboBoxData layout");
_Static_assert(offsetof(ComboBoxData, callback_user_data) == 64, "ComboBoxData layout");

Widget *c_ref_combobox_create(const char *name);
void c_ref_combobox_add_item(Widget *combobox, const char *text);
void c_ref_combobox_remove_item(Widget *combobox, int index);
void c_ref_combobox_clear_items(Widget *combobox);
void c_ref_combobox_select_index(Widget *combobox, int index);
int c_ref_combobox_get_selected_index(const Widget *combobox);
const char *c_ref_combobox_get_selected_text(const Widget *combobox);
void c_ref_combobox_set_on_select(Widget *combobox, ComboBoxSelectCallback callback,
                                  void *user_data);
void c_ref_combobox_set_max_height(Widget *combobox, float height);
void c_ref_combobox_toggle(Widget *combobox);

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
static void same_f(float c, float r, const char *what) { same_i(fbits(c), fbits(r), what); }
static void same_v2(Vec2 c, Vec2 r, const char *what) {
    same_f(c.x, r.x, what);
    same_f(c.y, r.y, what);
}
static void same_v4(Vec4 c, Vec4 r, const char *what) {
    for (int k = 0; k < 4; k++) same_f(c.e[k], r.e[k], what);
}

/* ---- per-side state shared by the stubs ---- */
static int g_side; /* 0 = C reference, 1 = Rust */
/* Coverage counters (C side only), printed at the end. */
static unsigned long g_cov_creates, g_cov_rows_built, g_cov_row_clicks, g_cov_callbacks,
    g_cov_grow, g_cov_grow_fail, g_cov_create_fail;
static int g_fill_pattern;
static int g_live[2];
static int g_fail_alloc_in[2]; /* fail the n-th next alloc/realloc (1 = next) */
static uint32_t g_next_id[2];

static Widget *g_combo[2][SLOTS];
static UIEvent g_event[2];

/* Pointer tokens: every allocation gets the next index; a pointer -> index
 * hash per side (open addressing; a freed block keeps its key with index -2
 * until the address is handed out again). */
#define HBITS 17
#define HSIZE (1u << HBITS)
static const void *g_hkey[2][HSIZE];
static long long g_hval[2][HSIZE];
static long long g_alloc_count[2];

static uint32_t hslot(int side, const void *p) {
    uint64_t h = (uint64_t)(uintptr_t)p * 0x9E3779B97F4A7C15ull;
    uint32_t i = (uint32_t)(h >> (64 - HBITS));
    while (g_hkey[side][i] && g_hkey[side][i] != p) i = (i + 1) & (HSIZE - 1);
    return i;
}
static void h_set(int side, const void *p, long long v) {
    uint32_t i = hslot(side, p);
    g_hkey[side][i] = p;
    g_hval[side][i] = v;
}
static long long tok_side(int side, const void *p) {
    if (!p) return 0;
    if (p == &g_event[side]) return 2;
    uint32_t i = hslot(side, p);
    if (g_hkey[side][i] == p) return g_hval[side][i] >= 0 ? 1000 + g_hval[side][i] : -2;
    return 1;
}
static long long tok(const void *p) { return tok_side(g_side, p); }

/* ---- call recording ---- */
enum {
    R_ALLOC = 1, R_REALLOC, R_FREE, R_W_CREATE, R_W_DESTROY, R_W_ADD_CHILD, R_W_REMOVE_CHILD,
    R_W_SET_POS, R_W_SET_SIZE, R_W_SET_TEXT, R_W_SET_VISIBLE, R_W_ADD_HANDLER, R_CALLBACK
};

typedef struct {
    int fn;
    long long a[5];
    char s[48];
} Rec;

#define LOG_CAP 8192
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

/* ---- allocator stubs ---- */
static void *raw_alloc(size_t size) {
    /* malloc is 16-byte aligned on every target this runs on (glibc
     * aarch64/x86_64, MinGW x64), which Widget's Vec2 members need. */
    void *p = malloc(size ? size : 1);
    if (!p) abort();
    return p;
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
    void *p = raw_alloc(size);
    memset(p, g_fill_pattern ? 0xA5 : 0, size);
    h_set(g_side, p, g_alloc_count[g_side]++);
    g_live[g_side]++;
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
    if (g_side == 0 && new_size > 64) g_cov_grow++; /* item or child arrays past 8 entries */
    if (g_fail_alloc_in[g_side] > 0 && --g_fail_alloc_in[g_side] == 0) {
        if (r) r->a[3] = -1;
        if (g_side == 0) g_cov_grow_fail++;
        return NULL;
    }
    long long idx;
    if (ptr) {
        uint32_t i = hslot(g_side, ptr);
        idx = g_hval[g_side][i];
        g_hval[g_side][i] = -2;
    } else {
        idx = g_alloc_count[g_side]++;
        g_live[g_side]++;
    }
    void *p = realloc(ptr, new_size ? new_size : 1);
    if (!p) abort();
    h_set(g_side, p, idx); /* the block keeps its token across a move */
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
    uint32_t i = hslot(g_side, ptr);
    if (g_hkey[g_side][i] == ptr && g_hval[g_side][i] >= 0) {
        g_hval[g_side][i] = -2;
        g_live[g_side]--;
    }
    free(ptr);
}

/* ---- widget.c stubs (same behaviour as widget.c for these functions) ---- */
static void inv_layout(Widget *w) {
    w->needs_layout = true;
    w->dirty = true;
    for (uint32_t i = 0; i < w->child_count; i++) inv_layout(w->children[i]);
}

Widget *widget_create(const char *name) {
    Rec *r = rec(R_W_CREATE);
    if (r) snprintf(r->s, sizeof r->s, "%s", name ? name : "(null)");
    if (g_side == 0 && name && strncmp(name, "item_", 5) == 0) g_cov_rows_built++;
    Widget *w = unified_memory_alloc(sizeof(Widget), MEMORY_STRATEGY_TRACKED, MEMORY_FLAG_TRACK,
                                     __FILE__, __LINE__, __func__);
    if (!w) {
        if (r) r->a[0] = -1;
        return NULL;
    }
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

void widget_destroy(Widget *w) {
    Rec *r = rec(R_W_DESTROY);
    if (r) r->a[0] = tok(w);
    if (!w) return;
    if (w->destroy) w->destroy(w);
    for (uint32_t i = 0; i < w->child_count; i++) widget_destroy(w->children[i]);
    UIEventHandler *h = w->event_handlers;
    while (h) {
        UIEventHandler *next = h->next;
        unified_memory_free(h, __FILE__, __LINE__, __func__);
        h = next;
    }
    w->event_handlers = NULL;
    if (w->children) unified_memory_free(w->children, __FILE__, __LINE__, __func__);
    free(w->name);
    free(w->text);
    free(w->tooltip_text);
    unified_memory_free(w, __FILE__, __LINE__, __func__);
}

void widget_remove_child(Widget *parent, Widget *child) {
    Rec *r = rec(R_W_REMOVE_CHILD);
    if (r) {
        r->a[0] = tok(parent);
        r->a[1] = tok(child);
    }
    if (!parent || !child) return;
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
    if (child->parent) widget_remove_child(child->parent, child);
    if (parent->child_count >= parent->child_capacity) {
        uint32_t cap = parent->child_capacity == 0 ? 8 : parent->child_capacity * 2;
        Widget **n = unified_memory_realloc(parent->children, cap * sizeof(Widget *),
                                            MEMORY_FLAG_TRACK, __FILE__, __LINE__, __func__);
        if (!n) return;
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
        w->position.x = p.x; /* x and y only: the upper lanes are unspecified */
        w->position.y = p.y;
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
    float x = fmaxf(w->min_size.x, fminf(w->max_size.x, size.x));
    float y = fmaxf(w->min_size.y, fminf(w->max_size.y, size.y));
    if (w->size.x != x || w->size.y != y) {
        w->size.x = x;
        w->size.y = y;
        w->dirty = true;
        inv_layout(w);
    }
}

void widget_set_text(Widget *w, const char *text) {
    Rec *r = rec(R_W_SET_TEXT);
    if (r) {
        r->a[0] = tok(w);
        r->a[1] = text != NULL;
        snprintf(r->s, sizeof r->s, "%s", text ? text : "");
    }
    if (!w) return;
    free(w->text);
    w->text = text ? strdup(text) : NULL;
    w->dirty = true;
    w->needs_redraw = true;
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
        if (!visible && w->focused) {
            w->focused = false; /* widget.c releases focus; no focus manager here */
            w->state = WIDGET_STATE_NORMAL;
        }
        w->dirty = true;
        inv_layout(w);
    }
}

void widget_add_event_handler(Widget *w, UIEventType type, UIEventCallback cb, void *ud) {
    Rec *r = rec(R_W_ADD_HANDLER);
    if (r) {
        r->a[0] = tok(w);
        r->a[1] = type;
        r->a[2] = cb != NULL;
        r->a[3] = (long long)(intptr_t)ud;
    }
    if (!w || !cb) return;
    UIEventHandler *h = unified_memory_alloc(sizeof(UIEventHandler), MEMORY_STRATEGY_TRACKED,
                                             MEMORY_FLAG_TRACK, __FILE__, __LINE__, __func__);
    if (!h) return;
    h->event_type = type;
    h->callback = cb;
    h->user_data = ud;
    h->active = true;
    h->next = NULL;
    UIEventHandler **link = &w->event_handlers;
    while (*link) link = &(*link)->next;
    *link = h;
    w->handler_count++;
}

/* ---- selection callbacks ---- */
static int g_reenter_depth;
static int g_cb_mode; /* 0 plain, 1 add, 2 remove 0, 3 clear, 4 toggle, 5 unset */

static void on_select_a(Widget *combo, int index, const char *text, void *ud) {
    if (g_side == 0) g_cov_callbacks++;
    Rec *r = rec(R_CALLBACK);
    if (r) {
        r->a[0] = 1;
        r->a[1] = tok(combo);
        r->a[2] = index;
        r->a[3] = (long long)(uintptr_t)ud;
        r->a[4] = API(g_side, combobox_get_selected_index, combo);
        snprintf(r->s, sizeof r->s, "%s", text ? text : "(null)");
    }
    if (g_reenter_depth) return;
    g_reenter_depth++;
    switch (g_cb_mode) {
    case 1: API(g_side, combobox_add_item, combo, "from callback"); break;
    case 2: API(g_side, combobox_remove_item, combo, 0); break;
    case 3: API(g_side, combobox_clear_items, combo); break;
    case 4: API(g_side, combobox_toggle, combo); break;
    case 5: API(g_side, combobox_set_on_select, combo, NULL, NULL); break;
    default: break;
    }
    g_reenter_depth--;
}

static void on_select_b(Widget *combo, int index, const char *text, void *ud) {
    if (g_side == 0) g_cov_callbacks++;
    Rec *r = rec(R_CALLBACK);
    if (r) {
        r->a[0] = 2;
        r->a[1] = tok(combo);
        r->a[2] = index;
        r->a[3] = (long long)(uintptr_t)ud;
        snprintf(r->s, sizeof r->s, "%s", text ? text : "(null)");
    }
}

static ComboBoxSelectCallback pick_cb(uint32_t k) {
    return k == 0 ? NULL : k == 1 ? on_select_a : on_select_b;
}
static long long cb_id(ComboBoxSelectCallback f) {
    return f == NULL ? 0 : f == on_select_a ? 1 : f == on_select_b ? 2 : 99;
}

/* ---- comparing the two sides ---- */
static void compare_logs(void) {
    same_i(g_nlog[0], g_nlog[1], "call count");
    same_i(g_nlog[0] > LOG_CAP, 0, "call log overflow");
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

static void compare_widget(const Widget *a, const Widget *b, int depth) {
    same_i(a != NULL, b != NULL, "widget live");
    if (!a || !b) return;
    same_i(tok_side(0, a), tok_side(1, b), "widget token");
    same_i(a->id, b->id, "id");
    same_s(a->name, b->name, "name");
    same_s(a->text, b->text, "text");
    same_i(tok_side(0, a->parent), tok_side(1, b->parent), "parent");
    same_i(tok_side(0, a->children), tok_side(1, b->children), "children");
    same_i(a->child_count, b->child_count, "child_count");
    same_i(a->child_capacity, b->child_capacity, "child_capacity");
    same_v2(a->position, b->position, "position");
    same_v2(a->size, b->size, "size");
    same_v2(a->min_size, b->min_size, "min_size");
    same_v2(a->max_size, b->max_size, "max_size");
    same_v4(a->background_color, b->background_color, "background_color");
    same_v4(a->border_color, b->border_color, "border_color");
    same_v4(a->text_color, b->text_color, "text_color");
    same_f(a->border_width, b->border_width, "border_width");
    same_f(a->opacity, b->opacity, "opacity");
    same_i(a->state, b->state, "state");
    same_i(a->visible, b->visible, "visible");
    same_i(a->enabled, b->enabled, "enabled");
    same_i(a->focused, b->focused, "focused");
    same_i(a->hoverable, b->hoverable, "hoverable");
    same_i(a->focusable, b->focusable, "focusable");
    same_i(a->handler_count, b->handler_count, "handler_count");
    const UIEventHandler *ha = a->event_handlers, *hb = b->event_handlers;
    while (ha || hb) {
        same_i(ha != NULL, hb != NULL, "handler live");
        if (!ha || !hb) break;
        same_i(ha->event_type, hb->event_type, "handler type");
        same_i(ha->callback != NULL, hb->callback != NULL, "handler callback");
        same_i((long long)(intptr_t)ha->user_data, (long long)(intptr_t)hb->user_data,
               "handler user_data");
        same_i(ha->active, hb->active, "handler active");
        ha = ha->next;
        hb = hb->next;
    }
    same_i(tok_side(0, a->user_data), tok_side(1, b->user_data), "user_data");
    same_i(a->dirty, b->dirty, "dirty");
    same_i(a->needs_layout, b->needs_layout, "needs_layout");
    same_i(a->needs_redraw, b->needs_redraw, "needs_redraw");
    same_i(a->z_index, b->z_index, "z_index");
    same_i(a->destroy != NULL, b->destroy != NULL, "destroy fn");
    same_i(a->render != NULL, b->render != NULL, "render fn");
    same_i(a->layout != NULL, b->layout != NULL, "layout fn");
    same_i(a->measure != NULL, b->measure != NULL, "measure fn");
    same_i(a->handle_event != NULL, b->handle_event != NULL, "handle_event fn");
    if (depth < 4 && a->child_count == b->child_count)
        for (uint32_t i = 0; i < a->child_count; i++)
            compare_widget(a->children[i], b->children[i], depth + 1);
}

static void compare_combo(int slot) {
    Widget *c = g_combo[0][slot], *r = g_combo[1][slot];
    same_i(c != NULL, r != NULL, "slot live");
    if (!c || !r) return;
    compare_widget(c, r, 0);
    const ComboBoxData *a = c->user_data, *b = r->user_data;
    same_i(a != NULL, b != NULL, "data live");
    if (!a || !b) return;
    same_i(tok_side(0, a->items), tok_side(1, b->items), "items");
    same_i(a->item_count, b->item_count, "item_count");
    same_i(a->item_capacity, b->item_capacity, "item_capacity");
    if (a->items && b->items && a->item_count == b->item_count)
        for (uint32_t i = 0; i < a->item_count; i++) same_s(a->items[i], b->items[i], "item");
    same_i(a->selected_index, b->selected_index, "selected_index");
    same_i(a->is_open, b->is_open, "is_open");
    same_f(a->max_dropdown_height, b->max_dropdown_height, "max_dropdown_height");
    same_i(tok_side(0, a->label_widget), tok_side(1, b->label_widget), "label_widget");
    same_i(tok_side(0, a->button_widget), tok_side(1, b->button_widget), "button_widget");
    same_i(tok_side(0, a->list_container), tok_side(1, b->list_container), "list_container");
    same_i(cb_id(a->on_select), cb_id(b->on_select), "on_select");
    same_i((long long)(uintptr_t)a->callback_user_data, (long long)(uintptr_t)b->callback_user_data,
           "callback_user_data");
}

static void compare_all(void) {
    compare_logs();
    for (int s = 0; s < SLOTS; s++) compare_combo(s);
    same_i(g_live[0], g_live[1], "live allocations");
}

/* ---- random inputs ---- */
static const char *rand_text(char *buf, size_t cap) {
    switch (below(9)) {
    case 0: return NULL;
    case 1: return "";
    case 2: return "Low";
    case 3: return "Ultra";
    case 4: return "caf\xc3\xa9 \xe2\x9c\x93";
    case 5: {
        size_t n = 1 + below((uint32_t)cap - 1);
        for (size_t i = 0; i < n; i++) buf[i] = (char)('a' + below(26));
        buf[n] = 0;
        return buf;
    }
    case 6: return "%s %d %n";
    default: {
        snprintf(buf, cap, "opt%u", below(1000));
        return buf;
    }
    }
}

static ComboBoxData *cdata(Widget *w) { return w ? (ComboBoxData *)w->user_data : NULL; }

/* Calls the widget's handlers in order with the side's event, stopping at the
 * first that returns true (the widget may be gone after that). */
static bool dispatch(Widget *w) {
    UIEventHandler *h = w->event_handlers;
    while (h) {
        UIEventHandler *next = h->next;
        if (h->callback(w, &g_event[g_side], h->user_data)) return true;
        h = next;
    }
    return false;
}

/* ---- the operations ---- */
static void run_seed(int seed) {
    g_seed = seed;
    g_rng = 0x9E3779B97F4A7C15ull ^ ((uint64_t)seed * 0x2545F4914F6CDD1Dull);
    if (!g_rng) g_rng = 1;
    g_fill_pattern = seed & 1;
    for (int s = 0; s < 2; s++) {
        memset(g_hkey[s], 0, sizeof g_hkey[s]);
        g_alloc_count[s] = 0;
        g_live[s] = 0;
        g_next_id[s] = 1;
        g_nlog[s] = 0;
        g_fail_alloc_in[s] = 0;
        for (int k = 0; k < SLOTS; k++) g_combo[s][k] = NULL;
    }

    for (g_step = 0; g_step < OPS; g_step++) {
        int slot = (int)below(SLOTS);
        uint32_t op = below(20);
        char tbuf[80];
        g_cb_mode = (int)below(8);
        if (g_cb_mode > 5) g_cb_mode = 0;
        ComboBoxData *cd = cdata(g_combo[0][slot]);
        /* Any random inputs are drawn once and used on both sides. */
        if (op == 0 && g_combo[0][slot] == NULL) {
            g_op = "create";
            const char *name = rand_text(tbuf, sizeof tbuf);
            /* Safe failure points: 1 the widget, 2 the data, 4 the label
             * widget, 8 and 9 the two click handlers. (3, the item array,
             * makes C write through NULL in add_item.) */
            static const int fails[] = {1, 2, 4, 8, 9};
            int fail = below(8) == 0 ? fails[below(5)] : 0;
            uint32_t cbk = below(3);
            void *ud = (void *)(uintptr_t)below(5);
            for (int s = 0; s < 2; s++) {
                g_side = s;
                g_fail_alloc_in[s] = fail;
                Widget *w = API(s, combobox_create, name);
                g_fail_alloc_in[s] = 0;
                if (w && cbk) API(s, combobox_set_on_select, w, pick_cb(cbk), ud);
                g_combo[s][slot] = w;
            }
            if (g_combo[0][slot]) g_cov_creates++;
            if (fail) g_cov_create_fail++;
            same_i(tok_side(0, g_combo[0][slot]), tok_side(1, g_combo[1][slot]), "create result");
        } else if (op == 0 || (op == 1 && below(3) == 0)) {
            g_op = "widget_destroy";
            for (int s = 0; s < 2; s++) {
                g_side = s;
                widget_destroy(g_combo[s][slot]);
                g_combo[s][slot] = NULL;
            }
        } else if (op <= 4) {
            g_op = "add_item";
            const char *text = rand_text(tbuf, sizeof tbuf);
            /* Fail the array growth when it is due (the next tracked call). */
            int fail = cd && cd->items && text && cd->item_count >= cd->item_capacity &&
                       below(3) == 0;
            for (int s = 0; s < 2; s++) {
                g_side = s;
                g_fail_alloc_in[s] = fail;
                API(s, combobox_add_item, g_combo[s][slot], text);
                g_fail_alloc_in[s] = 0;
            }
        } else if (op == 5) {
            g_op = "remove_item";
            int n = cd ? (int)cd->item_count : 3;
            int idx = (int)below((uint32_t)n + 4) - 2;
            for (int s = 0; s < 2; s++) {
                g_side = s;
                API(s, combobox_remove_item, g_combo[s][slot], idx);
            }
        } else if (op == 6 && below(3) == 0) {
            g_op = "clear_items";
            for (int s = 0; s < 2; s++) {
                g_side = s;
                API(s, combobox_clear_items, g_combo[s][slot]);
            }
        } else if (op == 6 || op == 7) {
            g_op = "select_index";
            int n = cd ? (int)cd->item_count : 3;
            int idx = below(10) == 0 ? (int)next_u32() : (int)below((uint32_t)n + 4) - 2;
            for (int s = 0; s < 2; s++) {
                g_side = s;
                API(s, combobox_select_index, g_combo[s][slot], idx);
            }
        } else if (op == 8) {
            g_op = "get_selected";
            int idx[2];
            const char *txt[2];
            long long in_items[2];
            for (int s = 0; s < 2; s++) {
                g_side = s;
                idx[s] = API(s, combobox_get_selected_index, g_combo[s][slot]);
                txt[s] = API(s, combobox_get_selected_text, g_combo[s][slot]);
                ComboBoxData *d = cdata(g_combo[s][slot]);
                in_items[s] = txt[s] && d && idx[s] >= 0 && d->items[idx[s]] == txt[s];
            }
            same_i(idx[0], idx[1], "get_selected_index");
            same_s(txt[0], txt[1], "get_selected_text");
            same_i(in_items[0], in_items[1], "selected text is the item");
        } else if (op == 9) {
            g_op = "set_on_select";
            ComboBoxSelectCallback f = pick_cb(below(3));
            void *ud = (void *)(uintptr_t)below(1000);
            for (int s = 0; s < 2; s++) {
                g_side = s;
                API(s, combobox_set_on_select, g_combo[s][slot], f, ud);
            }
        } else if (op == 10) {
            g_op = "set_max_height";
            float v = below(3) ? (float)below(12) * 25.0f - 25.0f : rand_float();
            for (int s = 0; s < 2; s++) {
                g_side = s;
                API(s, combobox_set_max_height, g_combo[s][slot], v);
            }
        } else if (op == 11 || op == 12) {
            g_op = "toggle";
            for (int s = 0; s < 2; s++) {
                g_side = s;
                API(s, combobox_toggle, g_combo[s][slot]);
            }
        } else if (op >= 13 && op <= 16) {
            g_op = "click";
            if (!g_combo[0][slot] || !g_combo[1][slot]) continue;
            /* Target: 0 the combo box, 1 the arrow, 2 a dropdown row. */
            uint32_t target = below(3);
            uint32_t row = next_u32();
            UIEvent e;
            memset(&e, 0, sizeof e);
            e.type = below(4) ? UI_EVENT_MOUSE_CLICK : (UIEventType)below(25);
            e.timestamp = next_u32();
            e.mouse.position = (Vec2){.x = (float)below(150), .y = (float)below(200)};
            bool res[2];
            for (int s = 0; s < 2; s++) {
                g_side = s;
                g_event[s] = e;
                Widget *w = g_combo[s][slot];
                ComboBoxData *d = cdata(w);
                if (target == 1) w = d ? d->button_widget : NULL;
                if (target == 2) {
                    Widget *list = d ? d->list_container : NULL;
                    w = list && list->child_count ? list->children[row % list->child_count] : NULL;
                }
                res[s] = w ? dispatch(w) : false;
                if (s == 0 && target == 2 && res[s]) g_cov_row_clicks++;
            }
            same_i(res[0], res[1], "click result");
            same_i(memcmp(&g_event[0], &g_event[1], sizeof(UIEvent)), 0, "event bytes");
        } else if (op == 17) {
            g_op = "destroy hook";
            if (!g_combo[0][slot] || !g_combo[1][slot] || below(4)) continue;
            for (int s = 0; s < 2; s++) {
                g_side = s;
                g_combo[s][slot]->destroy(g_combo[s][slot]);
            }
        } else if (op == 18) {
            g_op = "poke list";
            ComboBoxData *rd = cdata(g_combo[1][slot]);
            if (!cd || !cd->list_container || !rd || !rd->list_container) continue;
            uint32_t what = below(3);
            Vec2 v = (Vec2){.x = rand_float(), .y = rand_float()};
            for (int s = 0; s < 2; s++) {
                g_side = s;
                Widget *list = cdata(g_combo[s][slot])->list_container;
                if (what == 0) list->size = v;
                else if (what == 1) list->min_size = v;
                else list->max_size = v;
            }
        } else {
            g_op = "null args";
            int r[2];
            for (int s = 0; s < 2; s++) {
                g_side = s;
                API(s, combobox_add_item, NULL, "x");
                API(s, combobox_add_item, g_combo[s][slot], NULL);
                API(s, combobox_remove_item, NULL, 0);
                API(s, combobox_clear_items, NULL);
                API(s, combobox_select_index, NULL, 0);
                r[s] = API(s, combobox_get_selected_index, NULL);
                r[s] += API(s, combobox_get_selected_text, NULL) != NULL;
                API(s, combobox_set_on_select, NULL, on_select_a, NULL);
                API(s, combobox_set_max_height, NULL, 1.0f);
                API(s, combobox_toggle, NULL);
            }
            same_i(r[0], r[1], "null results");
        }
        compare_all();
    }

    /* Tear down: destroy everything, then nothing may be left allocated. */
    g_op = "teardown";
    for (int k = 0; k < SLOTS; k++)
        for (int s = 0; s < 2; s++) {
            g_side = s;
            widget_destroy(g_combo[s][k]);
            g_combo[s][k] = NULL;
        }
    compare_all();
    same_i(g_live[0], 0, "C leaks");
    same_i(g_live[1], 0, "Rust leaks");
}

int main(void) {
    for (int seed = 1; seed <= SEEDS; seed++) run_seed(seed);
    printf("coverage: %lu creates (%lu with an injected failure), %lu rows built, %lu row "
           "clicks, %lu select callbacks, %lu array growths (%lu failed)\n",
           g_cov_creates, g_cov_create_fail, g_cov_rows_built, g_cov_row_clicks, g_cov_callbacks,
           g_cov_grow, g_cov_grow_fail);
    printf("combobox parity: %d seeds x %d ops, %lu checks, %lu mismatches\n", SEEDS, OPS,
           g_checks, g_mismatches);
    if (g_mismatches && !PARITY_REPORT_ONLY) return 1;
    return 0;
}
