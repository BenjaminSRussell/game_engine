/*
 * button_parity_test.c
 *
 * Runs the original button widget (src/engine/ui/widgets/button.c, built
 * with its five exports renamed to c_ref_*) and the Rust port
 * (rust/engine_ui_button) side by side. Everything the button calls is a
 * recording stub defined here and shared by both sides: the widget base and
 * UI event functions from widget.c (a copy of their behaviour for a widget
 * without a parent or handlers), the unified allocator and the unified
 * logger (which formats each message). Per seed, up to three buttons per
 * side go through random create, destroy (what widget_destroy does),
 * set_label (including the button's own label), set_on_click, set_colors,
 * set_text_colors, the three function-table entries (handle_event with
 * random mouse events, render, destroy), direct changes to the widget base
 * (enabled, visible, focusable, focused, state, size) and NULL arguments.
 * The click callbacks record their arguments and may re-enter the API
 * (set_label, clear the callback), move the event's mouse position (the
 * emitted CLICK event must carry the moved position) or return either bool.
 * Emitted events run through the widget's handle_event again, as
 * widget_emit_event does. After every operation the driver compares the
 * return value, the full recorded call stream (each stub call with its
 * arguments, floats by bits, pointers as allocation indices, each formatted
 * log line, each callback with its arguments) and every field of every live
 * button, floats by bits. Allocation failures are injected for the button,
 * for widget_init and for the CLICK event. Odd seeds fill fresh allocations
 * with 0xA5 instead of zeros.
 */

#include "include/core/logger.h"
#include "include/core/memory.h"
#include "ui/widgets/button.h"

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

_Static_assert(sizeof(Vec2) == 16 && _Alignof(Vec2) == 16, "Vec2 layout");
_Static_assert(sizeof(Vec4) == 16 && _Alignof(Vec4) == 16, "Vec4 layout");
_Static_assert(sizeof(Widget) == 352, "Widget layout");
_Static_assert(offsetof(Widget, children) == 32, "Widget layout");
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
_Static_assert(offsetof(Widget, handle_event) == 336, "Widget layout");
_Static_assert(sizeof(UIEvent) == 96, "UIEvent layout");
_Static_assert(offsetof(UIEvent, mouse.position) == 32, "UIEvent layout");
_Static_assert(offsetof(UIEvent, mouse.button) == 64, "UIEvent layout");
_Static_assert(offsetof(UIEvent, handled) == 80, "UIEvent layout");
_Static_assert(sizeof(Button) == 512, "Button layout");
_Static_assert(offsetof(Button, label) == 352, "Button layout");
_Static_assert(offsetof(Button, on_click) == 360, "Button layout");
_Static_assert(offsetof(Button, on_click_user_data) == 368, "Button layout");
_Static_assert(offsetof(Button, normal_color) == 384, "Button layout");
_Static_assert(offsetof(Button, disabled_color) == 432, "Button layout");
_Static_assert(offsetof(Button, normal_text_color) == 448, "Button layout");
_Static_assert(offsetof(Button, disabled_text_color) == 496, "Button layout");

Button *c_ref_button_create(const char *name, const char *label);
void c_ref_button_set_label(Button *button, const char *label);
void c_ref_button_set_on_click(Button *button, UIEventCallback callback, void *user_data);
void c_ref_button_set_colors(Button *button, Vec4 normal, Vec4 hover, Vec4 pressed,
                             Vec4 disabled);
void c_ref_button_set_text_colors(Button *button, Vec4 normal, Vec4 hover, Vec4 pressed,
                                  Vec4 disabled);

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
static int g_fail_alloc_in[2]; /* fail the n-th next unified_memory_alloc (1 = next) */
static int g_fail_init_in[2];  /* fail the n-th next widget_init */
static uint32_t g_next_id[2];

static Button *g_btn[2][SLOTS];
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
    R_ALLOC = 1, R_FREE, R_LOG, R_W_INIT, R_W_SET_STATE, R_W_INV_REDRAW, R_W_REQ_FOCUS,
    R_W_CONTAINS, R_EV_CREATE, R_EMIT, R_EMIT_RESULT, R_EV_DESTROY, R_CALLBACK
};

typedef struct {
    int fn;
    long long a[6];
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
static void inv_redraw(Widget *w) {
    w->needs_redraw = true;
    w->dirty = true;
    for (uint32_t i = 0; i < w->child_count; i++) inv_redraw(w->children[i]);
}

bool widget_init(Widget *w, const char *name) {
    Rec *r = rec(R_W_INIT);
    if (r) {
        r->a[0] = tok(w);
        snprintf(r->s, sizeof r->s, "%s", name ? name : "(null)");
    }
    if (!w) return false;
    if (g_fail_init_in[g_side] > 0 && --g_fail_init_in[g_side] == 0) {
        if (r) r->a[1] = -1;
        return false;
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
    return true;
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

void widget_invalidate_redraw(Widget *w) {
    Rec *r = rec(R_W_INV_REDRAW);
    if (r) r->a[0] = tok(w);
    if (w) inv_redraw(w);
}

/* widget_request_focus for a widget without a parent: the root is the widget
 * itself, so no other widget loses focus; then widget_set_focused(w, true). */
bool widget_request_focus(Widget *w) {
    Rec *r = rec(R_W_REQ_FOCUS);
    if (r) r->a[0] = tok(w);
    if (!w || !w->visible || !w->enabled || !w->focusable) return false;
    if (!w->focused) {
        w->focused = true;
        w->state = WIDGET_STATE_FOCUSED;
        w->dirty = true; /* widget.c also emits a focus event; no handlers here */
    }
    return true;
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

UIEvent *ui_event_create_mouse(UIEventType type, Vec2 position, UIMouseButton button) {
    Rec *r = rec(R_EV_CREATE);
    if (r) {
        r->a[0] = type;
        r->a[1] = fbits(position.x);
        r->a[2] = fbits(position.y);
        r->a[3] = button;
    }
    UIEvent *e = unified_memory_alloc(sizeof(UIEvent), MEMORY_STRATEGY_TRACKED,
                                      MEMORY_FLAG_TRACK, __FILE__, __LINE__, __func__);
    if (!e) return NULL;
    memset(e, 0, sizeof(UIEvent));
    e->type = type;
    e->timestamp = 1234;
    e->mouse.position = position;
    e->mouse.button = button;
    if (r) r->a[4] = tok(e);
    return e;
}

/* widget_emit_event: stamps the time and runs the widget's own handler (the
 * buttons here have no handlers or children to propagate to). */
bool widget_emit_event(Widget *w, UIEvent *e) {
    Rec *r = rec(R_EMIT);
    if (r) {
        r->a[0] = tok(w);
        r->a[1] = tok(e);
        r->a[2] = e ? (long long)e->type : -1;
        r->a[3] = e ? fbits(e->mouse.position.x) : 0;
        r->a[4] = e ? fbits(e->mouse.position.y) : 0;
        r->a[5] = e ? (long long)e->mouse.button : -1;
    }
    if (!w || !e) return false;
    e->timestamp = 5678;
    bool handled = w->handle_event ? w->handle_event(w, e) : false;
    Rec *r2 = rec(R_EMIT_RESULT);
    if (r2) {
        r2->a[0] = handled;
        r2->a[1] = e->handled;
    }
    return handled;
}

void ui_event_destroy(UIEvent *e) {
    Rec *r = rec(R_EV_DESTROY);
    if (r) r->a[0] = tok(e);
    if (e) unified_memory_free(e, __FILE__, __LINE__, __func__);
}

/* ---- click callbacks ---- */
static int g_cb_mode; /* 0 plain, 1 re-enter set_label, 2 clear the callback, 3 move the event */
static bool g_cb_result;

static Button *button_of(Widget *w) { return (Button *)w; }

static bool on_click_a(Widget *w, UIEvent *e, void *ud) {
    Rec *r = rec(R_CALLBACK);
    if (r) {
        r->a[0] = 1;
        r->a[1] = tok(w);
        r->a[2] = tok(e);
        r->a[3] = e ? (long long)e->type : -1;
        r->a[4] = (long long)(uintptr_t)ud;
        r->a[5] = w ? (long long)w->state : -1;
    }
    if (g_cb_mode == 1) {
        API(g_side, button_set_label, button_of(w), "clicked");
    } else if (g_cb_mode == 2) {
        API(g_side, button_set_on_click, button_of(w), NULL, NULL);
    } else if (g_cb_mode == 3 && e) {
        e->mouse.position = (Vec2){.x = -7.5f, .y = 42.0f};
    }
    return g_cb_result;
}

static bool on_click_b(Widget *w, UIEvent *e, void *ud) {
    Rec *r = rec(R_CALLBACK);
    if (r) {
        r->a[0] = 2;
        r->a[1] = tok(w);
        r->a[2] = tok(e);
        r->a[3] = e ? (long long)e->type : -1;
        r->a[4] = (long long)(uintptr_t)ud;
        r->a[5] = w ? (long long)w->state : -1;
    }
    return !g_cb_result;
}

static UIEventCallback pick_cb(uint32_t k) {
    return k == 0 ? NULL : k == 1 ? on_click_a : on_click_b;
}
static long long cb_id(UIEventCallback f) {
    return f == NULL ? 0 : f == on_click_a ? 1 : f == on_click_b ? 2 : 99;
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
static long long tok_side(int side, const void *p) {
    int s = g_side;
    g_side = side;
    long long t = tok(p);
    g_side = s;
    return t;
}

static void compare_button(int slot) {
    Button *c = g_btn[0][slot], *r = g_btn[1][slot];
    same_i(c != NULL, r != NULL, "slot live");
    if (!c || !r) return;
    const Widget *a = &c->widget, *b = &r->widget;
    same_i(a->id, b->id, "id");
    same_s(a->name, b->name, "name");
    same_i(a->text != NULL, b->text != NULL, "text");
    same_i(a->parent != NULL, b->parent != NULL, "parent");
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
    same_i((long long)(uintptr_t)a->user_data, (long long)(uintptr_t)b->user_data, "base user_data");
    same_i(a->dirty, b->dirty, "dirty");
    same_i(a->needs_layout, b->needs_layout, "needs_layout");
    same_i(a->needs_redraw, b->needs_redraw, "needs_redraw");
    same_i(a->z_index, b->z_index, "z_index");
    same_i(a->destroy != NULL, b->destroy != NULL, "destroy fn");
    same_i(a->render != NULL, b->render != NULL, "render fn");
    same_i(a->layout != NULL, b->layout != NULL, "layout fn");
    same_i(a->measure != NULL, b->measure != NULL, "measure fn");
    same_i(a->handle_event != NULL, b->handle_event != NULL, "handle_event fn");
    same_s(c->label, r->label, "label");
    same_i(cb_id(c->on_click), cb_id(r->on_click), "on_click");
    same_i((long long)(uintptr_t)c->on_click_user_data, (long long)(uintptr_t)r->on_click_user_data,
           "on_click_user_data");
    same_v4(c->normal_color, r->normal_color, "normal_color");
    same_v4(c->hover_color, r->hover_color, "hover_color");
    same_v4(c->pressed_color, r->pressed_color, "pressed_color");
    same_v4(c->disabled_color, r->disabled_color, "disabled_color");
    same_v4(c->normal_text_color, r->normal_text_color, "normal_text_color");
    same_v4(c->hover_text_color, r->hover_text_color, "hover_text_color");
    same_v4(c->pressed_text_color, r->pressed_text_color, "pressed_text_color");
    same_v4(c->disabled_text_color, r->disabled_text_color, "disabled_text_color");
}

static void compare_all(void) {
    compare_logs();
    for (int s = 0; s < SLOTS; s++) compare_button(s);
    same_i(g_live[0], g_live[1], "live allocations");
}

/* What widget_destroy does for a button without children, handlers, text or
 * tooltip: the destroy entry, then the name and the button itself. */
static void destroy_button(Button *b) {
    if (!b) return;
    Widget *w = &b->widget;
    if (w->destroy) w->destroy(w);
    if (w->children) unified_memory_free(w->children, __FILE__, __LINE__, __func__);
    free(w->name);
    unified_memory_free(b, __FILE__, __LINE__, __func__);
}

/* ---- random inputs ---- */
static const char *rand_text(char *buf, size_t cap) {
    switch (below(9)) {
    case 0: return NULL;
    case 1: return "";
    case 2: return "OK";
    case 3: return "Cancel";
    case 4: return "caf\xc3\xa9 \xe2\x9c\x93";
    case 5: {
        size_t n = 1 + below((uint32_t)cap - 1);
        for (size_t i = 0; i < n; i++) buf[i] = (char)('a' + below(26));
        buf[n] = 0;
        return buf;
    }
    case 6: return "%s %d %n"; /* format characters are only ever arguments */
    default: {
        snprintf(buf, cap, "btn%u", below(1000));
        return buf;
    }
    }
}

static Vec2 rand_v2(void) { return (Vec2){.x = rand_float(), .y = rand_float()}; }
static Vec4 rand_v4(void) {
    return (Vec4){.x = rand_float(), .y = rand_float(), .z = rand_float(), .w = rand_float()};
}

static UIEvent rand_event(Button *any) {
    UIEvent e;
    memset(&e, 0, sizeof e);
    uint32_t t = below(10);
    static const UIEventType types[] = {UI_EVENT_MOUSE_ENTER, UI_EVENT_MOUSE_LEAVE,
                                        UI_EVENT_MOUSE_DOWN,  UI_EVENT_MOUSE_UP,
                                        UI_EVENT_MOUSE_DOWN,  UI_EVENT_MOUSE_UP,
                                        UI_EVENT_MOUSE_UP,    UI_EVENT_MOUSE_CLICK};
    e.type = t < 8 ? types[t] : (UIEventType)below(30);
    e.timestamp = next_u32();
    e.modifiers = (UIModifiers)below(64);
    e.mouse.button = below(4) ? UI_MOUSE_BUTTON_LEFT : (UIMouseButton)below(7);
    Vec2 sz = any ? any->widget.size : (Vec2){.x = 50, .y = 20};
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
    e.handled = below(4) == 0;
    return e;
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
        g_fail_alloc_in[s] = g_fail_init_in[s] = 0;
        for (int k = 0; k < SLOTS; k++) g_btn[s][k] = NULL;
    }

    for (g_step = 0; g_step < OPS; g_step++) {
        int slot = (int)below(SLOTS);
        uint32_t op = below(16);
        char tbuf[2][80];
        g_cb_mode = (int)below(4);
        g_cb_result = below(2);
        /* Any random inputs are drawn once and used on both sides. */
        if (op == 0 && g_btn[0][slot] == NULL) {
            g_op = "create";
            const char *name = rand_text(tbuf[0], sizeof tbuf[0]);
            const char *label = rand_text(tbuf[1], sizeof tbuf[1]);
            int fail = below(10) == 0 ? 1 + (int)below(2) : 0;
            for (int s = 0; s < 2; s++) {
                g_side = s;
                g_fail_alloc_in[s] = fail == 1 ? 1 : 0;
                g_fail_init_in[s] = fail == 2 ? 1 : 0;
                g_btn[s][slot] = API(s, button_create, name, label);
                g_fail_alloc_in[s] = g_fail_init_in[s] = 0;
            }
            same_i(tok_side(0, g_btn[0][slot]), tok_side(1, g_btn[1][slot]), "create result");
        } else if (op == 0 || op == 1) {
            g_op = "destroy";
            for (int s = 0; s < 2; s++) {
                g_side = s;
                destroy_button(g_btn[s][slot]);
                g_btn[s][slot] = NULL;
            }
        } else if (op == 2) {
            g_op = "set_label";
            const char *label = rand_text(tbuf[0], sizeof tbuf[0]);
            /* The button's own label: safe in the port only (C frees it before
             * copying), so C gets an equal string in a separate buffer. */
            int own = below(6) == 0 && g_btn[0][slot] && g_btn[1][slot];
            int null_b = below(10) == 0;
            for (int s = 0; s < 2; s++) {
                g_side = s;
                const char *arg = label;
                if (own && s == 0) {
                    arg = NULL;
                    if (g_btn[0][slot]->label) {
                        snprintf(tbuf[1], sizeof tbuf[1], "%s", g_btn[0][slot]->label);
                        arg = tbuf[1];
                    }
                } else if (own) {
                    arg = g_btn[1][slot]->label;
                }
                API(s, button_set_label, null_b ? NULL : g_btn[s][slot], arg);
            }
        } else if (op == 3 || op == 4) {
            g_op = "set_on_click";
            UIEventCallback f = pick_cb(below(3));
            void *ud = (void *)(uintptr_t)below(1000);
            for (int s = 0; s < 2; s++) {
                g_side = s;
                API(s, button_set_on_click, g_btn[s][slot], f, ud);
            }
        } else if (op == 5) {
            g_op = "set_colors";
            Vec4 a = rand_v4(), b = rand_v4(), c = rand_v4(), d = rand_v4();
            for (int s = 0; s < 2; s++) {
                g_side = s;
                API(s, button_set_colors, g_btn[s][slot], a, b, c, d);
            }
        } else if (op == 6) {
            g_op = "set_text_colors";
            Vec4 a = rand_v4(), b = rand_v4(), c = rand_v4(), d = rand_v4();
            for (int s = 0; s < 2; s++) {
                g_side = s;
                API(s, button_set_text_colors, g_btn[s][slot], a, b, c, d);
            }
        } else if (op >= 7 && op <= 11) {
            g_op = "handle_event";
            if (!g_btn[0][slot] || !g_btn[1][slot]) continue;
            UIEvent e = rand_event(g_btn[0][slot]);
            int fail = below(8) == 0; /* the CLICK event's allocation */
            bool res[2];
            for (int s = 0; s < 2; s++) {
                g_side = s;
                g_event[s] = e;
                g_fail_alloc_in[s] = fail ? 1 : 0;
                Widget *w = &g_btn[s][slot]->widget;
                res[s] = w->handle_event(w, &g_event[s]);
                g_fail_alloc_in[s] = 0;
            }
            same_i(res[0], res[1], "handle_event result");
            same_i(memcmp(&g_event[0], &g_event[1], sizeof(UIEvent)), 0, "event bytes");
        } else if (op == 12) {
            g_op = "render";
            if (!g_btn[0][slot] || !g_btn[1][slot]) continue;
            for (int s = 0; s < 2; s++) {
                g_side = s;
                Widget *w = &g_btn[s][slot]->widget;
                w->render(w);
            }
        } else if (op == 13) {
            g_op = "destroy_fn";
            if (!g_btn[0][slot] || !g_btn[1][slot]) continue;
            for (int s = 0; s < 2; s++) {
                g_side = s;
                Widget *w = &g_btn[s][slot]->widget;
                w->destroy(w);
            }
        } else {
            g_op = "poke base";
            if (!g_btn[0][slot] || !g_btn[1][slot]) continue;
            uint32_t what = below(7);
            uint32_t v = next_u32();
            Vec2 vec = below(3) ? (Vec2){.x = (float)below(100), .y = (float)below(40)} : rand_v2();
            for (int s = 0; s < 2; s++) {
                g_side = s;
                Widget *w = &g_btn[s][slot]->widget;
                switch (what) {
                case 0: w->enabled = (v & 7) != 0; break;
                case 1: w->visible = (v & 7) != 0; break;
                case 2: w->focusable = v & 1; break;
                case 3: w->focused = v & 1; break;
                case 4:
                case 5: w->state = (WidgetState)(v % 8); break;
                default: w->size = vec; break;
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
            destroy_button(g_btn[s][k]);
            g_btn[s][k] = NULL;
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
    for (int s = 0; s < 2; s++) {
        g_side = s;
        API(s, button_set_label, NULL, "x");
        API(s, button_set_on_click, NULL, on_click_a, NULL);
        API(s, button_set_colors, NULL, v, v, v, v);
        API(s, button_set_text_colors, NULL, v, v, v, v);
    }
    compare_logs();
}

int main(void) {
    null_args();
    for (int seed = 1; seed <= SEEDS; seed++) run_seed(seed);
    printf("button parity: %d seeds x %d ops, %lu checks, %lu mismatches\n", SEEDS, OPS, g_checks,
           g_mismatches);
    if (g_mismatches && !PARITY_REPORT_ONLY) return 1;
    return 0;
}
