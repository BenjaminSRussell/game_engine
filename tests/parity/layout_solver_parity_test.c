/*
 * layout_solver_parity_test.c
 *
 * Runs the original C layout solver (src/engine/ui/layout/layout_solver.c,
 * built with its exported names renamed to c_ref_*) and the Rust port
 * (rust/engine_ui_layout_solver, exporting the original names) side by side.
 *
 * The solver calls the flexbox and grid layouts and the invalidation system,
 * which are still C. Those sources are compiled once, un-renamed, and both
 * sides call the same objects. This driver supplies get_time_nanos (a
 * deterministic clock reset to the same state before each side runs) and
 * unified_logger_log (records level, category and the formatted message).
 *
 * Per seed the driver builds two identical element trees from the same random
 * stream: flex containers, grid containers, plain leaves, constraint leaves
 * and leaves with an out-of-range layout type, hidden elements, duplicate ids,
 * a NULL root name, deep chains and wide trees (enough unique ids to make the
 * invalidation cache evict). Sizes, margins, paddings and available sizes are
 * drawn from a pool with zero, -0, negatives, denormals, huge values,
 * FLT_MAX, infinities and NaN. Then the same random operations run on both:
 * solve (root or a subtree), update, reset stats, debug on/off, attach or
 * detach an invalidation system, re-dirty containers, toggle visibility,
 * change the root size, toggle the flexbox/grid profiling clocks.
 *
 * After every operation the driver compares, floats by bits (two NaNs count
 * as equal whatever their payload):
 *  - the solver struct and layout_solver_get_stats;
 *  - every element: layout result (position, size, visible, baseline,
 *    computed rect), dirty and measured flags, and for containers the
 *    needs_layout flag, available size, iteration count, time and profiling
 *    stats;
 *  - the invalidation system: element ids, generations, last layout times,
 *    every cache level's counters and entries, and the global counters;
 *  - the log lines the operation produced, and the clock's call count.
 *
 * NULL handling (NULL solver or root for every function), the zeroed state
 * after create, and destroying a solver allocated by the other side are
 * checked once at start.
 *
 * Not compared: a NULL entry inside a children array. C crashes on it (it
 * reads the child's size before its NULL check); the Rust port skips it.
 */

#include "ui/layout/layout_solver.h"
#include "ui/layout/flexbox_layout.h"
#include "ui/layout/grid_layout.h"
#include "ui/layout/layout_invalidation.h"
#include "core/logging/unified_logger.h"

#include <float.h>
#include <math.h>
#include <stdarg.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifndef PARITY_REPORT_ONLY
#define PARITY_REPORT_ONLY 0
#endif

LayoutSolver *c_ref_layout_solver_create(void);
void c_ref_layout_solver_destroy(LayoutSolver *);
void c_ref_layout_solver_set_invalidation_system(LayoutSolver *,
                                                 LayoutInvalidationSystem *);
void c_ref_layout_solver_set_debug(LayoutSolver *, bool);
void c_ref_layout_solver_solve(LayoutSolver *, UIElement *, float, float);
void c_ref_layout_solver_update(LayoutSolver *, UIElement *);
void c_ref_layout_solver_reset_stats(LayoutSolver *);
LayoutSolverStats c_ref_layout_solver_get_stats(const LayoutSolver *);

#define SEEDS 400
#define OPS 24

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

/* ------------------------------------------------------ clock and logger */

static uint64_t g_clock, g_clock_rng;
static unsigned long g_clock_calls;

uint64_t get_time_nanos(void) {
  g_clock_calls++;
  uint64_t now = g_clock;
  g_clock_rng ^= g_clock_rng << 13;
  g_clock_rng ^= g_clock_rng >> 7;
  g_clock_rng ^= g_clock_rng << 17;
  uint32_t r = (uint32_t)(g_clock_rng >> 20);
  switch (r % 6) {
  case 0: g_clock += r % 1000; break;                      /* tiny */
  case 1: g_clock += 1000000ull + r; break;                /* ~1 ms */
  case 2: g_clock += (uint64_t)r * 4099ull; break;         /* > 2^24, rounds */
  case 3: g_clock += ((uint64_t)r << 28) | 0x5a5aull; break; /* huge */
  case 4: g_clock -= 1 + r % 5000; break;                  /* backwards: wraps */
  default: break;                                          /* no change */
  }
  return now;
}

static void clock_reset(uint64_t seed) {
  g_clock = seed * 0x9e3779b97f4a7c15ull;
  g_clock_rng = seed | 1;
  g_clock_calls = 0;
}

typedef struct {
  int level, category;
  char msg[160];
} LogLine;

typedef struct {
  LogLine *lines;
  size_t count, cap;
} Log;

static Log g_logs[2];
static Log *g_log = &g_logs[0];

void unified_logger_log(LogLevel level, LogCategory category, const char *file,
                        int line, const char *function, const char *format,
                        ...) {
  (void)file;
  (void)line;
  (void)function;
  if (g_log->count == g_log->cap) {
    g_log->cap = g_log->cap ? g_log->cap * 2 : 256;
    g_log->lines = realloc(g_log->lines, g_log->cap * sizeof(LogLine));
  }
  LogLine *l = &g_log->lines[g_log->count++];
  l->level = (int)level;
  l->category = (int)category;
  va_list ap;
  va_start(ap, format);
  vsnprintf(l->msg, sizeof l->msg, format, ap);
  va_end(ap);
}

static void compare_logs(void) {
  Log *c = &g_logs[0], *r = &g_logs[1];
  same_u64(c->count, r->count, "log line count");
  size_t n = c->count < r->count ? c->count : r->count;
  for (size_t i = 0; i < n; i++) {
    same_u64(c->lines[i].level, r->lines[i].level, "log level");
    same_u64(c->lines[i].category, r->lines[i].category, "log category");
    g_checks++;
    if (strcmp(c->lines[i].msg, r->lines[i].msg) != 0) {
      g_mismatches++;
      if (g_mismatches <= 40)
        printf("MISMATCH seed %d step %d (%s) log text: C \"%s\", Rust \"%s\"\n",
               g_seed, g_step, g_op, c->lines[i].msg, r->lines[i].msg);
    }
  }
  c->count = r->count = 0;
}

/* --------------------------------------------------------------- values */

static float pick_float(void) {
  switch (below(16)) {
  case 0: return 0.0f;
  case 1: return -0.0f;
  case 2: return -(float)below(500) - 0.5f;
  case 3: return 1e-40f; /* denormal */
  case 4: return 1e30f;
  case 5: return FLT_MAX;
  case 6: return INFINITY;
  case 7: return -INFINITY;
  case 8: return NAN;
  default: return (float)below(100000) / 128.0f;
  }
}

/* Mostly ordinary sizes, sometimes an edge value. */
static float pick_size(void) {
  if (below(5) == 0)
    return pick_float();
  return (float)below(40000) / 64.0f;
}

static float pick_small(void) {
  if (below(8) == 0)
    return pick_float();
  return (float)below(800) / 32.0f;
}

static BoxEdges pick_edges(void) {
  BoxEdges e = {0};
  if (below(2)) {
    e.top = pick_small();
    e.right = pick_small();
    e.bottom = pick_small();
    e.left = pick_small();
  }
  return e;
}

/* ----------------------------------------------------------------- trees */

enum { K_LEAF, K_FLEX, K_GRID, K_CONSTRAINT, K_ODD };

typedef struct {
  UIElement *el;
  int kind;
} Node;

typedef struct {
  Node *nodes;
  uint32_t count, cap;
} Tree;

static void tree_add(Tree *t, UIElement *el, int kind) {
  if (t->count == t->cap) {
    t->cap = t->cap ? t->cap * 2 : 64;
    t->nodes = realloc(t->nodes, t->cap * sizeof(Node));
  }
  t->nodes[t->count].el = el;
  t->nodes[t->count].kind = kind;
  t->count++;
}

static GridTrack pick_track(void) {
  switch (below(6)) {
  case 0: return grid_track_fixed(pick_size());
  case 1: return grid_track_percent((float)below(120));
  case 2: return grid_track_fraction((float)(1 + below(4)));
  case 3: return grid_track_auto();
  case 4: return grid_track_min_max(pick_small(), pick_size());
  default: return grid_track_fixed((float)below(200));
  }
}

static UIElement *make_node(Tree *t, int kind) {
  char name[32];
  snprintf(name, sizeof name, "n%u", t->count);
  UIElement *el;
  if (kind == K_FLEX) {
    FlexboxContainer *f = flexbox_container_create(name);
    f->config.direction = (FlexDirection)below(4);
    f->config.justify_content = (JustifyContent)below(6);
    f->config.align_items = (AlignItems)below(5);
    f->config.align_content = (AlignContent)below(6);
    f->config.wrap = (FlexWrap)below(3);
    f->config.padding = pick_edges();
    el = &f->base;
  } else if (kind == K_GRID) {
    GridContainer *g = grid_container_create(name);
    GridTrack tracks[5];
    uint32_t nc = below(5), nr = below(5);
    for (uint32_t i = 0; i < nc; i++)
      tracks[i] = pick_track();
    if (nc)
      grid_set_columns(g, tracks, nc);
    for (uint32_t i = 0; i < nr; i++)
      tracks[i] = pick_track();
    if (nr)
      grid_set_rows(g, tracks, nr);
    g->config.column_gap = pick_small();
    g->config.row_gap = pick_small();
    g->config.padding = pick_edges();
    el = &g->base;
  } else {
    el = ui_element_create(name);
    if (kind == K_CONSTRAINT)
      el->layout_type = LAYOUT_TYPE_CONSTRAINT;
    else if (kind == K_ODD)
      el->layout_type = (LayoutType)(4 + below(1000));
  }
  /* ids come from the pointer in C; make them deterministic, with repeats. */
  el->id = below(10) == 0 ? below(8) : 100 + t->count;
  el->visible = below(12) != 0;
  el->preferred_size.width = pick_size();
  el->preferred_size.height = pick_size();
  if (below(4) == 0) {
    el->min_size.width = pick_small();
    el->min_size.height = pick_small();
  }
  if (below(4) == 0) {
    el->max_size.width = pick_size();
    el->max_size.height = pick_size();
  }
  el->margin = pick_edges();
  el->flex_item.grow = below(3) ? 0.0f : (float)below(4);
  el->flex_item.shrink = below(3) ? 1.0f : pick_small();
  el->flex_item.basis = below(3) ? -1.0f : pick_size();
  el->flex_item.align_self = (AlignSelf)below(6);
  /* Grid placement: auto, line (never negative: C reads before the grid
   * then) or span 1..3. */
  for (int axis = 0; axis < 2; axis++) {
    GridPositionType *type = axis ? &el->grid_item.row_position_type
                                  : &el->grid_item.column_position_type;
    int32_t *v = axis ? &el->grid_item.row_position.line
                      : &el->grid_item.column_position.line;
    switch (below(3)) {
    case 0: *type = GRID_POSITION_AUTO; break;
    case 1: *type = GRID_POSITION_LINE; *v = (int32_t)below(6); break;
    default: *type = GRID_POSITION_SPAN; *v = 1 + (int32_t)below(3); break;
    }
  }
  /* Some leaves carry a preset layout size (their parent may not lay them
   * out, e.g. under a constraint or odd-typed parent). */
  if (below(3) == 0) {
    el->layout.size.width = pick_size();
    el->layout.size.height = pick_size();
    el->layout.position.x = pick_small();
    el->layout.position.y = pick_small();
  }
  tree_add(t, el, kind);
  return el;
}

static void attach(UIElement *parent, int pkind, UIElement *child) {
  if (pkind == K_FLEX) {
    flexbox_add_child((FlexboxContainer *)parent, child);
  } else if (pkind == K_GRID) {
    grid_add_child((GridContainer *)parent, child);
  } else {
    if (parent->child_count == parent->child_capacity) {
      parent->child_capacity = parent->child_capacity ? parent->child_capacity * 2 : 4;
      parent->children =
          realloc(parent->children, parent->child_capacity * sizeof(UIElement *));
    }
    parent->children[parent->child_count++] = child;
    child->parent = parent;
  }
}

static int pick_kind(void) {
  uint32_t r = below(20);
  if (r < 8) return K_LEAF;
  if (r < 13) return K_FLEX;
  if (r < 17) return K_GRID;
  if (r < 19) return K_CONSTRAINT;
  return K_ODD;
}

static void grow(Tree *t, UIElement *parent, int pkind, int depth,
                 uint32_t budget) {
  uint32_t kids = depth > 6 ? below(2) : below(6);
  for (uint32_t i = 0; i < kids && t->count < budget; i++) {
    int kind = pick_kind();
    UIElement *c = make_node(t, kind);
    attach(parent, pkind, c);
    if (kind != K_LEAF || below(4) == 0)
      grow(t, c, kind, depth + 1, budget);
  }
}

/* Same random stream in, same tree out. */
static void build_tree(Tree *t, uint64_t seed) {
  g_rng = seed;
  int shape = (int)below(6);
  int root_kind = below(3) ? (below(2) ? K_FLEX : K_GRID) : pick_kind();
  UIElement *root = make_node(t, root_kind);
  root->visible = below(16) != 0;
  if (below(5) == 0) {
    free(root->name);
    root->name = NULL;
  }
  if (shape == 0) {
    /* Deep chain of containers. */
    UIElement *p = root;
    int pk = root_kind;
    uint32_t depth = 50 + below(250);
    for (uint32_t d = 0; d < depth; d++) {
      int kind = below(2) ? K_FLEX : (below(2) ? K_GRID : K_LEAF);
      UIElement *c = make_node(t, kind);
      c->visible = true;
      attach(p, pk, c);
      if (below(4) == 0)
        attach(p, pk, make_node(t, K_LEAF));
      p = c;
      pk = kind;
    }
  } else if (shape == 1) {
    /* Wide: more unique ids than the cache's 128 initial slots. */
    uint32_t n = 130 + below(120);
    for (uint32_t i = 0; i < n; i++) {
      UIElement *c = make_node(t, below(4) ? K_LEAF : K_FLEX);
      c->id = 1000 + i;
      c->visible = true;
      attach(root, root_kind, c);
    }
  } else {
    grow(t, root, root_kind, 0, 40 + below(160));
  }
}

static void free_tree(Tree *t) {
  for (uint32_t i = 0; i < t->count; i++) {
    UIElement *el = t->nodes[i].el;
    free(el->children);
    free(el->name);
    if (t->nodes[i].kind == K_GRID) {
      GridContainer *g = (GridContainer *)el;
      free(g->config.columns);
      free(g->config.rows);
      free(g->layout.cells);
    }
    free(el);
  }
  free(t->nodes);
  memset(t, 0, sizeof *t);
}

/* ------------------------------------------------------------- compares */

static void compare_stats(const LayoutPerformanceStats *c,
                          const LayoutPerformanceStats *r) {
  same_u64(c->total_layout_count, r->total_layout_count, "prof count");
  same_u64(c->total_layout_time_ns, r->total_layout_time_ns, "prof total ns");
  same_u64(c->last_layout_time_ns, r->last_layout_time_ns, "prof last ns");
  same_u64(c->max_layout_time_ns, r->max_layout_time_ns, "prof max ns");
  same_u64(c->min_layout_time_ns, r->min_layout_time_ns, "prof min ns");
  same_u64(c->avg_layout_time_ns, r->avg_layout_time_ns, "prof avg ns");
  same_u64(c->measure_time_ns, r->measure_time_ns, "prof measure ns");
  same_u64(c->arrange_time_ns, r->arrange_time_ns, "prof arrange ns");
}

static void compare_trees(const Tree *c, const Tree *r) {
  same_u64(c->count, r->count, "node count");
  for (uint32_t i = 0; i < c->count && i < r->count; i++) {
    const UIElement *a = c->nodes[i].el, *b = r->nodes[i].el;
    same_f32(a->layout.position.x, b->layout.position.x, "position.x");
    same_f32(a->layout.position.y, b->layout.position.y, "position.y");
    same_f32(a->layout.size.width, b->layout.size.width, "size.width");
    same_f32(a->layout.size.height, b->layout.size.height, "size.height");
    same_u64(a->layout.visible, b->layout.visible, "layout.visible");
    same_f32(a->layout.baseline_offset, b->layout.baseline_offset, "baseline");
    same_f32(a->layout.computed_x, b->layout.computed_x, "computed_x");
    same_f32(a->layout.computed_y, b->layout.computed_y, "computed_y");
    same_f32(a->layout.computed_width, b->layout.computed_width, "computed_w");
    same_f32(a->layout.computed_height, b->layout.computed_height, "computed_h");
    same_u64(a->dirty, b->dirty, "dirty");
    same_u64(a->measured, b->measured, "measured");
    same_u64(a->visible, b->visible, "visible");
    if (c->nodes[i].kind == K_FLEX) {
      const FlexboxContainer *fa = (const FlexboxContainer *)a;
      const FlexboxContainer *fb = (const FlexboxContainer *)b;
      same_u64(fa->needs_layout, fb->needs_layout, "flex needs_layout");
      same_f32(fa->available_width, fb->available_width, "flex avail w");
      same_f32(fa->available_height, fb->available_height, "flex avail h");
      same_u64(fa->layout_iterations, fb->layout_iterations, "flex iterations");
      same_f32(fa->layout_time_ms, fb->layout_time_ms, "flex time");
      compare_stats(&fa->stats, &fb->stats);
    } else if (c->nodes[i].kind == K_GRID) {
      const GridContainer *ga = (const GridContainer *)a;
      const GridContainer *gb = (const GridContainer *)b;
      same_u64(ga->needs_layout, gb->needs_layout, "grid needs_layout");
      same_f32(ga->available_width, gb->available_width, "grid avail w");
      same_f32(ga->available_height, gb->available_height, "grid avail h");
      same_u64(ga->layout_iterations, gb->layout_iterations, "grid iterations");
      same_f32(ga->layout_time_ms, gb->layout_time_ms, "grid time");
      compare_stats(&ga->stats, &gb->stats);
    }
  }
}

static void compare_solvers(const LayoutSolver *c, const LayoutSolver *r,
                            const LayoutInvalidationSystem *cinv,
                            const LayoutInvalidationSystem *rinv) {
  same_u64(c->invalidation_system == cinv, r->invalidation_system == rinv,
           "invalidation system attached");
  same_u64(c->invalidation_system == NULL, r->invalidation_system == NULL,
           "invalidation system NULL");
  same_u64(c->debug_mode, r->debug_mode, "debug_mode");
  same_u64(c->stats.total_elements_processed, r->stats.total_elements_processed,
           "elements processed");
  same_u64(c->stats.total_layouts_computed, r->stats.total_layouts_computed,
           "layouts computed");
  same_u64(c->stats.cache_hits, r->stats.cache_hits, "cache hits");
  same_f32(c->stats.total_time_ms, r->stats.total_time_ms, "total_time_ms");
  LayoutSolverStats sc = c_ref_layout_solver_get_stats(c);
  LayoutSolverStats sr = layout_solver_get_stats(r);
  same_u64(sc.total_elements_processed, sr.total_elements_processed,
           "get_stats elements");
  same_u64(sc.total_layouts_computed, sr.total_layouts_computed,
           "get_stats layouts");
  same_u64(sc.cache_hits, sr.cache_hits, "get_stats cache hits");
  same_f32(sc.total_time_ms, sr.total_time_ms, "get_stats time");
  same_f32(sr.total_time_ms, r->stats.total_time_ms, "get_stats copy (Rust)");
}

static void compare_inv(const LayoutInvalidationSystem *c,
                        const LayoutInvalidationSystem *r) {
  same_u64(c->element_count, r->element_count, "inv element_count");
  same_u64(c->element_capacity, r->element_capacity, "inv element_capacity");
  for (uint32_t i = 0; i < c->element_count && i < r->element_count; i++) {
    same_u64(c->element_ids[i], r->element_ids[i], "inv element id");
    same_u64(c->element_generations[i], r->element_generations[i],
             "inv element generation");
    same_u64(c->element_last_layout_time[i], r->element_last_layout_time[i],
             "inv element last layout time");
  }
  for (int lv = 0; lv <= CACHE_LEVEL_FULL; lv++) {
    const LayoutCacheLevel *a = &c->cache_levels[lv], *b = &r->cache_levels[lv];
    same_u64(a->entry_count, b->entry_count, "cache entry_count");
    same_u64(a->entry_capacity, b->entry_capacity, "cache entry_capacity");
    same_u64(a->hit_count, b->hit_count, "cache hits");
    same_u64(a->miss_count, b->miss_count, "cache misses");
    same_f32(a->hit_rate, b->hit_rate, "cache hit_rate");
    for (uint32_t i = 0; i < a->entry_count && i < b->entry_count; i++) {
      const LayoutCacheEntry *x = &a->entries[i], *y = &b->entries[i];
      same_u64(x->element_id, y->element_id, "cache entry id");
      same_u64(x->cache_generation, y->cache_generation, "cache entry gen");
      same_u64(x->element_generation, y->element_generation,
               "cache entry element gen");
      same_f32(x->x, y->x, "cache entry x");
      same_f32(x->y, y->y, "cache entry y");
      same_f32(x->width, y->width, "cache entry width");
      same_f32(x->height, y->height, "cache entry height");
      same_u64(x->is_valid, y->is_valid, "cache entry valid");
      same_u64(x->last_access_timestamp, y->last_access_timestamp,
               "cache entry timestamp");
      same_u64(x->access_count, y->access_count, "cache entry access count");
    }
  }
  same_u64(c->current_generation, r->current_generation, "inv generation");
  same_u64(c->current_timestamp, r->current_timestamp, "inv timestamp");
  same_u64(c->frame_counter, r->frame_counter, "inv frame counter");
  same_u64(c->total_invalidations, r->total_invalidations, "inv invalidations");
  same_u64(c->total_layout_solves, r->total_layout_solves, "inv solves");
  same_f32(c->total_solve_time_ms, r->total_solve_time_ms, "inv solve time");
  same_u64(c->cache_evictions, r->cache_evictions, "inv evictions");
}

/* ------------------------------------------------------------ one seed */

static void run_seed(int seed) {
  g_seed = seed;
  g_step = -1;
  uint64_t tree_seed = 0x2545f4914f6cdd1dull * (uint64_t)(seed + 1) + 7;
  Tree tc = {0}, tr = {0};
  build_tree(&tc, tree_seed);
  build_tree(&tr, tree_seed);
  g_logs[0].count = g_logs[1].count = 0; /* creation logs are shared code */

  LayoutSolver *sc = c_ref_layout_solver_create();
  LayoutSolver *sr = layout_solver_create();
  LayoutInvalidationSystem *ic = layout_invalidation_create();
  LayoutInvalidationSystem *ir = layout_invalidation_create();
  /* Small limit: once the 128 initial slots are full, the cache evicts
   * instead of growing. */
  uint32_t max_entries = below(2) ? 512 : 1 + below(100);
  layout_invalidation_set_max_cache_entries(ic, max_entries);
  layout_invalidation_set_max_cache_entries(ir, max_entries);
  /* The operations draw from their own stream. */
  g_rng = 0xd1b54a32d192ed03ull ^ ((uint64_t)seed << 17) ^ 1;
  if (below(2)) {
    c_ref_layout_solver_set_invalidation_system(sc, ic);
    layout_solver_set_invalidation_system(sr, ir);
  }
  if (below(3) == 0) {
    c_ref_layout_solver_set_debug(sc, true);
    layout_solver_set_debug(sr, true);
  }

  for (g_step = 0; g_step < OPS; g_step++) {
    uint32_t op = g_step == 0 ? 0 : below(12);
    float w = pick_size(), h = pick_size();
    uint32_t idx = below(tc.count);
    bool flag = below(2);
    uint64_t clock_seed = next_u32() | ((uint64_t)next_u32() << 32);

    /* Mutations both sides share happen before the solver calls. */
    switch (op) {
    case 5:
      g_op = "re-dirty containers";
      for (uint32_t i = 0; i < tc.count; i++) {
        if (below(2) == 0)
          continue;
        if (tc.nodes[i].kind == K_FLEX) {
          ((FlexboxContainer *)tc.nodes[i].el)->needs_layout = true;
          ((FlexboxContainer *)tr.nodes[i].el)->needs_layout = true;
        } else if (tc.nodes[i].kind == K_GRID) {
          ((GridContainer *)tc.nodes[i].el)->needs_layout = true;
          ((GridContainer *)tr.nodes[i].el)->needs_layout = true;
        }
      }
      break;
    case 8:
      g_op = "toggle visibility";
      tc.nodes[idx].el->visible = !tc.nodes[idx].el->visible;
      tr.nodes[idx].el->visible = !tr.nodes[idx].el->visible;
      break;
    case 9:
      g_op = "set root size";
      tc.nodes[0].el->layout.size.width = w;
      tr.nodes[0].el->layout.size.width = w;
      tc.nodes[0].el->layout.size.height = h;
      tr.nodes[0].el->layout.size.height = h;
      break;
    case 10:
      g_op = "toggle profiling";
      flexbox_enable_performance_profiling(flag);
      grid_enable_performance_profiling(!flag || below(2));
      break;
    default:
      break;
    }

    unsigned long c_calls = 0;
    uint64_t c_clock = 0;
    for (int side = 0; side < 2; side++) {
      Tree *t = side ? &tr : &tc;
      LayoutSolver *s = side ? sr : sc;
      LayoutInvalidationSystem *inv = side ? ir : ic;
      g_log = &g_logs[side];
      clock_reset(clock_seed);
      switch (op) {
      case 0:
      case 6:
      case 11:
        g_op = "solve root";
        if (side)
          layout_solver_solve(s, t->nodes[0].el, w, h);
        else
          c_ref_layout_solver_solve(s, t->nodes[0].el, w, h);
        break;
      case 1:
      case 9:
        g_op = "update";
        if (side)
          layout_solver_update(s, t->nodes[0].el);
        else
          c_ref_layout_solver_update(s, t->nodes[0].el);
        break;
      case 2:
        g_op = "reset stats";
        if (side)
          layout_solver_reset_stats(s);
        else
          c_ref_layout_solver_reset_stats(s);
        break;
      case 3:
        g_op = "set debug";
        if (side)
          layout_solver_set_debug(s, flag);
        else
          c_ref_layout_solver_set_debug(s, flag);
        break;
      case 4:
        g_op = "set invalidation system";
        if (side)
          layout_solver_set_invalidation_system(s, flag ? inv : NULL);
        else
          c_ref_layout_solver_set_invalidation_system(s, flag ? inv : NULL);
        break;
      case 7:
        g_op = "solve subtree";
        if (side)
          layout_solver_solve(s, t->nodes[idx].el, w, h);
        else
          c_ref_layout_solver_solve(s, t->nodes[idx].el, w, h);
        break;
      default: /* 5, 8, 10: mutation only, then a solve */
        if (side)
          layout_solver_solve(s, t->nodes[0].el, w, h);
        else
          c_ref_layout_solver_solve(s, t->nodes[0].el, w, h);
        break;
      }
      /* The clock's call count and final value are part of the observable
       * call sequence. */
      if (side == 0) {
        c_calls = g_clock_calls;
        c_clock = g_clock;
      } else {
        same_u64(c_calls, g_clock_calls, "clock calls");
        same_u64(c_clock, g_clock, "clock value");
      }
    }
    g_log = &g_logs[0];
    compare_logs();
    compare_solvers(sc, sr, ic, ir);
    compare_trees(&tc, &tr);
    compare_inv(ic, ir);
  }

  flexbox_enable_performance_profiling(false);
  grid_enable_performance_profiling(false);
  c_ref_layout_solver_destroy(sc);
  layout_solver_destroy(sr);
  layout_invalidation_destroy(ic);
  layout_invalidation_destroy(ir);
  free_tree(&tc);
  free_tree(&tr);
}

/* NULL arguments, the state after create, and freeing across sides. */
static void check_null_and_lifecycle(void) {
  g_seed = -1;
  g_step = 0;
  g_op = "null and lifecycle";
  g_log = &g_logs[0];
  LayoutSolverStats zc = c_ref_layout_solver_get_stats(NULL);
  LayoutSolverStats zr = layout_solver_get_stats(NULL);
  g_checks++;
  if (memcmp(&zc, &zr, sizeof zc) != 0)
    mismatch("get_stats(NULL) bytes", 0, 1);
  same_u64(zr.total_elements_processed | zr.total_layouts_computed |
               zr.cache_hits | fbits(zr.total_time_ms),
           0, "get_stats(NULL) is zero");

  UIElement *root = ui_element_create("root");
  g_logs[0].count = g_logs[1].count = 0;
  for (int side = 0; side < 2; side++) {
    g_log = &g_logs[side];
    clock_reset(1);
    if (side) {
      layout_solver_destroy(NULL);
      layout_solver_set_invalidation_system(NULL, NULL);
      layout_solver_set_debug(NULL, true);
      layout_solver_solve(NULL, root, 1.0f, 1.0f);
      layout_solver_update(NULL, root);
      layout_solver_reset_stats(NULL);
    } else {
      c_ref_layout_solver_destroy(NULL);
      c_ref_layout_solver_set_invalidation_system(NULL, NULL);
      c_ref_layout_solver_set_debug(NULL, true);
      c_ref_layout_solver_solve(NULL, root, 1.0f, 1.0f);
      c_ref_layout_solver_update(NULL, root);
      c_ref_layout_solver_reset_stats(NULL);
    }
    same_u64(g_clock_calls, 0, "no clock reads on NULL solver");
  }
  g_log = &g_logs[0];
  compare_logs();

  LayoutSolver *sc = c_ref_layout_solver_create();
  LayoutSolver *sr = layout_solver_create();
  g_checks++;
  if (!sc || !sr || memcmp(sc, sr, sizeof *sc) != 0)
    mismatch("create bytes", 0, 1);
  for (int side = 0; side < 2; side++) {
    g_log = &g_logs[side];
    clock_reset(1);
    if (side) {
      layout_solver_set_debug(sr, true);
      layout_solver_solve(sr, NULL, 1.0f, 1.0f);
      layout_solver_update(sr, NULL);
    } else {
      c_ref_layout_solver_set_debug(sc, true);
      c_ref_layout_solver_solve(sc, NULL, 1.0f, 1.0f);
      c_ref_layout_solver_update(sc, NULL);
    }
    same_u64(g_clock_calls, 0, "no clock reads on NULL root");
  }
  g_log = &g_logs[0];
  compare_logs();
  compare_solvers(sc, sr, NULL, NULL);
  /* Both allocate with malloc: each may free the other's solver. */
  layout_solver_destroy(sc);
  c_ref_layout_solver_destroy(sr);
  ui_element_destroy(root);
  g_logs[0].count = g_logs[1].count = 0;
}

int main(void) {
  check_null_and_lifecycle();
  for (int seed = 0; seed < SEEDS; seed++)
    run_seed(seed);
  printf("layout_solver parity: %lu checks, %lu mismatches (%d seeds x %d ops)\n",
         g_checks, g_mismatches, SEEDS, OPS);
  if (PARITY_REPORT_ONLY)
    return 0;
  return g_mismatches ? 1 : 0;
}
