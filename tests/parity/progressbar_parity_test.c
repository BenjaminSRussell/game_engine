/*
 * progressbar_parity_test.c
 *
 * Runs the original progress bar widget (src/engine/ui/widgets/progressbar.c,
 * built with its eleven exports renamed to c_ref_*) and the Rust port
 * (rust/engine_ui_progressbar) side by side. Everything the widget calls
 * outside itself is stubbed here and shared by both sides, and every call is
 * recorded with its arguments: memory_alloc / memory_free (by allocation
 * index), widget_create (name), widget_get_size, widget_set_size (size bits),
 * widget_is_visible, widget_invalidate_redraw (which widget), and the logger
 * (level, category, function, formatted text and the bits of every double
 * argument). After each operation the two call streams are compared call by
 * call, and so is every field of the two UIProgressBar structs (the embedded
 * Widget included; floats by bits, strings by bytes, pointers by allocation
 * index or NULL-ness).
 *
 * Each seed runs random set_value / set_fraction / set_range /
 * set_indeterminate / set_colors / set_show_text / set_text_color /
 * get_value / get_widget calls, the render / layout / measure / destroy
 * callbacks through the widget's function pointers, direct pokes of the
 * header's public fields (value outside the range, visible, animation_time,
 * size, min/max size), and destroy + re-create, with values that include
 * min == max, inverted ranges, NaN, +-inf, -0, denormals and huge numbers.
 * Allocation failures (of the bar and of widget_create) are injected, and
 * every function is called with NULL. The C file has no update(dt) or
 * animation step (animation_time is never advanced), so none is driven.
 */

#include "core/logging/unified_logger.h"
#include "core/memory.h"
#include "ui/widgets/progressbar.h"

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

/* The Rust struct pins the same offsets (rust/engine_ui_progressbar). */
_Static_assert(sizeof(Vec2) == 16 && _Alignof(Vec2) == 16, "Vec2 layout");
_Static_assert(sizeof(Vec4) == 16 && _Alignof(Vec4) == 16, "Vec4 layout");
_Static_assert(offsetof(Widget, children) == 32, "Widget layout");
_Static_assert(offsetof(Widget, size) == 64, "Widget layout");
_Static_assert(offsetof(Widget, background_color) == 128, "Widget layout");
_Static_assert(offsetof(Widget, state) == 188, "Widget layout");
_Static_assert(offsetof(Widget, visible) == 192, "Widget layout");
_Static_assert(offsetof(Widget, margin) == 200, "Widget layout");
_Static_assert(offsetof(Widget, focus_navigation) == 260, "Widget layout");
_Static_assert(offsetof(Widget, dirty) == 296, "Widget layout");
_Static_assert(offsetof(Widget, z_index) == 300, "Widget layout");
_Static_assert(offsetof(Widget, destroy) == 304, "Widget layout");
_Static_assert(offsetof(Widget, handle_event) == 336, "Widget layout");
_Static_assert(sizeof(Widget) == 352, "Widget layout");
_Static_assert(offsetof(UIProgressBar, value) == 352, "UIProgressBar layout");
_Static_assert(offsetof(UIProgressBar, indeterminate) == 364, "UIProgressBar layout");
_Static_assert(offsetof(UIProgressBar, background_color) == 368, "UIProgressBar layout");
_Static_assert(offsetof(UIProgressBar, corner_radius) == 400, "UIProgressBar layout");
_Static_assert(offsetof(UIProgressBar, show_text) == 404, "UIProgressBar layout");
_Static_assert(offsetof(UIProgressBar, format_text) == 408, "UIProgressBar layout");
_Static_assert(offsetof(UIProgressBar, text_color) == 416, "UIProgressBar layout");
_Static_assert(offsetof(UIProgressBar, animation_time) == 432, "UIProgressBar layout");
_Static_assert(sizeof(UIProgressBar) == 448, "UIProgressBar layout");

UIProgressBar *c_ref_ui_progressbar_create(const char *name);
void c_ref_ui_progressbar_destroy(UIProgressBar *bar);
void c_ref_ui_progressbar_set_value(UIProgressBar *bar, float value);
float c_ref_ui_progressbar_get_value(const UIProgressBar *bar);
void c_ref_ui_progressbar_set_fraction(UIProgressBar *bar, float fraction);
void c_ref_ui_progressbar_set_range(UIProgressBar *bar, float min, float max);
void c_ref_ui_progressbar_set_indeterminate(UIProgressBar *bar, bool indeterminate);
void c_ref_ui_progressbar_set_colors(UIProgressBar *bar, Vec4 bg, Vec4 fill);
void c_ref_ui_progressbar_set_show_text(UIProgressBar *bar, bool show, const char *format);
void c_ref_ui_progressbar_set_text_color(UIProgressBar *bar, Vec4 color);
Widget *c_ref_ui_progressbar_get_widget(UIProgressBar *bar);

/* ---- results ---- */
static unsigned long g_checks, g_mismatches;
static int g_seed, g_step;
static const char *g_op = "";

static void mismatch(const char *what, const char *detail) {
  g_mismatches++;
  if (g_mismatches <= 40)
    fprintf(stderr, "MISMATCH seed %d step %d op %s: %s %s\n", g_seed, g_step,
            g_op, what, detail ? detail : "");
}
static void same_u(uint64_t c, uint64_t r, const char *what) {
  g_checks++;
  if (c != r) {
    char d[96];
    snprintf(d, sizeof d, "C %llu (0x%llx), Rust %llu (0x%llx)",
             (unsigned long long)c, (unsigned long long)c,
             (unsigned long long)r, (unsigned long long)r);
    mismatch(what, d);
  }
}
static uint32_t fbits(float f) {
  uint32_t u;
  memcpy(&u, &f, 4);
  return u;
}
static void same_f(float c, float r, const char *what) {
  same_u(fbits(c), fbits(r), what);
}
static void same_s(const char *c, const char *r, const char *what) {
  g_checks++;
  if ((c == NULL) != (r == NULL) || (c && strcmp(c, r) != 0)) {
    char d[400];
    snprintf(d, sizeof d, "C \"%s\", Rust \"%s\"", c ? c : "(null)",
             r ? r : "(null)");
    mismatch(what, d);
  }
}

/* ---- per-side allocation table: pointers compare by allocation index ---- */
#define MAXA 4096
static int g_side; /* 0 = C reference, 1 = Rust */
static void *g_tab[2][MAXA];
static unsigned char g_live[2][MAXA];
static int g_ntab[2];
static int g_fail_alloc, g_fail_widget_create, g_give_children;
static uint32_t g_widget_id[2];

static int tab_add(void *p) {
  int i = g_ntab[g_side]++;
  if (i >= MAXA) {
    fprintf(stderr, "allocation table full\n");
    exit(2);
  }
  g_tab[g_side][i] = p;
  g_live[g_side][i] = 1;
  return i;
}
/* -1 NULL, -2 not a live stub allocation, else the index. */
static int ptr_class(int side, const void *p) {
  if (!p)
    return -1;
  for (int i = g_ntab[side] - 1; i >= 0; i--)
    if (g_tab[side][i] == p && g_live[side][i])
      return i;
  return -2;
}

/* ---- the recorded call stream ---- */
enum { R_ALLOC = 1, R_FREE, R_WCREATE, R_GETSIZE, R_SETSIZE, R_ISVIS, R_REDRAW, R_LOG };
typedef struct {
  int kind;
  int64_t a, b, c;
  uint64_t d[4];
  char s[160];
  char fn[64];
} Rec;
#define MAXR 64
static Rec g_rec[2][MAXR];
static int g_nrec[2];
static long g_total_calls[2];

static Rec *rec(int kind) {
  g_total_calls[g_side]++;
  int i = g_nrec[g_side]++;
  if (i >= MAXR) {
    fprintf(stderr, "record buffer full\n");
    exit(2);
  }
  Rec *r = &g_rec[g_side][i];
  memset(r, 0, sizeof *r);
  r->kind = kind;
  return r;
}

static void compare_calls(void) {
  char what[96];
  same_u((uint64_t)g_nrec[0], (uint64_t)g_nrec[1], "call count");
  int n = g_nrec[0] < g_nrec[1] ? g_nrec[0] : g_nrec[1];
  for (int i = 0; i < n; i++) {
    Rec *c = &g_rec[0][i], *r = &g_rec[1][i];
    snprintf(what, sizeof what, "call %d kind", i);
    same_u((uint64_t)c->kind, (uint64_t)r->kind, what);
    snprintf(what, sizeof what, "call %d (kind %d) arg a", i, c->kind);
    same_u((uint64_t)c->a, (uint64_t)r->a, what);
    snprintf(what, sizeof what, "call %d (kind %d) arg b", i, c->kind);
    same_u((uint64_t)c->b, (uint64_t)r->b, what);
    snprintf(what, sizeof what, "call %d (kind %d) arg c", i, c->kind);
    same_u((uint64_t)c->c, (uint64_t)r->c, what);
    for (int k = 0; k < 4; k++) {
      snprintf(what, sizeof what, "call %d (kind %d) bits %d", i, c->kind, k);
      same_u(c->d[k], r->d[k], what);
    }
    snprintf(what, sizeof what, "call %d (kind %d) text", i, c->kind);
    same_s(c->s, r->s, what);
    snprintf(what, sizeof what, "call %d (kind %d) function", i, c->kind);
    same_s(c->fn, r->fn, what);
  }
  g_nrec[0] = g_nrec[1] = 0;
}

/* ---- stubs for the C services both sides call ---- */
static void *stub_alloc(size_t size) {
  void *p = NULL;
#ifdef _WIN32
  /* No posix_memalign on Windows; the CRT malloc is 16-aligned on Win64. */
  p = malloc(size ? size : 1);
  if (!p)
    return NULL;
#else
  if (posix_memalign(&p, 16, size ? size : 1) != 0)
    return NULL;
#endif
  memset(p, 0xA5, size); /* uninitialised, as malloc may be */
  tab_add(p);
  return p;
}

void *unified_memory_alloc(size_t size, MemoryStrategy strategy,
                           MemoryFlags flags, const char *file, int line,
                           const char *function) {
  (void)file;
  (void)line;
  (void)function;
  Rec *r = rec(R_ALLOC);
  r->a = (int64_t)size;
  r->b = strategy;
  r->c = flags;
  if (g_fail_alloc) {
    r->d[0] = (uint64_t)-1;
    return NULL;
  }
  void *p = stub_alloc(size);
  r->d[0] = (uint64_t)ptr_class(g_side, p);
  return p;
}

void unified_memory_free(void *ptr, const char *file, int line,
                         const char *function) {
  (void)file;
  (void)line;
  (void)function;
  Rec *r = rec(R_FREE);
  int k = ptr_class(g_side, ptr);
  r->a = k;
  if (k >= 0) {
    g_live[g_side][k] = 0;
    free(ptr);
  } else if (k == -2) {
    fprintf(stderr, "side %d freed a pointer it does not own\n", g_side);
    g_mismatches++;
  }
}

void unified_logger_log(LogLevel level, LogCategory category, const char *file,
                        int line, const char *function, const char *format,
                        ...) {
  (void)file;
  (void)line;
  Rec *r = rec(R_LOG);
  r->a = level;
  r->b = category;
  if (function && strncmp(function, "c_ref_", 6) == 0)
    function += 6; /* __func__ of a renamed C export */
  snprintf(r->fn, sizeof r->fn, "%s", function ? function : "(null)");
  va_list ap, ap2;
  va_start(ap, format);
  va_copy(ap2, ap);
  vsnprintf(r->s, sizeof r->s, format, ap);
  /* record the bits of every double argument */
  int nd = 0;
  for (const char *f = format; *f; f++) {
    if (*f != '%')
      continue;
    f++;
    if (*f == '%')
      continue;
    while (*f && strchr("-+ #0123456789.", *f))
      f++;
    if (*f && strchr("fFeEgGaA", *f)) {
      double v = va_arg(ap2, double);
      uint64_t u;
      memcpy(&u, &v, 8);
      if (nd < 4)
        r->d[nd++] = u;
    } else if (*f) {
      (void)va_arg(ap2, int); /* no other conversions in progressbar.c */
    }
  }
  r->c = nd;
  va_end(ap2);
  va_end(ap);
}

/* widget_create + widget_init from widget.c, with its own memory. */
Widget *widget_create(const char *name) {
  Rec *r = rec(R_WCREATE);
  snprintf(r->s, sizeof r->s, "%s", name ? name : "(null)");
  if (g_fail_widget_create) {
    r->a = -1;
    return NULL;
  }
  Widget *w = stub_alloc(sizeof(Widget));
  r->a = ptr_class(g_side, w);
  memset(w, 0, sizeof *w);
  w->id = g_widget_id[g_side]++;
  w->name = strdup(name ? name : "Widget");
  w->visible = true;
  w->enabled = true;
  w->hoverable = true;
  w->max_size = (Vec2){{FLT_MAX, FLT_MAX}};
  w->border_color = (Vec4){{0.0f, 0.0f, 0.0f, 1.0f}};
  w->text_color = (Vec4){{1.0f, 1.0f, 1.0f, 1.0f}};
  w->opacity = 1.0f;
  w->focus_navigation = UI_FOCUS_NAV_TAB;
  w->dirty = true;
  w->needs_layout = true;
  w->needs_redraw = true;
  if (g_give_children) {
    /* an (empty) children array, so destroy's FREE(children) runs */
    w->children = stub_alloc(4 * sizeof(Widget *));
    w->child_capacity = 4;
  }
  return w;
}

Vec2 widget_get_size(const Widget *widget) {
  Rec *r = rec(R_GETSIZE);
  r->a = ptr_class(g_side, widget);
  if (!widget)
    return (Vec2){{0, 0}};
  return widget->size;
}

void widget_set_size(Widget *widget, Vec2 size) {
  Rec *r = rec(R_SETSIZE);
  r->a = ptr_class(g_side, widget);
  r->d[0] = fbits(size.x);
  r->d[1] = fbits(size.y);
  if (!widget)
    return;
  size.x = fmaxf(widget->min_size.x, fminf(widget->max_size.x, size.x));
  size.y = fmaxf(widget->min_size.y, fminf(widget->max_size.y, size.y));
  if (widget->size.x != size.x || widget->size.y != size.y) {
    widget->size = size;
    widget->dirty = true;
    widget->needs_layout = true; /* widget_invalidate_layout */
  }
}

bool widget_is_visible(const Widget *widget) {
  Rec *r = rec(R_ISVIS);
  r->a = ptr_class(g_side, widget);
  return widget ? widget->visible : false;
}

void widget_invalidate_redraw(Widget *widget) {
  Rec *r = rec(R_REDRAW);
  r->a = ptr_class(g_side, widget);
  if (!widget)
    return;
  widget->needs_redraw = true;
  widget->dirty = true;
}

/* ---- random values ---- */
static uint64_t g_rng;
static uint32_t next_u32(void) {
  g_rng ^= g_rng << 13;
  g_rng ^= g_rng >> 7;
  g_rng ^= g_rng << 17;
  return (uint32_t)(g_rng >> 16);
}
static uint32_t below(uint32_t n) { return n ? next_u32() % n : 0; }
static float bits_f(uint32_t u) {
  float f;
  memcpy(&f, &u, 4);
  return f;
}
static float rand_f(void) {
  switch (below(16)) {
  case 0: return NAN;
  case 1: return INFINITY;
  case 2: return -INFINITY;
  case 3: return -0.0f;
  case 4: return 0.0f;
  case 5: return 100.0f;
  case 6: return bits_f(1 + below(1000)); /* denormal */
  case 7: return (below(2) ? 1 : -1) * 3.0e38f;
  case 8: return (float)below(1000) / 997.0f; /* 0..1 fractions */
  case 9: return (float)below(4) * 0.5f - 0.5f;
  case 10: return bits_f(next_u32()); /* any bit pattern, NaN payloads too */
  default: return ((float)below(40000) - 10000.0f) * 0.0137f;
  }
}
static Vec4 rand_v4(void) {
  return (Vec4){{rand_f(), rand_f(), rand_f(), rand_f()}};
}

/* ---- state comparison ---- */
static void same_v2(Vec2 c, Vec2 r, const char *what) {
  same_f(c.x, r.x, what);
  same_f(c.y, r.y, what);
}
static void same_v4(Vec4 c, Vec4 r, const char *what) {
  for (int i = 0; i < 4; i++)
    same_f(c.e[i], r.e[i], what);
}
static void same_edges(BoxEdges c, BoxEdges r, const char *what) {
  same_f(c.top, r.top, what);
  same_f(c.right, r.right, what);
  same_f(c.bottom, r.bottom, what);
  same_f(c.left, r.left, what);
}

static void compare_bars(const UIProgressBar *c, const UIProgressBar *r) {
  same_u(c == NULL, r == NULL, "bar NULL-ness");
  if (!c || !r)
    return;
  same_u((uint64_t)ptr_class(0, c), (uint64_t)ptr_class(1, r), "bar allocation");
  const Widget *cw = &c->base, *rw = &r->base;
  same_u(cw->id, rw->id, "base.id");
  same_s(cw->name, rw->name, "base.name");
  same_s(cw->text, rw->text, "base.text");
  same_u(cw->parent == NULL, rw->parent == NULL, "base.parent");
  same_u((uint64_t)ptr_class(0, cw->children), (uint64_t)ptr_class(1, rw->children),
         "base.children");
  same_u(cw->child_count, rw->child_count, "base.child_count");
  same_u(cw->child_capacity, rw->child_capacity, "base.child_capacity");
  same_v2(cw->position, rw->position, "base.position");
  same_v2(cw->size, rw->size, "base.size");
  same_v2(cw->min_size, rw->min_size, "base.min_size");
  same_v2(cw->max_size, rw->max_size, "base.max_size");
  same_v2(cw->preferred_size, rw->preferred_size, "base.preferred_size");
  same_v4(cw->background_color, rw->background_color, "base.background_color");
  same_v4(cw->border_color, rw->border_color, "base.border_color");
  same_v4(cw->text_color, rw->text_color, "base.text_color");
  same_f(cw->border_width, rw->border_width, "base.border_width");
  same_f(cw->corner_radius, rw->corner_radius, "base.corner_radius");
  same_f(cw->opacity, rw->opacity, "base.opacity");
  same_u(cw->state, rw->state, "base.state");
  same_u(cw->visible, rw->visible, "base.visible");
  same_u(cw->enabled, rw->enabled, "base.enabled");
  same_u(cw->focused, rw->focused, "base.focused");
  same_u(cw->hoverable, rw->hoverable, "base.hoverable");
  same_u(cw->focusable, rw->focusable, "base.focusable");
  same_u(cw->draggable, rw->draggable, "base.draggable");
  same_edges(cw->margin, rw->margin, "base.margin");
  same_edges(cw->padding, rw->padding, "base.padding");
  same_edges(cw->border, rw->border, "base.border");
  same_u(cw->event_handlers == NULL, rw->event_handlers == NULL, "base.event_handlers");
  same_u(cw->handler_count, rw->handler_count, "base.handler_count");
  same_u(cw->focus_navigation, rw->focus_navigation, "base.focus_navigation");
  same_u(cw->focus_prev == NULL, rw->focus_prev == NULL, "base.focus_prev");
  same_u(cw->focus_next == NULL, rw->focus_next == NULL, "base.focus_next");
  same_s(cw->tooltip_text, rw->tooltip_text, "base.tooltip_text");
  same_u(cw->user_data == NULL, rw->user_data == NULL, "base.user_data");
  same_u(cw->dirty, rw->dirty, "base.dirty");
  same_u(cw->needs_layout, rw->needs_layout, "base.needs_layout");
  same_u(cw->needs_redraw, rw->needs_redraw, "base.needs_redraw");
  same_u(cw->z_index, rw->z_index, "base.z_index");
  same_u(cw->destroy == NULL, rw->destroy == NULL, "base.destroy set");
  same_u(cw->render == NULL, rw->render == NULL, "base.render set");
  same_u(cw->layout == NULL, rw->layout == NULL, "base.layout set");
  same_u(cw->measure == NULL, rw->measure == NULL, "base.measure set");
  same_u(cw->handle_event == NULL, rw->handle_event == NULL, "base.handle_event set");
  same_f(c->value, r->value, "value");
  same_f(c->min_value, r->min_value, "min_value");
  same_f(c->max_value, r->max_value, "max_value");
  same_u(c->indeterminate, r->indeterminate, "indeterminate");
  same_v4(c->background_color, r->background_color, "background_color");
  same_v4(c->fill_color, r->fill_color, "fill_color");
  same_f(c->corner_radius, r->corner_radius, "corner_radius");
  same_u(c->show_text, r->show_text, "show_text");
  same_s(c->format_text, r->format_text, "format_text");
  same_v4(c->text_color, r->text_color, "text_color");
  same_f(c->animation_time, r->animation_time, "animation_time");
}

/* Run one statement on each side, recording its calls. */
#define BOTH(cstmt, rstmt)                                                     \
  do {                                                                         \
    g_side = 0;                                                                \
    cstmt;                                                                     \
    g_side = 1;                                                                \
    rstmt;                                                                     \
    g_side = 0;                                                                \
  } while (0)

static const char *const FORMATS[] = {
    NULL, "%.0f%%", "%.2f", "", "Loading %d/%d", "a very long format string "
    "that is longer than anything else here, to make sure it is copied whole"};
static const char *const NAMES[] = {NULL, "ProgressBar", "bar", "", "loading-bar"};

static void create_pair(UIProgressBar **c, UIProgressBar **r) {
  const char *name = NAMES[below(5)];
  g_fail_alloc = below(25) == 0;
  g_fail_widget_create = !g_fail_alloc && below(25) == 0;
  g_give_children = below(3) == 0;
  BOTH(*c = c_ref_ui_progressbar_create(name), *r = ui_progressbar_create(name));
  g_fail_alloc = g_fail_widget_create = g_give_children = 0;
}

static void run_seed(int seed) {
  g_seed = seed;
  g_rng = 0x9E3779B97F4A7C15ull ^ ((uint64_t)seed * 0x2545F4914F6CDD1Dull);
  if (!g_rng)
    g_rng = 1;
  g_ntab[0] = g_ntab[1] = 0;
  g_widget_id[0] = g_widget_id[1] = 1;

  UIProgressBar *c = NULL, *r = NULL;
  g_step = -1;
  g_op = "create";
  create_pair(&c, &r);
  compare_calls();
  compare_bars(c, r);

  for (g_step = 0; g_step < OPS; g_step++) {
    if (!c || !r) {
      g_op = "recreate";
      if (c)
        g_side = 0, c_ref_ui_progressbar_destroy(c);
      if (r)
        g_side = 1, ui_progressbar_destroy(r);
      g_side = 0;
      c = r = NULL;
      create_pair(&c, &r);
      compare_calls();
      compare_bars(c, r);
      continue;
    }
    switch (below(17)) {
    case 0: {
      g_op = "set_value";
      float v = below(3) ? (float)below(140) - 20.0f : rand_f();
      BOTH(c_ref_ui_progressbar_set_value(c, v), ui_progressbar_set_value(r, v));
      break;
    }
    case 1: {
      g_op = "set_fraction";
      float v = rand_f();
      BOTH(c_ref_ui_progressbar_set_fraction(c, v), ui_progressbar_set_fraction(r, v));
      break;
    }
    case 2: {
      g_op = "set_range";
      float lo = rand_f(), hi;
      switch (below(4)) {
      case 0: hi = lo; break;                    /* min == max */
      case 1: hi = lo - (float)below(50); break; /* inverted */
      case 2: hi = rand_f(); break;
      default: hi = lo + (float)(1 + below(200)); break;
      }
      BOTH(c_ref_ui_progressbar_set_range(c, lo, hi), ui_progressbar_set_range(r, lo, hi));
      break;
    }
    case 3: {
      g_op = "set_indeterminate";
      bool v = below(2);
      BOTH(c_ref_ui_progressbar_set_indeterminate(c, v),
           ui_progressbar_set_indeterminate(r, v));
      break;
    }
    case 4: {
      g_op = "set_colors";
      Vec4 bg = rand_v4(), fill = rand_v4();
      BOTH(c_ref_ui_progressbar_set_colors(c, bg, fill),
           ui_progressbar_set_colors(r, bg, fill));
      break;
    }
    case 5: {
      g_op = "set_show_text";
      bool show = below(2);
      const char *f = FORMATS[below(6)];
      BOTH(c_ref_ui_progressbar_set_show_text(c, show, f),
           ui_progressbar_set_show_text(r, show, f));
      break;
    }
    case 6: {
      g_op = "set_text_color";
      Vec4 col = rand_v4();
      BOTH(c_ref_ui_progressbar_set_text_color(c, col),
           ui_progressbar_set_text_color(r, col));
      break;
    }
    case 7:
    case 8: {
      g_op = "render";
      BOTH(c->base.render(&c->base), r->base.render(&r->base));
      break;
    }
    case 9: {
      g_op = "layout";
      float aw = rand_f(), ah = rand_f();
      if (below(2)) {
        Vec2 s = {{below(3) ? (float)below(3) - 1.0f : rand_f(),
                   below(3) ? (float)below(3) - 1.0f : rand_f()}};
        c->base.size = s;
        r->base.size = s;
      }
      BOTH(c->base.layout(&c->base, aw, ah), r->base.layout(&r->base, aw, ah));
      break;
    }
    case 10: {
      g_op = "measure";
      float aw = rand_f(), ah = rand_f();
      Size cs, rs;
      BOTH(cs = c->base.measure(&c->base, aw, ah), rs = r->base.measure(&r->base, aw, ah));
      same_v2(cs, rs, "measure result");
      break;
    }
    case 11: {
      g_op = "get_value";
      float cv, rv;
      BOTH(cv = c_ref_ui_progressbar_get_value(c), rv = ui_progressbar_get_value(r));
      same_f(cv, rv, "get_value");
      break;
    }
    case 12: {
      g_op = "get_widget";
      Widget *cw, *rw;
      BOTH(cw = c_ref_ui_progressbar_get_widget(c), rw = ui_progressbar_get_widget(r));
      same_u((uint64_t)((char *)cw - (char *)c), (uint64_t)((char *)rw - (char *)r),
             "get_widget offset");
      break;
    }
    case 13: {
      g_op = "poke fields";
      switch (below(5)) {
      case 0: { float v = rand_f(); c->value = r->value = v; break; } /* outside the range */
      case 1: { bool v = below(3) != 0; c->base.visible = r->base.visible = v; break; }
      case 2: { float v = rand_f(); c->animation_time = r->animation_time = v; break; }
      case 3: {
        Vec2 v = {{(float)below(300), (float)below(60)}};
        c->base.min_size = r->base.min_size = v;
        break;
      }
      default: {
        Vec2 v = {{below(2) ? FLT_MAX : (float)below(300), (float)below(60) + 1.0f}};
        c->base.max_size = r->base.max_size = v;
        break;
      }
      }
      break;
    }
    case 14: {
      g_op = "destroy callback";
      BOTH(c->base.destroy(&c->base), r->base.destroy(&r->base));
      break;
    }
    case 15: {
      g_op = "callbacks with NULL";
      BOTH((c->base.render(NULL), c->base.layout(NULL, 1.0f, 1.0f), c->base.destroy(NULL)),
           (r->base.render(NULL), r->base.layout(NULL, 1.0f, 1.0f), r->base.destroy(NULL)));
      Size cs, rs;
      BOTH(cs = c->base.measure(NULL, 0.0f, 0.0f), rs = r->base.measure(NULL, 0.0f, 0.0f));
      same_v2(cs, rs, "measure(NULL)");
      break;
    }
    default: {
      g_op = "destroy + create";
      BOTH(c_ref_ui_progressbar_destroy(c), ui_progressbar_destroy(r));
      compare_calls();
      c = r = NULL;
      create_pair(&c, &r);
      break;
    }
    }
    compare_calls();
    compare_bars(c, r);
  }

  g_op = "final destroy";
  BOTH(c_ref_ui_progressbar_destroy(c), ui_progressbar_destroy(r));
  compare_calls();

  /* Every stub allocation is freed, on both sides alike. */
  for (int s = 0; s < 2; s++) {
    int live = 0;
    for (int i = 0; i < g_ntab[s]; i++)
      live += g_live[s][i];
    same_u((uint64_t)live, 0, s ? "Rust leaked allocations" : "C leaked allocations");
  }

  /* NULL everywhere. */
  g_op = "null";
  Vec4 z = {{0, 0, 0, 0}};
  float cv, rv;
  Widget *cw, *rw;
  BOTH(c_ref_ui_progressbar_destroy(NULL), ui_progressbar_destroy(NULL));
  BOTH(c_ref_ui_progressbar_set_value(NULL, 1.0f), ui_progressbar_set_value(NULL, 1.0f));
  BOTH(cv = c_ref_ui_progressbar_get_value(NULL), rv = ui_progressbar_get_value(NULL));
  same_f(cv, rv, "get_value(NULL)");
  BOTH(c_ref_ui_progressbar_set_fraction(NULL, 0.5f), ui_progressbar_set_fraction(NULL, 0.5f));
  BOTH(c_ref_ui_progressbar_set_range(NULL, 0, 1), ui_progressbar_set_range(NULL, 0, 1));
  BOTH(c_ref_ui_progressbar_set_indeterminate(NULL, true),
       ui_progressbar_set_indeterminate(NULL, true));
  BOTH(c_ref_ui_progressbar_set_colors(NULL, z, z), ui_progressbar_set_colors(NULL, z, z));
  BOTH(c_ref_ui_progressbar_set_show_text(NULL, true, "x"),
       ui_progressbar_set_show_text(NULL, true, "x"));
  BOTH(c_ref_ui_progressbar_set_text_color(NULL, z), ui_progressbar_set_text_color(NULL, z));
  BOTH(cw = c_ref_ui_progressbar_get_widget(NULL), rw = ui_progressbar_get_widget(NULL));
  same_u(cw == NULL, rw == NULL, "get_widget(NULL)");
  compare_calls();

  for (int s = 0; s < 2; s++)
    g_ntab[s] = 0;
}

int main(void) {
  for (int seed = 0; seed < SEEDS; seed++)
    run_seed(seed);
  printf("progressbar parity: %lu checks, %lu mismatches (%d seeds x %d ops, "
         "%ld C calls and %ld Rust calls recorded)\n",
         g_checks, g_mismatches, SEEDS, OPS, g_total_calls[0], g_total_calls[1]);
  if (PARITY_REPORT_ONLY)
    return 0;
  return g_mismatches ? 1 : 0;
}
