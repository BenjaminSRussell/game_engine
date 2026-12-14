/*
 * text_field_parity_test.c
 *
 * Runs the original text field widget (src/engine/ui/widgets/text_field.c,
 * built with its seven exports renamed to c_ref_*) and the Rust port
 * (rust/engine_ui_text_field) side by side. Everything the widget calls is a
 * recording stub defined here and shared by both sides: the widget base
 * functions from widget.c (a copy of their behaviour) and the unified
 * allocator. Per seed, up to three text fields per side go through random
 * create, widget_destroy, set_text, get_text, set_placeholder,
 * set_cursor_position, get_cursor_position, select_range, the installed
 * handle_event (mouse presses, every key the field handles plus others, and
 * typed characters covering all 256 byte values), render and destroy entries,
 * and direct changes to the widget base (focused, visible, enabled,
 * focusable, size). Texts include empty, UTF-8, format characters and long
 * strings that make the buffer grow, plus the field's own buffer (a suffix of
 * it) passed back to set_text and its own placeholder passed back to
 * set_placeholder (on the Rust side only; C gets an equal string in a
 * separate buffer, because C's strcpy / free-then-strdup is undefined
 * there). After every operation the driver compares the return value, the
 * full recorded call stream (each stub call with its arguments, floats by
 * bits, pointers as allocation indices) and every field of every live
 * widget, including the TextFieldData block and every byte of the text
 * buffer up to its capacity. Odd seeds fill fresh allocations with 0xA5
 * instead of zeros. Allocation failures are injected into create (the widget,
 * the data block, the text buffer); a failure while the buffer grows is not
 * injected, because C writes through the NULL buffer then (the port drops the
 * edit; its unit tests cover that). NULL widget and event arguments are not
 * driven for the same reason.
 */

#include "include/core/memory.h"
#include "ui/widgets/text_field.h"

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

#define SEEDS 400
#define OPS 300
#define SLOTS 3

/* The private TextFieldData from text_field.c (same layout in the port). */
typedef struct {
    char *text;
    uint32_t buffer_capacity;
    uint32_t length;
    uint32_t cursor_pos;
    uint32_t selection_start;
    uint32_t selection_end;
    char *placeholder;
} TFData;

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
_Static_assert(offsetof(UIEvent, keyboard.key_code) == 32, "UIEvent layout");
_Static_assert(offsetof(UIEvent, keyboard.character) == 41, "UIEvent layout");
_Static_assert(offsetof(UIEvent, handled) == 80, "UIEvent layout");
_Static_assert(sizeof(TFData) == 40, "TextFieldData layout");
_Static_assert(offsetof(TFData, buffer_capacity) == 8, "TextFieldData layout");
_Static_assert(offsetof(TFData, selection_end) == 24, "TextFieldData layout");
_Static_assert(offsetof(TFData, placeholder) == 32, "TextFieldData layout");

Widget *c_ref_text_field_create(const char *name, const char *initial_text);
void c_ref_text_field_set_text(Widget *widget, const char *text);
const char *c_ref_text_field_get_text(const Widget *widget);
void c_ref_text_field_set_placeholder(Widget *widget, const char *placeholder);
void c_ref_text_field_set_cursor_position(Widget *widget, uint32_t position);
uint32_t c_ref_text_field_get_cursor_position(const Widget *widget);
void c_ref_text_field_select_range(Widget *widget, uint32_t start, uint32_t end);

#define API(side, fn, ...) ((side) == 0 ? c_ref_##fn(__VA_ARGS__) : fn(__VA_ARGS__))
#define API_V(side, fn, ...)                                                                       \
    do {                                                                                           \
        if ((side) == 0)                                                                           \
            c_ref_##fn(__VA_ARGS__);                                                               \
        else                                                                                       \
            fn(__VA_ARGS__);                                                                       \
    } while (0)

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
    switch (below(8)) {
    case 0: return 0.0f;
    case 1: return -0.0f;
    case 2: return below(2) ? INFINITY : -INFINITY;
    case 3: return NAN;
    case 4: return -(float)below(100);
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
            fprintf(stderr, "MISMATCH seed %d step %d op %s: %s: C \"%.80s\", Rust \"%.80s\"\n",
                    g_seed, g_step, g_op, what, c ? c : "(null)", r ? r : "(null)");
    }
}

/* ---- per-side state shared by the stubs ---- */
static int g_side; /* 0 = C reference, 1 = Rust */
static int g_fill_pattern;

#define ALLOC_CAP 8192
static void *g_allocs[2][ALLOC_CAP];
static int g_alloc_count[2];
static int g_live[2];
/* Pointers the widget got from libc strdup (placeholders), registered after
 * each operation so their release through FREE gets a stable token. */
#define FOREIGN_CAP 2048
static void *g_foreign[2][FOREIGN_CAP];
static int g_foreign_count[2];
static int g_foreign_live[2];
static int g_fail_alloc_in[2];  /* fail the n-th next unified_memory_alloc (1 = next) */
static int g_fail_widget_in[2]; /* fail the n-th next widget_create */
static uint32_t g_next_id[2];

static Widget *g_w[2][SLOTS];
static UIEvent g_event[2];

/* Pointer token: 0 NULL, 1000+i a live allocation, 100000+i a registered
 * strdup copy, 2 the side's event, 1 other. */
static long long tok(const void *p) {
    if (!p) return 0;
    for (int i = g_alloc_count[g_side] - 1; i >= 0; i--)
        if (g_allocs[g_side][i] == p) return 1000 + i;
    for (int i = g_foreign_count[g_side] - 1; i >= 0; i--)
        if (g_foreign[g_side][i] == p) return 100000 + i;
    if (p == &g_event[g_side]) return 2;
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
    R_ALLOC = 1, R_FREE, R_W_CREATE, R_W_DESTROY, R_W_SET_SIZE, R_W_SET_BG, R_W_SET_BORDER,
    R_W_SET_BORDER_WIDTH, R_W_SET_PADDING, R_W_CONTAINS, R_W_REQUEST_FOCUS
};

typedef struct {
    int fn;
    long long a[5];
    char s[100];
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

/* ---- allocator stubs ---- */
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
    void *p = malloc(size ? size : 1);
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
    for (int i = 0; i < g_foreign_count[g_side]; i++)
        if (g_foreign[g_side][i] == ptr) {
            g_foreign[g_side][i] = NULL;
            g_foreign_live[g_side]--;
            break;
        }
    free(ptr); /* every pointer here is from malloc or strdup */
}

static void register_foreign(void *p) {
    if (!p || tok(p) != 1) return;
    if (g_foreign_count[g_side] < FOREIGN_CAP) {
        g_foreign[g_side][g_foreign_count[g_side]++] = p;
        g_foreign_live[g_side]++;
    }
}

/* ---- widget.c stubs (same behaviour as widget.c for these functions) ---- */
static void inv_layout(Widget *w) {
    w->needs_layout = true;
    w->dirty = true;
}
static void inv_redraw(Widget *w) {
    w->needs_redraw = true;
    w->dirty = true;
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

void widget_destroy(Widget *w) {
    Rec *r = rec(R_W_DESTROY);
    if (r) r->a[0] = tok(w);
    if (!w) return;
    if (w->destroy) w->destroy(w);
    free(w->name);
    unified_memory_free(w, __FILE__, __LINE__, __func__);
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

static void rec_v4(int fn, Widget *w, Vec4 c) {
    Rec *r = rec(fn);
    if (!r) return;
    r->a[0] = tok(w);
    for (int k = 0; k < 4; k++) r->a[1 + k] = fbits(c.e[k]);
}
void widget_set_background_color(Widget *w, Vec4 c) {
    rec_v4(R_W_SET_BG, w, c);
    if (!w) return;
    w->background_color = c;
    inv_redraw(w);
}
void widget_set_border_color(Widget *w, Vec4 c) {
    rec_v4(R_W_SET_BORDER, w, c);
    if (!w) return;
    w->border_color = c;
    inv_redraw(w);
}
void widget_set_border_width(Widget *w, float width) {
    Rec *r = rec(R_W_SET_BORDER_WIDTH);
    if (r) {
        r->a[0] = tok(w);
        r->a[1] = fbits(width);
    }
    if (!w) return;
    w->border_width = width;
    inv_redraw(w);
}
void widget_set_padding(Widget *w, BoxEdges p) {
    Rec *r = rec(R_W_SET_PADDING);
    if (r) {
        r->a[0] = tok(w);
        r->a[1] = fbits(p.top);
        r->a[2] = fbits(p.right);
        r->a[3] = fbits(p.bottom);
        r->a[4] = fbits(p.left);
    }
    if (!w) return;
    w->padding = p;
    inv_layout(w);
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
bool widget_request_focus(Widget *w) {
    Rec *r = rec(R_W_REQUEST_FOCUS);
    if (r) r->a[0] = tok(w);
    if (!w || !w->visible || !w->enabled || !w->focusable) return false;
    /* No parents here, so no other widget holds focus. widget_set_focused: */
    if (!w->focused) {
        w->focused = true;
        w->state = WIDGET_STATE_FOCUSED;
        w->dirty = true; /* widget.c also emits a focus event; no handlers here */
    }
    return true;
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
static void same_edges(BoxEdges c, BoxEdges r, const char *what) {
    same_f(c.top, r.top, what);
    same_f(c.right, r.right, what);
    same_f(c.bottom, r.bottom, what);
    same_f(c.left, r.left, what);
}

static void compare_data(const TFData *c, const TFData *r) {
    same_i(tok_side(0, c->text), tok_side(1, r->text), "text buffer");
    same_i(c->buffer_capacity, r->buffer_capacity, "buffer_capacity");
    same_i(c->length, r->length, "length");
    same_i(c->cursor_pos, r->cursor_pos, "cursor_pos");
    same_i(c->selection_start, r->selection_start, "selection_start");
    same_i(c->selection_end, r->selection_end, "selection_end");
    same_i(tok_side(0, c->placeholder), tok_side(1, r->placeholder), "placeholder pointer");
    same_s(c->placeholder, r->placeholder, "placeholder");
    if (c->text && r->text && c->buffer_capacity == r->buffer_capacity) {
        same_s(c->text, r->text, "text");
        /* Every byte up to the capacity, the stale bytes past the NUL too. */
        uint32_t first = c->buffer_capacity;
        for (uint32_t i = 0; i < c->buffer_capacity; i++)
            if (c->text[i] != r->text[i]) {
                first = i;
                break;
            }
        same_i(first, c->buffer_capacity, "first differing buffer byte");
    }
}

static void compare_widget(int slot) {
    Widget *a = g_w[0][slot], *b = g_w[1][slot];
    same_i(a != NULL, b != NULL, "slot live");
    if (!a || !b) return;
    same_i(a->id, b->id, "id");
    same_s(a->name, b->name, "name");
    same_i(a->text != NULL, b->text != NULL, "base text");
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
    same_edges(a->margin, b->margin, "margin");
    same_edges(a->padding, b->padding, "padding");
    same_edges(a->border, b->border, "border");
    same_i(a->event_handlers != NULL, b->event_handlers != NULL, "event_handlers");
    same_i(a->handler_count, b->handler_count, "handler_count");
    same_i(a->focus_navigation, b->focus_navigation, "focus_navigation");
    same_i(a->focus_prev != NULL, b->focus_prev != NULL, "focus_prev");
    same_i(a->focus_next != NULL, b->focus_next != NULL, "focus_next");
    same_i(a->tooltip_text != NULL, b->tooltip_text != NULL, "tooltip_text");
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
    if (a->user_data && b->user_data) compare_data(a->user_data, b->user_data);
}

static void register_placeholders(void) {
    for (int s = 0; s < 2; s++) {
        g_side = s;
        for (int k = 0; k < SLOTS; k++)
            if (g_w[s][k] && g_w[s][k]->user_data)
                register_foreign(((TFData *)g_w[s][k]->user_data)->placeholder);
    }
}

static void compare_all(void) {
    register_placeholders();
    compare_logs();
    for (int s = 0; s < SLOTS; s++) compare_widget(s);
    same_i(g_live[0], g_live[1], "live allocations");
    same_i(g_foreign_live[0], g_foreign_live[1], "live placeholders");
}

/* ---- random inputs ---- */
static const char *rand_text(char *buf, size_t cap) {
    switch (below(10)) {
    case 0: return NULL;
    case 1: return "";
    case 2: return "hello";
    case 3: return "Enter value...";
    case 4: return "caf\xc3\xa9 \xe2\x9c\x93"; /* UTF-8: strlen counts bytes */
    case 5:
    case 6: { /* up to cap - 1 bytes: crosses the 64 and 128 byte capacities */
        size_t n = 1 + below((uint32_t)cap - 1);
        for (size_t i = 0; i < n; i++) buf[i] = (char)(' ' + below(95));
        buf[n] = 0;
        return buf;
    }
    case 7: return "%s %d %n";
    default: {
        size_t n = below(80);
        for (size_t i = 0; i < n; i++) buf[i] = (char)('a' + below(26));
        buf[n] = 0;
        return buf;
    }
    }
}

static const uint32_t KEYS[] = {257, 258, 259, 260, 261, 262, 263, 264, 265, 266, 267,
                                268, 269, 270, 256, 65,  0,   32,  0xFFFFFFFFu};

static UIEvent rand_event(Widget *w) {
    UIEvent e;
    memset(&e, 0, sizeof e);
    uint32_t t = below(12);
    if (t < 2)
        e.type = UI_EVENT_MOUSE_DOWN;
    else if (t < 6)
        e.type = UI_EVENT_KEY_DOWN;
    else if (t < 11)
        e.type = UI_EVENT_KEY_PRESS;
    else
        e.type = (UIEventType)below(30);
    e.timestamp = next_u32();
    e.modifiers = (UIModifiers)below(64);
    if (e.type == UI_EVENT_KEY_PRESS || e.type == UI_EVENT_KEY_DOWN || e.type == UI_EVENT_KEY_UP) {
        e.keyboard.key_code = KEYS[below(sizeof KEYS / sizeof KEYS[0])];
        e.keyboard.scan_code = below(200);
        e.keyboard.repeat = below(2);
        /* Mostly printable ASCII; otherwise any byte, negative chars included. */
        e.keyboard.character = below(4) ? (char)(' ' + below(95)) : (char)below(256);
    } else {
        e.mouse.button = (UIMouseButton)below(6);
        Vec2 sz = w ? w->size : (Vec2){.x = 200, .y = 30};
        switch (below(5)) {
        case 0: e.mouse.position = (Vec2){.x = 0, .y = 0}; break;
        case 1: e.mouse.position = sz; break; /* the far edge counts as inside */
        case 2: e.mouse.position = (Vec2){.x = sz.x * 0.5f, .y = sz.y * 0.5f}; break;
        default: e.mouse.position = (Vec2){.x = rand_float(), .y = rand_float()}; break;
        }
        e.mouse.global_position = (Vec2){.x = rand_float(), .y = rand_float()};
        e.mouse.wheel_delta = rand_float();
        e.mouse.click_count = (int32_t)below(3);
    }
    return e;
}

static uint32_t rand_pos(Widget *w) {
    uint32_t len = 0;
    if (w && w->user_data) len = ((TFData *)w->user_data)->length;
    switch (below(6)) {
    case 0: return 0;
    case 1: return len;
    case 2: return len + 1;
    case 3: return below(2) ? 0xFFFFFFFFu : 0x80000000u;
    default: return below(len + 3);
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
        g_foreign_count[s] = 0;
        g_foreign_live[s] = 0;
        g_next_id[s] = 1;
        g_nlog[s] = 0;
        g_fail_alloc_in[s] = g_fail_widget_in[s] = 0;
        for (int k = 0; k < SLOTS; k++) g_w[s][k] = NULL;
    }

    for (g_step = 0; g_step < OPS; g_step++) {
        int slot = (int)below(SLOTS);
        uint32_t op = below(22);
        char tbuf[2][300];
        if (op <= 1 && g_w[0][slot] == NULL) {
            g_op = "create";
            const char *name = rand_text(tbuf[0], sizeof tbuf[0]);
            const char *init = rand_text(tbuf[1], sizeof tbuf[1]);
            /* 1: widget, 2: data block, 3: text buffer */
            int fail = below(8) == 0 ? 1 + (int)below(3) : 0;
            for (int s = 0; s < 2; s++) {
                g_side = s;
                g_fail_widget_in[s] = fail == 1 ? 1 : 0;
                g_fail_alloc_in[s] = fail == 2 ? 2 : fail == 3 ? 3 : 0;
                g_w[s][slot] = API(s, text_field_create, name, init);
                g_fail_alloc_in[s] = g_fail_widget_in[s] = 0;
            }
            same_i(tok_side(0, g_w[0][slot]), tok_side(1, g_w[1][slot]), "create result");
        } else if (op <= 1) {
            g_op = "widget_destroy";
            for (int s = 0; s < 2; s++) {
                g_side = s;
                widget_destroy(g_w[s][slot]);
                g_w[s][slot] = NULL;
            }
        } else if (!g_w[0][slot] || !g_w[1][slot]) {
            continue; /* C dereferences the widget in every other operation */
        } else if (op <= 4) {
            g_op = "set_text";
            const char *t = rand_text(tbuf[0], sizeof tbuf[0]);
            /* 1: the field's own buffer, 2: a suffix of it (Rust only; C gets a copy) */
            int own = below(6) == 0 ? 1 + (int)below(2) : 0;
            for (int s = 0; s < 2; s++) {
                g_side = s;
                const char *arg = t;
                TFData *d = g_w[s][slot]->user_data;
                char *copy = NULL;
                if (own && d && d->text) {
                    const char *src = d->text + (own == 2 ? d->length / 2 : 0);
                    if (s == 0)
                        arg = copy = strdup(src);
                    else
                        arg = src;
                }
                API_V(s, text_field_set_text, g_w[s][slot], arg);
                free(copy);
            }
        } else if (op == 5) {
            g_op = "get_text";
            const char *t[2];
            long long k[2];
            for (int s = 0; s < 2; s++) {
                g_side = s;
                t[s] = API(s, text_field_get_text, g_w[s][slot]);
                k[s] = tok(t[s]);
            }
            same_i(k[0], k[1], "get_text pointer");
            same_s(t[0], t[1], "get_text");
        } else if (op <= 7) {
            g_op = "set_placeholder";
            const char *p = rand_text(tbuf[0], sizeof tbuf[0]);
            int own = below(5) == 0;
            for (int s = 0; s < 2; s++) {
                g_side = s;
                const char *arg = p;
                TFData *d = g_w[s][slot]->user_data;
                char *copy = NULL;
                if (own && d) {
                    if (s == 0)
                        arg = copy = d->placeholder ? strdup(d->placeholder) : NULL;
                    else
                        arg = d->placeholder;
                }
                API_V(s, text_field_set_placeholder, g_w[s][slot], arg);
                free(copy);
            }
        } else if (op == 8) {
            g_op = "set_cursor_position";
            uint32_t pos = rand_pos(g_w[0][slot]);
            for (int s = 0; s < 2; s++) {
                g_side = s;
                API_V(s, text_field_set_cursor_position, g_w[s][slot], pos);
            }
        } else if (op == 9) {
            g_op = "get_cursor_position";
            uint32_t r[2];
            for (int s = 0; s < 2; s++) {
                g_side = s;
                r[s] = API(s, text_field_get_cursor_position, g_w[s][slot]);
            }
            same_i(r[0], r[1], "get_cursor_position");
        } else if (op == 10) {
            g_op = "select_range";
            uint32_t a = rand_pos(g_w[0][slot]), b = rand_pos(g_w[0][slot]);
            for (int s = 0; s < 2; s++) {
                g_side = s;
                API_V(s, text_field_select_range, g_w[s][slot], a, b);
            }
        } else if (op <= 17) {
            g_op = "handle_event";
            UIEvent e = rand_event(g_w[0][slot]);
            bool res[2];
            for (int s = 0; s < 2; s++) {
                g_side = s;
                g_event[s] = e;
                Widget *w = g_w[s][slot];
                res[s] = w->handle_event(w, &g_event[s]);
            }
            same_i(res[0], res[1], "handle_event result");
            same_i(memcmp(&g_event[0], &g_event[1], sizeof(UIEvent)), 0, "event bytes");
        } else if (op == 18) {
            g_op = "render";
            for (int s = 0; s < 2; s++) {
                g_side = s;
                g_w[s][slot]->render(g_w[s][slot]);
            }
        } else if (op == 19) {
            g_op = "destroy_fn";
            if (below(4)) continue; /* rare: leaves a widget without text field data */
            for (int s = 0; s < 2; s++) {
                g_side = s;
                g_w[s][slot]->destroy(g_w[s][slot]);
            }
        } else {
            g_op = "poke base";
            uint32_t what = below(6);
            uint32_t v = next_u32();
            Vec2 vec = {.x = rand_float(), .y = rand_float()};
            for (int s = 0; s < 2; s++) {
                g_side = s;
                Widget *w = g_w[s][slot];
                switch (what) {
                case 0:
                case 1: w->focused = v & 1 ? true : (v & 6) == 0 ? false : w->focused; break;
                case 2: w->visible = v & 1; break;
                case 3: w->enabled = v & 1; break;
                case 4: w->focusable = v & 1; break;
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
            widget_destroy(g_w[s][k]);
            g_w[s][k] = NULL;
        }
    compare_all();
    same_i(g_live[0], 0, "C leaks");
    same_i(g_live[1], 0, "Rust leaks");
    same_i(g_foreign_live[0], 0, "C placeholder leaks");
    same_i(g_foreign_live[1], 0, "Rust placeholder leaks");
}

/* Every byte value typed into a focused, empty field: which are inserted. */
static void typed_bytes(void) {
    g_seed = 0;
    g_op = "typed bytes";
    g_fill_pattern = 0;
    Widget *w[2];
    for (int s = 0; s < 2; s++) {
        g_side = s;
        g_alloc_count[s] = g_live[s] = g_nlog[s] = 0;
        g_foreign_count[s] = g_foreign_live[s] = 0;
        w[s] = API(s, text_field_create, "bytes", NULL);
        w[s]->focused = true;
    }
    for (g_step = 0; g_step < 256; g_step++) {
        bool res[2];
        for (int s = 0; s < 2; s++) {
            g_side = s;
            memset(&g_event[s], 0, sizeof(UIEvent));
            g_event[s].type = UI_EVENT_KEY_PRESS;
            g_event[s].keyboard.character = (char)g_step;
            res[s] = w[s]->handle_event(w[s], &g_event[s]);
        }
        same_i(res[0], res[1], "typed byte consumed");
        same_s(c_ref_text_field_get_text(w[0]), text_field_get_text(w[1]), "typed bytes text");
        compare_logs();
    }
    for (int s = 0; s < 2; s++) {
        g_side = s;
        widget_destroy(w[s]);
    }
    compare_logs();
    same_i(g_live[0], 0, "C leaks");
    same_i(g_live[1], 0, "Rust leaks");
}

int main(void) {
    typed_bytes();
    unsigned long typed_checks = g_checks;
    for (int seed = 1; seed <= SEEDS; seed++) run_seed(seed);
    printf("text_field parity: 256 typed bytes (%lu checks), %d seeds x %d ops, %lu checks, "
           "%lu mismatches\n",
           typed_checks, SEEDS, OPS, g_checks, g_mismatches);
    if (g_mismatches && !PARITY_REPORT_ONLY) return 1;
    return 0;
}
