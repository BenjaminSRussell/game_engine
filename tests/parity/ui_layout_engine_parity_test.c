/*
 * ui_layout_engine_parity_test.c
 *
 * Runs the original C UI layout engine (src/engine/ui/core/ui_layout_engine.c,
 * built with its exported names renamed to c_ref_*) and the Rust port
 * (rust/engine_ui_layout_engine, exporting the original names) side by side.
 *
 * The module only calls the C allocator, printf, fmaxf and clock. The driver
 * defines clock() itself (a deterministic fake that both sides link to) and
 * resets it before each side runs an operation, so profiling times are
 * compared bit for bit too. The global id counters start at 1 on both sides
 * and advance in step, so ids are compared directly.
 *
 * Per seed the driver creates one engine on each side and applies the same
 * random operations to both: create elements (NULL, empty, normal and long
 * names, up to MAXE so child arrays grow past 4), destroy parentless
 * subtrees, add children (no cycles, only parentless children), remove
 * children (including non-children), direct writes of every box-model and
 * size field with values from a pool holding zero, -0, denormals, huge
 * values, FLT_MAX, infinities and NaN, box_sizing values in and out of range,
 * anchor presets and dock modes in and out of range, custom anchors, the
 * engine root (set to an element or NULL), viewport, DPI scale, breakpoints
 * (more than 8 so the array grows), get/update of the active breakpoint,
 * measure and arrange of any element (including grandchildren arranged
 * through the throwaway engine), compute_desired_size, arrange_children,
 * invalidate, every box-model, anchor, dock and clamp helper with returned
 * values, needs_layout, cache clearing, caching/profiling/debug toggles,
 * advancing current_frame, get_stats with NULL and non-NULL outputs, and
 * both print functions.
 *
 * After every operation the driver compares, floats by bits (two NaNs count
 * as equal whatever their payload):
 *  - the return values and everything printed to stdout;
 *  - the engine: every field, root by element index, every breakpoint;
 *  - every element: id, name, parent and children by index, capacities,
 *    every float field, enums, anchor, measure and arrange results, flags.
 *
 * Once at start: NULL handling of every function, and an element tree and an
 * engine created by each side destroyed by the other.
 *
 * Not exercised: cycles and children with two parents (unbounded recursion
 * and double frees in both), and hand-built elements with a zero child
 * capacity (an out-of-bounds write in both).
 */

#include "ui/core/ui_layout_engine.h"

#include <float.h>
#include <math.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#ifdef _WIN32
#include <io.h>
#define DUP _dup
#define DUP2 _dup2
#define FILENO _fileno
#define CLOSE _close
#else
#include <unistd.h>
#define DUP dup
#define DUP2 dup2
#define FILENO fileno
#define CLOSE close
#endif

#ifndef PARITY_REPORT_ONLY
#define PARITY_REPORT_ONLY 0
#endif

#define SEEDS 400
#define OPS 60
#define MAXE 24

/* -------------------------------------------------------------- fake clock */

/* Not static: clock() is defined in this file but called only from the
 * other translation units. */
volatile unsigned long g_parity_fake_clock;

/* Both the C reference and the Rust port call this instead of the C
 * library's clock(). Values stay below 2^29, so they fit a 32-bit clock_t. */
clock_t clock(void) {
  unsigned long c = g_parity_fake_clock;
  c += 1 + (c * 7u) % 997u;
  g_parity_fake_clock = c;
  return (clock_t)c;
}

/* ------------------------------------------------------------- the APIs */

#define API_LIST(X)                                                            \
  X(UILayoutEngine *, ui_layout_engine_create, (float, float))                 \
  X(void, ui_layout_engine_destroy, (UILayoutEngine *))                        \
  X(void, ui_layout_engine_set_viewport, (UILayoutEngine *, float, float))     \
  X(void, ui_layout_engine_set_dpi_scale, (UILayoutEngine *, float))           \
  X(UILayoutElement *, ui_layout_element_create, (const char *))               \
  X(void, ui_layout_element_destroy, (UILayoutElement *))                      \
  X(void, ui_layout_element_add_child, (UILayoutElement *, UILayoutElement *)) \
  X(void, ui_layout_element_remove_child,                                      \
    (UILayoutElement *, UILayoutElement *))                                    \
  X(void, ui_layout_measure,                                                   \
    (UILayoutEngine *, UILayoutElement *, float, float))                       \
  X(UILayoutMeasureResult, ui_element_compute_desired_size,                    \
    (UILayoutElement *, float, float))                                         \
  X(void, ui_layout_arrange, (UILayoutEngine *, UILayoutElement *, UIRect))    \
  X(void, ui_element_arrange_children, (UILayoutElement *, UIRect))            \
  X(void, ui_layout_invalidate, (UILayoutElement *))                           \
  X(UISize, ui_calculate_content_size, (const UILayoutElement *, UISize))      \
  X(UISize, ui_calculate_border_box_size, (const UILayoutElement *, UISize))   \
  X(float, ui_get_horizontal_spacing, (const UILayoutElement *))               \
  X(float, ui_get_vertical_spacing, (const UILayoutElement *))                 \
  X(UISize, ui_apply_box_sizing, (const UILayoutElement *, float, float))      \
  X(void, ui_element_set_anchor_preset, (UILayoutElement *, AnchorPreset))     \
  X(void, ui_element_set_anchor, (UILayoutElement *, UIAnchor))                \
  X(UIAnchor, ui_get_anchor_preset_config, (AnchorPreset))                     \
  X(UIRect, ui_element_apply_anchor_layout, (const UILayoutElement *, UIRect)) \
  X(void, ui_element_set_dock, (UILayoutElement *, DockMode))                  \
  X(UIRect, ui_element_apply_dock_layout, (const UILayoutElement *, UIRect))   \
  X(void, ui_layout_engine_add_breakpoint, (UILayoutEngine *, UIBreakpoint))   \
  X(UIBreakpoint *, ui_layout_engine_get_active_breakpoint,                    \
    (const UILayoutEngine *))                                                  \
  X(void, ui_layout_engine_update_breakpoint, (UILayoutEngine *))              \
  X(UISize, ui_clamp_size, (const UILayoutElement *, UISize))                  \
  X(bool, ui_element_needs_layout, (const UILayoutElement *))                  \
  X(void, ui_layout_clear_measure_cache, (UILayoutEngine *))                   \
  X(void, ui_layout_engine_set_caching, (UILayoutEngine *, bool))              \
  X(void, ui_layout_engine_set_profiling, (UILayoutEngine *, bool))            \
  X(void, ui_layout_engine_set_debug, (UILayoutEngine *, bool))                \
  X(void, ui_layout_engine_get_stats,                                          \
    (const UILayoutEngine *, uint32_t *, uint32_t *, float *, float *,         \
     uint32_t *, uint32_t *))                                                  \
  X(void, ui_layout_print_tree, (const UILayoutElement *, int))                \
  X(void, ui_layout_print_element, (const UILayoutElement *))

#define DECL_REF(ret, name, args) ret c_ref_##name args;
API_LIST(DECL_REF)

typedef struct {
#define FIELD(ret, name, args) ret(*name) args;
  API_LIST(FIELD)
} Api;

static const Api C_API = {
#define INIT_C(ret, name, args) c_ref_##name,
    API_LIST(INIT_C)};
static const Api R_API = {
#define INIT_R(ret, name, args) name,
    API_LIST(INIT_R)};

/* ---------------------------------------------------------------- checks */

static uint64_t g_rng;
static unsigned long g_checks, g_mismatches;
static int g_seed, g_step;
static const char *g_op = "";

static uint32_t next_u32(void) {
  g_rng ^= g_rng << 13;
  g_rng ^= g_rng >> 7;
  g_rng ^= g_rng << 17;
  return (uint32_t)(g_rng >> 16);
}

static uint32_t below(uint32_t n) { return n ? next_u32() % n : 0; }

static void mismatch(const char *what, unsigned long long c,
                     unsigned long long r) {
  g_mismatches++;
  if (g_mismatches <= 40)
    printf("MISMATCH seed %d step %d (%s) %s: C %llx, Rust %llx\n", g_seed,
           g_step, g_op, what, c, r);
}

static void same_u64(unsigned long long c, unsigned long long r,
                     const char *what) {
  g_checks++;
  if (c != r)
    mismatch(what, c, r);
}

static uint32_t fbits(float f) {
  uint32_t u;
  memcpy(&u, &f, sizeof u);
  return u;
}

static void same_f32(float c, float r, const char *what) {
  g_checks++;
  if (isnan(c) && isnan(r))
    return;
  if (fbits(c) != fbits(r))
    mismatch(what, fbits(c), fbits(r));
}

static void same_str(const char *c, const char *r, const char *what) {
  g_checks++;
  if ((c == NULL) != (r == NULL) || (c && strcmp(c, r) != 0)) {
    g_mismatches++;
    if (g_mismatches <= 40)
      printf("MISMATCH seed %d step %d (%s) %s: C \"%.300s\", Rust "
             "\"%.300s\"\n",
             g_seed, g_step, g_op, what, c ? c : "(null)", r ? r : "(null)");
  }
}

static void same_rect(UIRect c, UIRect r, const char *what) {
  char b[96];
  snprintf(b, sizeof b, "%s.x", what);
  same_f32(c.x, r.x, b);
  snprintf(b, sizeof b, "%s.y", what);
  same_f32(c.y, r.y, b);
  snprintf(b, sizeof b, "%s.w", what);
  same_f32(c.width, r.width, b);
  snprintf(b, sizeof b, "%s.h", what);
  same_f32(c.height, r.height, b);
}

static void same_size(UISize c, UISize r, const char *what) {
  char b[96];
  snprintf(b, sizeof b, "%s.w", what);
  same_f32(c.width, r.width, b);
  snprintf(b, sizeof b, "%s.h", what);
  same_f32(c.height, r.height, b);
}

static void same_anchor(UIAnchor c, UIAnchor r, const char *what) {
  char b[96];
  snprintf(b, sizeof b, "%s.min_x", what);
  same_f32(c.min_x, r.min_x, b);
  snprintf(b, sizeof b, "%s.max_x", what);
  same_f32(c.max_x, r.max_x, b);
  snprintf(b, sizeof b, "%s.min_y", what);
  same_f32(c.min_y, r.min_y, b);
  snprintf(b, sizeof b, "%s.max_y", what);
  same_f32(c.max_y, r.max_y, b);
  snprintf(b, sizeof b, "%s.off_x", what);
  same_f32(c.offset_x, r.offset_x, b);
  snprintf(b, sizeof b, "%s.off_y", what);
  same_f32(c.offset_y, r.offset_y, b);
}

static void same_measure(UILayoutMeasureResult c, UILayoutMeasureResult r,
                         const char *what) {
  char b[96];
  snprintf(b, sizeof b, "%s.dw", what);
  same_f32(c.desired_width, r.desired_width, b);
  snprintf(b, sizeof b, "%s.dh", what);
  same_f32(c.desired_height, r.desired_height, b);
  snprintf(b, sizeof b, "%s.baseline", what);
  same_f32(c.baseline_offset, r.baseline_offset, b);
  snprintf(b, sizeof b, "%s.cached", what);
  same_u64(c.is_cached, r.is_cached, b);
  snprintf(b, sizeof b, "%s.frame", what);
  same_u64(c.cache_frame, r.cache_frame, b);
}

/* -------------------------------------------------------- stdout capture */

static char g_cap_path[512];
static int g_saved_fd = -1;
static FILE *g_cap;

static void capture_begin(void) {
  fflush(stdout);
  g_cap = fopen(g_cap_path, "w+b");
  if (!g_cap) {
    printf("cannot open %s\n", g_cap_path);
    exit(2);
  }
  g_saved_fd = DUP(FILENO(stdout));
  DUP2(FILENO(g_cap), FILENO(stdout));
}

/* Returns the captured text (malloc'ed, NUL terminated). */
static char *capture_end(void) {
  fflush(stdout);
  DUP2(g_saved_fd, FILENO(stdout));
  CLOSE(g_saved_fd);
  fseek(g_cap, 0, SEEK_END);
  long n = ftell(g_cap);
  fseek(g_cap, 0, SEEK_SET);
  char *buf = malloc((size_t)n + 1);
  size_t got = fread(buf, 1, (size_t)n, g_cap);
  buf[got] = 0;
  fclose(g_cap);
  return buf;
}

/* ----------------------------------------------------------------- world */

typedef struct {
  const Api *api;
  UILayoutEngine *g;
  UILayoutElement *el[MAXE];
  int ne;
  char *out; /* captured stdout of the last operation */
} World;

static int elem_index(const World *w, const UILayoutElement *e) {
  if (!e)
    return -1;
  for (int i = 0; i < w->ne; i++)
    if (w->el[i] == e)
      return i;
  return -2;
}

static void cmp_element(const World *wc, const World *wr, int i) {
  const UILayoutElement *c = wc->el[i], *r = wr->el[i];
  char b[96];
#define U(f)                                                                   \
  snprintf(b, sizeof b, "el%d." #f, i);                                        \
  same_u64((unsigned long long)c->f, (unsigned long long)r->f, b)
#define F(f)                                                                   \
  snprintf(b, sizeof b, "el%d." #f, i);                                        \
  same_f32(c->f, r->f, b)
  U(id);
  snprintf(b, sizeof b, "el%d.name", i);
  same_str(c->name, r->name, b);
  snprintf(b, sizeof b, "el%d.parent", i);
  same_u64(elem_index(wc, c->parent), elem_index(wr, r->parent), b);
  U(child_count);
  U(child_capacity);
  if (c->child_count == r->child_count)
    for (uint32_t k = 0; k < c->child_count; k++) {
      snprintf(b, sizeof b, "el%d.child[%u]", i, k);
      same_u64(elem_index(wc, c->children[k]), elem_index(wr, r->children[k]),
               b);
    }
  F(margin.top);
  F(margin.right);
  F(margin.bottom);
  F(margin.left);
  F(padding.top);
  F(padding.right);
  F(padding.bottom);
  F(padding.left);
  F(border.top);
  F(border.right);
  F(border.bottom);
  F(border.left);
  U(box_sizing);
  F(min_width);
  F(max_width);
  F(min_height);
  F(max_height);
  F(preferred_width);
  F(preferred_height);
  U(anchor_preset);
  snprintf(b, sizeof b, "el%d.anchor", i);
  same_anchor(c->anchor, r->anchor, b);
  U(dock);
  snprintf(b, sizeof b, "el%d.measure", i);
  same_measure(c->measure_result, r->measure_result, b);
  snprintf(b, sizeof b, "el%d.final", i);
  same_rect(c->arrange_result.final_rect, r->arrange_result.final_rect, b);
  snprintf(b, sizeof b, "el%d.content", i);
  same_rect(c->arrange_result.content_rect, r->arrange_result.content_rect, b);
  U(arrange_result.is_visible);
  U(arrange_result.is_clipped);
  U(is_dirty);
  U(needs_measure);
  U(needs_arrange);
  U(active_breakpoint_index);
  snprintf(b, sizeof b, "el%d.user_data", i);
  same_u64(c->user_data == NULL, r->user_data == NULL, b);
#undef U
#undef F
}

static void cmp_world(const World *wc, const World *wr) {
  const UILayoutEngine *c = wc->g, *r = wr->g;
#define U(f) same_u64((unsigned long long)c->f, (unsigned long long)r->f, #f)
#define F(f) same_f32(c->f, r->f, #f)
  U(id);
  U(initialized);
  same_u64(elem_index(wc, c->root), elem_index(wr, r->root), "root");
  F(viewport_width);
  F(viewport_height);
  F(viewport_dpi_scale);
  same_u64(c->breakpoints == NULL, r->breakpoints == NULL, "bps_null");
  U(breakpoint_count);
  U(breakpoint_capacity);
  U(active_breakpoint_index);
  U(current_frame);
  U(total_measure_passes);
  U(total_arrange_passes);
  F(total_measure_time_ms);
  F(total_arrange_time_ms);
  U(measure_cache_hits);
  U(measure_cache_misses);
  U(enable_caching);
  U(enable_profiling);
  U(enable_debug);
#undef U
#undef F
  if (c->breakpoint_count == r->breakpoint_count)
    for (uint32_t k = 0; k < c->breakpoint_count; k++) {
      const UIBreakpoint *x = &c->breakpoints[k], *y = &r->breakpoints[k];
      same_u64(x->type, y->type, "bp.type");
      same_f32(x->min_width, y->min_width, "bp.min");
      same_f32(x->max_width, y->max_width, "bp.max");
      same_f32(x->scale_factor, y->scale_factor, "bp.scale");
      g_checks++;
      if (memcmp(x->name, y->name, sizeof x->name) != 0)
        mismatch("bp.name", k, k);
    }
  same_u64(wc->ne, wr->ne, "element count");
  if (wc->ne == wr->ne)
    for (int i = 0; i < wc->ne; i++)
      cmp_element(wc, wr, i);
}

/* ------------------------------------------------------------ operations */

static const float POOL[] = {0.0f,   -0.0f,  1.0f,     -1.0f,    0.5f,
                             2.5f,   10.0f,  100.0f,   333.33f,  -50.0f,
                             1e-40f, FLT_MIN, 1e30f,   FLT_MAX,  -FLT_MAX,
                             INFINITY, -INFINITY, NAN, 7.25f,    0.1f};
#define NPOOL ((uint32_t)(sizeof POOL / sizeof POOL[0]))

static float rnd_f(void) {
  if (below(3) == 0)
    return POOL[below(NPOOL)];
  return (float)((int)below(2001) - 500) * 0.25f;
}

/* A mostly sane value: small non-negative numbers, sometimes the pool. */
static float rnd_sane(void) {
  if (below(8) == 0)
    return POOL[below(NPOOL)];
  return (float)below(400) * 0.5f;
}

enum {
  OP_CREATE,
  OP_DESTROY,
  OP_ADD_CHILD,
  OP_REMOVE_CHILD,
  OP_SET_FIELD,
  OP_SET_ANCHOR_PRESET,
  OP_SET_ANCHOR,
  OP_SET_DOCK,
  OP_SET_ROOT,
  OP_VIEWPORT,
  OP_DPI,
  OP_ADD_BREAKPOINT,
  OP_GET_BREAKPOINT,
  OP_UPDATE_BREAKPOINT,
  OP_MEASURE,
  OP_ARRANGE,
  OP_ARRANGE_CHILDREN,
  OP_DESIRED,
  OP_INVALIDATE,
  OP_BOX,
  OP_ANCHOR_LAYOUT,
  OP_DOCK_LAYOUT,
  OP_PRESET_CONFIG,
  OP_CLAMP,
  OP_NEEDS_LAYOUT,
  OP_CLEAR_CACHE,
  OP_TOGGLES,
  OP_FRAME,
  OP_STATS,
  OP_PRINT_TREE,
  OP_PRINT_ELEMENT,
  OP_COUNT
};

static const char *OP_NAMES[OP_COUNT] = {
    "create",       "destroy",       "add_child",      "remove_child",
    "set_field",    "anchor_preset", "set_anchor",     "set_dock",
    "set_root",     "viewport",      "dpi",            "add_breakpoint",
    "get_bp",       "update_bp",     "measure",        "arrange",
    "arrange_kids", "desired",       "invalidate",     "box",
    "anchor_lay",   "dock_lay",      "preset_config",  "clamp",
    "needs_layout", "clear_cache",   "toggles",        "frame",
    "stats",        "print_tree",    "print_element"};

typedef struct {
  int kind;
  int a, b;      /* element indices (-1 = NULL) */
  uint32_t u, v; /* small integers */
  float f[8];
  long clock_base;
  char name[80];
} Op;

static bool is_ancestor(const World *w, const UILayoutElement *anc,
                        const UILayoutElement *e) {
  (void)w;
  for (; e; e = e->parent)
    if (e == anc)
      return true;
  return false;
}

static int pick(const World *w) {
  if (w->ne == 0 || below(25) == 0)
    return -1;
  return (int)below((uint32_t)w->ne);
}

static Op draw(const World *w) {
  Op op;
  memset(&op, 0, sizeof op);
  op.kind = (int)below(OP_COUNT);
  if (w->ne < 3 && below(2))
    op.kind = OP_CREATE;
  if (below(6) == 0)
    op.kind = OP_ADD_CHILD; /* keep trees growing */
  op.a = pick(w);
  op.b = pick(w);
  op.u = next_u32();
  op.v = next_u32();
  for (int i = 0; i < 8; i++)
    op.f[i] = below(2) ? rnd_sane() : rnd_f();
  op.clock_base = (long)below(1u << 28);
  switch (below(5)) {
  case 0:
    op.name[0] = 0;
    op.u |= 1u; /* NULL name */
    break;
  case 1:
    op.name[0] = 0;
    op.u &= ~1u; /* empty name */
    break;
  case 2:
    memset(op.name, 'n', 70);
    op.name[70] = 0;
    op.u &= ~1u;
    break;
  default:
    snprintf(op.name, sizeof op.name, "el_%u", below(1000));
    op.u &= ~1u;
  }
  return op;
}

static UILayoutElement *E(const World *w, int i) {
  return i < 0 || i >= w->ne ? NULL : w->el[i];
}

static void remove_from_world(World *w, UILayoutElement *e) {
  for (uint32_t k = 0; k < e->child_count; k++)
    remove_from_world(w, e->children[k]);
  int i = elem_index(w, e);
  if (i >= 0) {
    for (int j = i; j < w->ne - 1; j++)
      w->el[j] = w->el[j + 1];
    w->ne--;
  }
}

static void store_rect(unsigned long long *ret, UIRect r) {
  ret[0] = fbits(r.x);
  ret[1] = fbits(r.y);
  ret[2] = fbits(r.width);
  ret[3] = fbits(r.height);
}

static unsigned long long nanfix(float f) {
  return isnan(f) ? 0x7fc00000u : fbits(f);
}

/* Applies op to w; return values go to ret[0..5] (floats by bits). */
static void apply(World *w, const Op *op, unsigned long long *ret) {
  const Api *A = w->api;
  UILayoutElement *a = E(w, op->a), *b = E(w, op->b);
  UIRect rect = {op->f[0], op->f[1], op->f[2], op->f[3]};
  for (int i = 0; i < 6; i++)
    ret[i] = 0;
  free(w->out);
  g_parity_fake_clock = (unsigned long)op->clock_base;
  capture_begin();
  switch (op->kind) {
  case OP_CREATE:
    if (w->ne < MAXE) {
      UILayoutElement *e =
          A->ui_layout_element_create((op->u & 1u) ? NULL : op->name);
      w->el[w->ne++] = e;
    }
    break;
  case OP_DESTROY:
    if (a && !a->parent) {
      if (w->g->root && is_ancestor(w, a, w->g->root))
        w->g->root = NULL;
      remove_from_world(w, a);
      A->ui_layout_element_destroy(a);
    }
    break;
  case OP_ADD_CHILD:
    if (a && b && !b->parent && !is_ancestor(w, b, a))
      A->ui_layout_element_add_child(a, b);
    else if (op->u % 7 == 0)
      A->ui_layout_element_add_child(NULL, b); /* NULL parent */
    break;
  case OP_REMOVE_CHILD:
    if (a && a->child_count && op->u % 3 != 0)
      b = a->children[op->v % a->child_count];
    A->ui_layout_element_remove_child(a, b);
    break;
  case OP_SET_FIELD:
    if (a) {
      float v = op->f[4];
      switch (op->v % 21) {
      case 0: a->margin.top = v; break;
      case 1: a->margin.right = v; break;
      case 2: a->margin.bottom = v; break;
      case 3: a->margin.left = v; break;
      case 4: a->padding.top = v; break;
      case 5: a->padding.right = v; break;
      case 6: a->padding.bottom = v; break;
      case 7: a->padding.left = v; break;
      case 8: a->border.top = v; break;
      case 9: a->border.right = v; break;
      case 10: a->border.bottom = v; break;
      case 11: a->border.left = v; break;
      case 12: a->box_sizing = (BoxSizing)(op->u % 4); break;
      case 13: a->min_width = v; break;
      case 14: a->max_width = v; break;
      case 15: a->min_height = v; break;
      case 16: a->max_height = v; break;
      case 17: a->preferred_width = (op->u & 2) ? -1.0f : v; break;
      case 18: a->preferred_height = (op->u & 2) ? -1.0f : v; break;
      case 19: a->measure_result.desired_width = v; break;
      default: a->measure_result.desired_height = v; break;
      }
    }
    break;
  case OP_SET_ANCHOR_PRESET:
    A->ui_element_set_anchor_preset(a, (AnchorPreset)(op->v % 15));
    break;
  case OP_SET_ANCHOR: {
    UIAnchor an = {op->f[0], op->f[1], op->f[2], op->f[3], op->f[4], op->f[5]};
    if (op->u & 2) { /* mostly normalized anchors */
      an.min_x = (float)(op->v % 3) * 0.5f;
      an.max_x = (float)((op->v / 3) % 3) * 0.5f;
      an.min_y = (float)((op->v / 9) % 3) * 0.5f;
      an.max_y = (float)((op->v / 27) % 3) * 0.5f;
    }
    A->ui_element_set_anchor(a, an);
    break;
  }
  case OP_SET_DOCK:
    A->ui_element_set_dock(a, (DockMode)(op->v % 8));
    break;
  case OP_SET_ROOT:
    w->g->root = (a && !a->parent) ? a : NULL;
    break;
  case OP_VIEWPORT:
    if (op->u & 2)
      A->ui_layout_engine_set_viewport(w->g, w->g->viewport_width,
                                       w->g->viewport_height);
    else
      A->ui_layout_engine_set_viewport(op->u % 11 ? w->g : NULL,
                                       (float)(op->v % 3000), op->f[5]);
    break;
  case OP_DPI:
    A->ui_layout_engine_set_dpi_scale(op->u % 11 ? w->g : NULL,
                                      (op->u & 2) ? op->f[5]
                                                  : 0.5f * (1 + op->v % 4));
    break;
  case OP_ADD_BREAKPOINT: {
    UIBreakpoint bp;
    memset(&bp, 0, sizeof bp);
    bp.type = (BreakpointType)(op->v % 5);
    bp.min_width = (op->u & 2) ? op->f[0] : (float)(op->v % 2000);
    bp.max_width = (op->u & 2) ? op->f[1] : bp.min_width + (float)(op->u % 900);
    bp.scale_factor = op->f[2];
    snprintf(bp.name, sizeof bp.name, "bp%u", op->v % 100);
    A->ui_layout_engine_add_breakpoint(op->u % 13 ? w->g : NULL, bp);
    break;
  }
  case OP_GET_BREAKPOINT: {
    UIBreakpoint *p =
        A->ui_layout_engine_get_active_breakpoint(op->u % 11 ? w->g : NULL);
    ret[0] = p ? (unsigned long long)(p - w->g->breakpoints) : ~0ull;
    break;
  }
  case OP_UPDATE_BREAKPOINT:
    if (op->u & 2)
      w->g->viewport_width = (float)(op->v % 3000);
    A->ui_layout_engine_update_breakpoint(op->u % 11 ? w->g : NULL);
    break;
  case OP_MEASURE:
    A->ui_layout_measure(op->u % 17 ? w->g : NULL,
                         (op->u & 4) && w->g->root ? w->g->root : a,
                         op->f[0], op->f[1]);
    break;
  case OP_ARRANGE:
    A->ui_layout_arrange(op->u % 17 ? w->g : NULL,
                         (op->u & 4) && w->g->root ? w->g->root : a, rect);
    break;
  case OP_ARRANGE_CHILDREN:
    A->ui_element_arrange_children(a, rect);
    break;
  case OP_DESIRED: {
    UILayoutMeasureResult m =
        A->ui_element_compute_desired_size(a, op->f[0], op->f[1]);
    ret[0] = nanfix(m.desired_width);
    ret[1] = nanfix(m.desired_height);
    ret[2] = nanfix(m.baseline_offset);
    ret[3] = m.is_cached;
    ret[4] = m.cache_frame;
    break;
  }
  case OP_INVALIDATE:
    A->ui_layout_invalidate(a);
    break;
  case OP_BOX: {
    UISize s = {op->f[0], op->f[1]}, r;
    switch (op->v % 5) {
    case 0: r = A->ui_calculate_content_size(a, s); break;
    case 1: r = A->ui_calculate_border_box_size(a, s); break;
    case 2: r = A->ui_apply_box_sizing(a, s.width, s.height); break;
    case 3:
      r.width = A->ui_get_horizontal_spacing(a);
      r.height = A->ui_get_vertical_spacing(a);
      break;
    default: r = A->ui_clamp_size(a, s); break;
    }
    ret[0] = nanfix(r.width);
    ret[1] = nanfix(r.height);
    break;
  }
  case OP_ANCHOR_LAYOUT: {
    UIRect r = A->ui_element_apply_anchor_layout(a, rect);
    store_rect(ret, r);
    for (int i = 0; i < 4; i++)
      if ((ret[i] & 0x7fffffffu) > 0x7f800000u)
        ret[i] = 0x7fc00000u;
    break;
  }
  case OP_DOCK_LAYOUT: {
    UIRect r = A->ui_element_apply_dock_layout(a, rect);
    store_rect(ret, r);
    for (int i = 0; i < 4; i++)
      if ((ret[i] & 0x7fffffffu) > 0x7f800000u)
        ret[i] = 0x7fc00000u;
    break;
  }
  case OP_PRESET_CONFIG: {
    UIAnchor an = A->ui_get_anchor_preset_config((AnchorPreset)(op->v % 16));
    ret[0] = fbits(an.min_x);
    ret[1] = fbits(an.max_x);
    ret[2] = fbits(an.min_y);
    ret[3] = fbits(an.max_y);
    ret[4] = fbits(an.offset_x);
    ret[5] = fbits(an.offset_y);
    break;
  }
  case OP_CLAMP: {
    UISize s = A->ui_clamp_size(a, (UISize){op->f[0], op->f[1]});
    ret[0] = nanfix(s.width);
    ret[1] = nanfix(s.height);
    break;
  }
  case OP_NEEDS_LAYOUT:
    ret[0] = A->ui_element_needs_layout(a);
    break;
  case OP_CLEAR_CACHE:
    A->ui_layout_clear_measure_cache(op->u % 11 ? w->g : NULL);
    break;
  case OP_TOGGLES: {
    UILayoutEngine *g = op->u % 13 ? w->g : NULL;
    bool on = (op->u & 2) != 0;
    switch (op->v % 3) {
    case 0: A->ui_layout_engine_set_caching(g, on); break;
    case 1: A->ui_layout_engine_set_profiling(g, on); break;
    default: A->ui_layout_engine_set_debug(g, on || op->v % 5 == 0); break;
    }
    break;
  }
  case OP_FRAME:
    w->g->current_frame += 1 + op->v % 2;
    break;
  case OP_STATS: {
    uint32_t mp = 0xAAAA, ap = 0xAAAA, hits = 0xAAAA, miss = 0xAAAA;
    float am = -7.0f, aa = -7.0f;
    uint32_t m = op->v;
    A->ui_layout_engine_get_stats(op->u % 13 ? w->g : NULL,
                                  m & 1 ? &mp : NULL, m & 2 ? &ap : NULL,
                                  m & 4 ? &am : NULL, m & 8 ? &aa : NULL,
                                  m & 16 ? &hits : NULL, m & 32 ? &miss : NULL);
    ret[0] = mp;
    ret[1] = ap;
    ret[2] = nanfix(am);
    ret[3] = nanfix(aa);
    ret[4] = hits;
    ret[5] = miss;
    break;
  }
  case OP_PRINT_TREE:
    A->ui_layout_print_tree(a, (int)(op->v % 5) - 1);
    break;
  case OP_PRINT_ELEMENT:
    A->ui_layout_print_element(a);
    break;
  }
  w->out = capture_end();
}

/* ------------------------------------------------------------ once checks */

static void once_checks(void) {
  g_seed = -1;
  g_step = -1;
  g_op = "null";
  for (int side = 0; side < 2; side++) {
    const Api *A = side ? &R_API : &C_API;
    UIRect r = {1, 2, 3, 4};
    UISize s = {5, 6};
    UIAnchor an = {0};
    UIBreakpoint bp;
    memset(&bp, 0, sizeof bp);
    capture_begin();
    A->ui_layout_engine_destroy(NULL);
    A->ui_layout_engine_set_viewport(NULL, 1, 2);
    A->ui_layout_engine_set_dpi_scale(NULL, 2);
    A->ui_layout_element_destroy(NULL);
    A->ui_layout_element_add_child(NULL, NULL);
    A->ui_layout_element_remove_child(NULL, NULL);
    A->ui_layout_measure(NULL, NULL, 1, 2);
    A->ui_layout_arrange(NULL, NULL, r);
    A->ui_element_arrange_children(NULL, r);
    A->ui_layout_invalidate(NULL);
    A->ui_element_set_anchor_preset(NULL, ANCHOR_STRETCH_BOTH);
    A->ui_element_set_anchor(NULL, an);
    A->ui_element_set_dock(NULL, DOCK_FILL);
    A->ui_layout_engine_add_breakpoint(NULL, bp);
    A->ui_layout_engine_update_breakpoint(NULL);
    A->ui_layout_clear_measure_cache(NULL);
    A->ui_layout_engine_set_caching(NULL, false);
    A->ui_layout_engine_set_profiling(NULL, true);
    A->ui_layout_engine_set_debug(NULL, true);
    A->ui_layout_engine_get_stats(NULL, NULL, NULL, NULL, NULL, NULL, NULL);
    A->ui_layout_print_tree(NULL, 3);
    A->ui_layout_print_element(NULL);
    char *o = capture_end();
    same_str(o, "", "null print");
    free(o);
    UILayoutMeasureResult m = A->ui_element_compute_desired_size(NULL, 1, 2);
    same_measure(m, (UILayoutMeasureResult){0}, "null desired");
    same_size(A->ui_calculate_content_size(NULL, s), (UISize){0, 0},
              "null content");
    same_size(A->ui_calculate_border_box_size(NULL, s), s, "null border");
    same_f32(A->ui_get_horizontal_spacing(NULL), 0, "null hs");
    same_f32(A->ui_get_vertical_spacing(NULL), 0, "null vs");
    same_size(A->ui_apply_box_sizing(NULL, 7, 8), (UISize){7, 8}, "null box");
    same_rect(A->ui_element_apply_anchor_layout(NULL, r), (UIRect){0},
              "null anchor");
    same_rect(A->ui_element_apply_dock_layout(NULL, r), (UIRect){0},
              "null dock");
    same_u64(A->ui_layout_engine_get_active_breakpoint(NULL) == NULL, 1,
             "null bp");
    same_size(A->ui_clamp_size(NULL, s), s, "null clamp");
    same_u64(A->ui_element_needs_layout(NULL), 0, "null needs");
  }

  /* Cross-destroy: each side frees a populated engine and tree of the other.
   * Both sides create the same objects, so the id counters stay in step. */
  g_op = "cross_destroy";
  UILayoutEngine *g[2];
  UILayoutElement *t[2];
  for (int side = 0; side < 2; side++) {
    const Api *mk = side ? &R_API : &C_API;
    g[side] = mk->ui_layout_engine_create(100, 50);
    for (int k = 0; k < 10; k++) {
      UIBreakpoint bp;
      memset(&bp, 0, sizeof bp);
      bp.max_width = (float)k * 100;
      mk->ui_layout_engine_add_breakpoint(g[side], bp);
    }
    t[side] = mk->ui_layout_element_create("tree");
    for (int k = 0; k < 6; k++)
      mk->ui_layout_element_add_child(t[side],
                                      mk->ui_layout_element_create(NULL));
    g[side]->root = mk->ui_layout_element_create("root");
    mk->ui_layout_element_add_child(g[side]->root,
                                    mk->ui_layout_element_create("kid"));
  }
  same_u64(g[0]->id, g[1]->id, "cross engine id");
  same_u64(t[0]->id, t[1]->id, "cross tree id");
  same_u64(g[0]->breakpoint_capacity, g[1]->breakpoint_capacity, "cross cap");
  same_u64(t[0]->child_capacity, t[1]->child_capacity, "cross child cap");
  for (int side = 0; side < 2; side++) {
    const Api *rm = side ? &C_API : &R_API;
    rm->ui_layout_element_destroy(t[side]);
    rm->ui_layout_engine_destroy(g[side]);
    g_checks++;
  }
}

/* ------------------------------------------------------------------ main */

int main(void) {
  const char *tmp = getenv("TMPDIR");
  if (!tmp)
    tmp = getenv("TEMP");
  if (!tmp)
    tmp = ".";
  snprintf(g_cap_path, sizeof g_cap_path, "%s/ui_layout_engine_parity_%ld.out",
           tmp, (long)rand());
  setvbuf(stdout, NULL, _IOFBF, 1 << 16);

  once_checks();

  for (g_seed = 0; g_seed < SEEDS; g_seed++) {
    g_rng = 0x9E3779B97F4A7C15ull ^
            ((uint64_t)(g_seed + 1) * 0xD1B54A32D192ED03ull);
    World wc = {&C_API, NULL, {0}, 0, NULL}, wr = {&R_API, NULL, {0}, 0, NULL};
    g_step = -1;
    g_op = "create";
    float vw = (float)below(3000), vh = (float)below(2000);
    wc.g = C_API.ui_layout_engine_create(vw, vh);
    wr.g = R_API.ui_layout_engine_create(vw, vh);
    if (below(3) == 0) {
      C_API.ui_layout_engine_set_profiling(wc.g, true);
      R_API.ui_layout_engine_set_profiling(wr.g, true);
    }
    cmp_world(&wc, &wr);
    for (g_step = 0; g_step < OPS; g_step++) {
      Op op = draw(&wc);
      g_op = OP_NAMES[op.kind];
      unsigned long long rc[6], rr[6];
      apply(&wc, &op, rc);
      apply(&wr, &op, rr);
      for (int i = 0; i < 6; i++)
        same_u64(rc[i], rr[i], "return");
      same_str(wc.out, wr.out, "stdout");
      cmp_world(&wc, &wr);
    }
    free(wc.out);
    free(wr.out);
    /* Free everything: detach the root, destroy every top-level tree. */
    World *ws[2] = {&wc, &wr};
    for (int s = 0; s < 2; s++) {
      World *w = ws[s];
      w->g->root = NULL;
      for (int i = 0; i < w->ne; i++)
        if (!w->el[i]->parent) {
          UILayoutElement *e = w->el[i];
          remove_from_world(w, e);
          w->api->ui_layout_element_destroy(e);
          i = -1;
        }
      w->api->ui_layout_engine_destroy(w->g);
    }
  }
  remove(g_cap_path);

  printf("ui_layout_engine parity: %lu checks, %lu mismatches (%d seeds x %d "
         "ops)\n",
         g_checks, g_mismatches, SEEDS, OPS);
  if (g_mismatches && !PARITY_REPORT_ONLY)
    return 1;
  return 0;
}
