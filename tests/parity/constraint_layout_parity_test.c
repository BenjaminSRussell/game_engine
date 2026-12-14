/*
 * constraint_layout_parity_test.c
 *
 * Runs the original C constraint layout system
 * (src/engine/ui/layout/constraint_layout.c, built with its exported names
 * renamed to c_ref_*) and the Rust port (rust/engine_ui_constraint_layout,
 * exporting the original names) side by side.
 *
 * The module only calls the C allocator and printf, so there is nothing to
 * stub. Its global id counters start at 1 on both sides and advance in step,
 * so ids are compared directly.
 *
 * Per seed the driver creates one layouter on each side and applies the same
 * random operations to both: create elements (NULL, empty and long names, up
 * to 40 so the element array grows), destroy leaf elements, add and remove
 * children (more than 8 on one parent so the child array grows), every
 * setter with values from a pool holding zero, -0, denormals, huge values,
 * FLT_MAX, infinities and NaN, visibility toggles, all six simple constraint
 * helpers with in-range and out-of-range variable types and strengths,
 * linear constraints of up to 14 terms (repeated variables merge; more than
 * 8 terms grow the expression and tableau arrays) over layouter variables
 * and the embedded copies of element 0, with in-range and out-of-range
 * operators, removing layouter constraints (and an element-owned one, which
 * C does not find), solves with debug output on and off, epsilon and
 * max_iterations changes (epsilon includes 0, negatives and NaN),
 * invalidation of one element or all, a hand-written cache entry so
 * is_cached can return true, cache clears, get_layout, get_stats, the
 * counters, and both print functions.
 *
 * After every operation the driver compares, floats by bits (two NaNs count
 * as equal whatever their payload):
 *  - the return value of the operation and everything printed to stdout;
 *  - the layouter struct: counts, capacities, flags, generation, iteration
 *    count, epsilon, cache counters and entries, and the tableau (row count,
 *    capacity, and each row's entries, capacity and constant; past 1000 rows
 *    only the first and last 500);
 *  - every layouter variable and every layouter constraint (id, operator,
 *    strength, flags, both expressions: counts, capacities, constant, and per
 *    term the coefficient, variable id and whether the pointer is a layouter
 *    variable or an element's embedded copy);
 *  - every element: id, name, all eight embedded variables, its own
 *    constraints, every float property, parent and children (by index),
 *    flags and generation.
 *
 * Once at start: NULL handling of the functions C checks for NULL, and a
 * layouter created by each side destroyed by the other.
 *
 * Not compared: NULL arguments the C code asserts on (the port returns
 * early), and freeing an element still referenced by others (use after free
 * in both).
 */

#include "ui/layout/constraint_layout.h"

#include <float.h>
#include <math.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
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

#define SEEDS 300
#define OPS 40
#define MAXE 40

/* ------------------------------------------------------------- the APIs */

#define API_LIST(X)                                                            \
  X(ConstraintLayouter *, constraint_layouter_create, (void))                  \
  X(void, constraint_layouter_destroy, (ConstraintLayouter *))                 \
  X(void, constraint_layouter_set_epsilon, (ConstraintLayouter *, float))      \
  X(void, constraint_layouter_set_max_iterations,                              \
    (ConstraintLayouter *, uint32_t))                                          \
  X(void, constraint_layouter_enable_debug, (ConstraintLayouter *, bool))      \
  X(ConstraintElement *, constraint_element_create,                            \
    (ConstraintLayouter *, const char *))                                      \
  X(void, constraint_element_destroy,                                          \
    (ConstraintLayouter *, ConstraintElement *))                               \
  X(void, constraint_element_add_child,                                        \
    (ConstraintElement *, ConstraintElement *))                                \
  X(void, constraint_element_remove_child,                                     \
    (ConstraintElement *, ConstraintElement *))                                \
  X(void, constraint_element_set_bounds,                                       \
    (ConstraintElement *, float, float, float, float))                         \
  X(void, constraint_element_set_intrinsic_size,                               \
    (ConstraintElement *, float, float))                                       \
  X(void, constraint_element_set_margin,                                       \
    (ConstraintElement *, float, float, float, float))                         \
  X(void, constraint_element_set_padding,                                      \
    (ConstraintElement *, float, float, float, float))                         \
  X(void, constraint_element_set_visible, (ConstraintElement *, bool))         \
  X(Constraint *, constraint_add_equal,                                        \
    (ConstraintLayouter *, ConstraintElement *, ConstraintVariableType,        \
     ConstraintElement *, ConstraintVariableType, ConstraintStrength))         \
  X(Constraint *, constraint_add_less_than_or_equal,                           \
    (ConstraintLayouter *, ConstraintElement *, ConstraintVariableType,        \
     ConstraintElement *, ConstraintVariableType, ConstraintStrength))         \
  X(Constraint *, constraint_add_greater_than_or_equal,                        \
    (ConstraintLayouter *, ConstraintElement *, ConstraintVariableType,        \
     ConstraintElement *, ConstraintVariableType, ConstraintStrength))         \
  X(Constraint *, constraint_add_constant_equal,                               \
    (ConstraintLayouter *, ConstraintElement *, ConstraintVariableType, float, \
     ConstraintStrength))                                                      \
  X(Constraint *, constraint_add_constant_less_than_or_equal,                  \
    (ConstraintLayouter *, ConstraintElement *, ConstraintVariableType, float, \
     ConstraintStrength))                                                      \
  X(Constraint *, constraint_add_constant_greater_than_or_equal,               \
    (ConstraintLayouter *, ConstraintElement *, ConstraintVariableType, float, \
     ConstraintStrength))                                                      \
  X(Constraint *, constraint_add_linear,                                       \
    (ConstraintLayouter *, const ConstraintVariable **, const float *,         \
     uint32_t, ConstraintOperator, float, ConstraintStrength))                 \
  X(void, constraint_remove, (ConstraintLayouter *, Constraint *))             \
  X(bool, constraint_layout_solve, (ConstraintLayouter *, float, float))       \
  X(void, constraint_element_get_layout,                                       \
    (const ConstraintElement *, float *, float *, float *, float *))           \
  X(void, constraint_element_invalidate, (ConstraintElement *))                \
  X(void, constraint_layouter_invalidate_all, (ConstraintLayouter *))          \
  X(bool, constraint_layout_is_cached,                                         \
    (const ConstraintLayouter *, const ConstraintElement *))                   \
  X(void, constraint_layout_cache_clear, (ConstraintLayouter *))               \
  X(void, constraint_layouter_get_stats,                                       \
    (const ConstraintLayouter *, uint32_t *, float *))                         \
  X(uint32_t, constraint_layouter_get_constraint_count,                        \
    (const ConstraintLayouter *))                                              \
  X(uint32_t, constraint_layouter_get_variable_count,                          \
    (const ConstraintLayouter *))                                              \
  X(uint32_t, constraint_layouter_get_element_count,                           \
    (const ConstraintLayouter *))                                              \
  X(void, constraint_layouter_print_state, (const ConstraintLayouter *))       \
  X(void, constraint_element_print_layout, (const ConstraintElement *))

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
      printf("MISMATCH seed %d step %d (%s) %s: C \"%s\", Rust \"%s\"\n",
             g_seed, g_step, g_op, what, c ? c : "(null)",
             r ? r : "(null)");
  }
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
  ConstraintLayouter *l;
  ConstraintElement *el[MAXE];
  int ne;
  char *out; /* captured stdout of the last operation */
} World;

static int elem_index(const World *w, const ConstraintElement *e) {
  if (!e)
    return -1;
  for (int i = 0; i < w->ne; i++)
    if (w->el[i] == e)
      return i;
  return -2;
}

/* Classifies a variable pointer: layouter variable k -> k, embedded copy
 * field f of element i -> 100000 + i * 8 + f, other -> -1. */
static long var_class(const World *w, const ConstraintVariable *v) {
  for (uint32_t k = 0; k < w->l->variable_count; k++)
    if (w->l->variables[k] == v)
      return (long)k;
  for (int i = 0; i < w->ne; i++) {
    const ConstraintVariable *base = &w->el[i]->var_x;
    if (v >= base && v < base + 8)
      return 100000 + i * 8 + (long)(v - base);
  }
  return -1;
}

static void cmp_var(const ConstraintVariable *c, const ConstraintVariable *r,
                    const char *what) {
  char b[96];
  snprintf(b, sizeof b, "%s.id", what);
  same_u64(c->id, r->id, b);
  snprintf(b, sizeof b, "%s.type", what);
  same_u64(c->type, r->type, b);
  snprintf(b, sizeof b, "%s.element_id", what);
  same_u64(c->element_id, r->element_id, b);
  snprintf(b, sizeof b, "%s.value", what);
  same_f32(c->current_value, r->current_value, b);
  snprintf(b, sizeof b, "%s.external", what);
  same_u64(c->is_external, r->is_external, b);
}

static void cmp_expr(const World *wc, const World *wr,
                     const ConstraintExpression *c,
                     const ConstraintExpression *r, const char *what) {
  char b[96];
  snprintf(b, sizeof b, "%s.count", what);
  same_u64(c->var_count, r->var_count, b);
  snprintf(b, sizeof b, "%s.capacity", what);
  same_u64(c->var_capacity, r->var_capacity, b);
  snprintf(b, sizeof b, "%s.constant", what);
  same_f32(c->constant, r->constant, b);
  snprintf(b, sizeof b, "%s.vars_null", what);
  same_u64(c->variables == NULL, r->variables == NULL, b);
  if (c->var_count != r->var_count)
    return;
  for (uint32_t i = 0; i < c->var_count; i++) {
    snprintf(b, sizeof b, "%s.coef[%u]", what, i);
    same_f32(c->coefficients[i], r->coefficients[i], b);
    snprintf(b, sizeof b, "%s.var[%u].id", what, i);
    same_u64(c->variables[i]->id, r->variables[i]->id, b);
    snprintf(b, sizeof b, "%s.var[%u].class", what, i);
    same_u64((unsigned long long)var_class(wc, c->variables[i]),
             (unsigned long long)var_class(wr, r->variables[i]), b);
  }
}

static void cmp_constraint(const World *wc, const World *wr,
                           const Constraint *c, const Constraint *r,
                           const char *what) {
  char b[96];
  snprintf(b, sizeof b, "%s.id", what);
  same_u64(c->id, r->id, b);
  snprintf(b, sizeof b, "%s.op", what);
  same_u64(c->operator, r->operator, b);
  snprintf(b, sizeof b, "%s.strength", what);
  same_u64(c->strength, r->strength, b);
  snprintf(b, sizeof b, "%s.active", what);
  same_u64(c->is_active, r->is_active, b);
  snprintf(b, sizeof b, "%s.internal", what);
  same_u64(c->internal_data == NULL, r->internal_data == NULL, b);
  snprintf(b, sizeof b, "%s.lhs", what);
  cmp_expr(wc, wr, &c->lhs, &r->lhs, b);
  snprintf(b, sizeof b, "%s.rhs", what);
  cmp_expr(wc, wr, &c->rhs, &r->rhs, b);
}

/* Private tableau layout, mirrored from constraint_layout.c. */
typedef struct {
  ConstraintVariable *var;
  float coefficient;
} TEntry;
typedef struct {
  TEntry *entries;
  uint32_t entry_count, entry_capacity;
  float constant;
} TRow;
typedef struct {
  TRow *rows;
  uint32_t row_count, row_capacity;
} TTab;

static void cmp_row(const World *wc, const World *wr, const TRow *c,
                    const TRow *r, uint32_t j) {
  char b[96];
  snprintf(b, sizeof b, "row[%u].count", j);
  same_u64(c->entry_count, r->entry_count, b);
  snprintf(b, sizeof b, "row[%u].capacity", j);
  same_u64(c->entry_capacity, r->entry_capacity, b);
  snprintf(b, sizeof b, "row[%u].constant", j);
  same_f32(c->constant, r->constant, b);
  if (c->entry_count != r->entry_count)
    return;
  for (uint32_t k = 0; k < c->entry_count; k++) {
    snprintf(b, sizeof b, "row[%u].coef[%u]", j, k);
    same_f32(c->entries[k].coefficient, r->entries[k].coefficient, b);
    snprintf(b, sizeof b, "row[%u].var[%u]", j, k);
    same_u64(c->entries[k].var->id, r->entries[k].var->id, b);
    snprintf(b, sizeof b, "row[%u].class[%u]", j, k);
    same_u64((unsigned long long)var_class(wc, c->entries[k].var),
             (unsigned long long)var_class(wr, r->entries[k].var), b);
  }
}

static void cmp_world(const World *wc, const World *wr) {
  const ConstraintLayouter *c = wc->l, *r = wr->l;
  char b[96];
  same_u64(c->variable_count, r->variable_count, "variable_count");
  same_u64(c->variable_capacity, r->variable_capacity, "variable_capacity");
  same_u64(c->constraint_count, r->constraint_count, "constraint_count");
  same_u64(c->constraint_capacity, r->constraint_capacity,
           "constraint_capacity");
  same_u64(c->element_count, r->element_count, "element_count");
  same_u64(c->element_capacity, r->element_capacity, "element_capacity");
  same_u64(c->tableau == NULL, r->tableau == NULL, "tableau_null");
  same_u64(c->expression_cache == NULL, r->expression_cache == NULL,
           "expression_cache_null");
  same_u64(c->current_generation, r->current_generation, "generation");
  same_u64(c->needs_rebuild, r->needs_rebuild, "needs_rebuild");
  same_u64(c->is_solving, r->is_solving, "is_solving");
  same_u64(c->iteration_count, r->iteration_count, "iteration_count");
  same_f32(c->solve_time_ms, r->solve_time_ms, "solve_time_ms");
  same_f32(c->epsilon, r->epsilon, "epsilon");
  same_u64(c->max_iterations, r->max_iterations, "max_iterations");
  same_u64(c->enable_debug, r->enable_debug, "enable_debug");
  same_u64(c->layout_cache->entry_count, r->layout_cache->entry_count,
           "cache.count");
  same_u64(c->layout_cache->entry_capacity, r->layout_cache->entry_capacity,
           "cache.capacity");
  if (c->layout_cache->entry_count == r->layout_cache->entry_count)
    for (uint32_t i = 0; i < c->layout_cache->entry_count; i++) {
      const LayoutCacheEntry *ce = &c->layout_cache->entries[i],
                             *re = &r->layout_cache->entries[i];
      same_u64(ce->element_id, re->element_id, "cache.element_id");
      same_u64(ce->generation, re->generation, "cache.generation");
      same_u64(ce->is_valid, re->is_valid, "cache.valid");
    }

  if (c->tableau && r->tableau) {
    const TTab *tc = c->tableau, *tr = r->tableau;
    same_u64(tc->row_count, tr->row_count, "tableau.rows");
    same_u64(tc->row_capacity, tr->row_capacity, "tableau.capacity");
    if (tc->row_count == tr->row_count)
      for (uint32_t j = 0; j < tc->row_count; j++) {
        if (tc->row_count > 1000 && j == 500)
          j = tc->row_count - 500;
        cmp_row(wc, wr, &tc->rows[j], &tr->rows[j], j);
      }
  }

  if (c->variable_count == r->variable_count)
    for (uint32_t i = 0; i < c->variable_count; i++) {
      snprintf(b, sizeof b, "var[%u]", i);
      cmp_var(c->variables[i], r->variables[i], b);
    }
  if (c->constraint_count == r->constraint_count)
    for (uint32_t i = 0; i < c->constraint_count; i++) {
      snprintf(b, sizeof b, "constraint[%u]", i);
      cmp_constraint(wc, wr, c->constraints[i], r->constraints[i], b);
    }
  if (c->element_count == r->element_count)
    for (uint32_t i = 0; i < c->element_count; i++) {
      snprintf(b, sizeof b, "layouter.element[%u]", i);
      same_u64((unsigned long long)elem_index(wc, c->elements[i]),
               (unsigned long long)elem_index(wr, r->elements[i]), b);
    }

  same_u64((unsigned long long)wc->ne, (unsigned long long)wr->ne, "ne");
  for (int i = 0; i < wc->ne && i < wr->ne; i++) {
    const ConstraintElement *ec = wc->el[i], *er = wr->el[i];
    char p[48];
    snprintf(p, sizeof p, "el[%d]", i);
#define EU(f)                                                                  \
  snprintf(b, sizeof b, "%s." #f, p);                                          \
  same_u64(ec->f, er->f, b)
#define EF(f)                                                                  \
  snprintf(b, sizeof b, "%s." #f, p);                                          \
  same_f32(ec->f, er->f, b)
#define EV(f)                                                                  \
  snprintf(b, sizeof b, "%s." #f, p);                                          \
  cmp_var(&ec->f, &er->f, b)
    EU(id);
    snprintf(b, sizeof b, "%s.name", p);
    same_str(ec->name, er->name, b);
    EV(var_x);
    EV(var_y);
    EV(var_width);
    EV(var_height);
    EV(var_right);
    EV(var_bottom);
    EV(var_center_x);
    EV(var_center_y);
    EU(constraint_count);
    EU(constraint_capacity);
    EF(min_width);
    EF(min_height);
    EF(max_width);
    EF(max_height);
    EF(preferred_width);
    EF(preferred_height);
    EF(margin_top);
    EF(margin_right);
    EF(margin_bottom);
    EF(margin_left);
    EF(padding_top);
    EF(padding_right);
    EF(padding_bottom);
    EF(padding_left);
    EF(intrinsic_width);
    EF(intrinsic_height);
    EU(child_count);
    EU(child_capacity);
    EU(is_dirty);
    EU(needs_layout);
    EU(is_visible);
    EU(generation);
    snprintf(b, sizeof b, "%s.parent", p);
    same_u64((unsigned long long)elem_index(wc, ec->parent),
             (unsigned long long)elem_index(wr, er->parent), b);
    if (ec->child_count == er->child_count)
      for (uint32_t k = 0; k < ec->child_count; k++) {
        snprintf(b, sizeof b, "%s.child[%u]", p, k);
        same_u64((unsigned long long)elem_index(wc, ec->children[k]),
                 (unsigned long long)elem_index(wr, er->children[k]), b);
      }
    if (ec->constraint_count == er->constraint_count)
      for (uint32_t k = 0; k < ec->constraint_count; k++) {
        snprintf(b, sizeof b, "%s.constraint[%u]", p, k);
        cmp_constraint(wc, wr, ec->constraints[k], er->constraints[k], b);
      }
  }
}

/* -------------------------------------------------------------- the ops */

static const float POOL[] = {0.0f,   -0.0f,  1.0f,     -1.0f,    0.5f,
                             2.5f,   100.0f, 800.0f,   600.0f,   1e-7f,
                             1e-10f, 1e-12f, 1e-40f,   FLT_MAX,  -FLT_MAX,
                             INFINITY, -INFINITY, NAN, 3.3333f, 1e30f,
                             -250.75f, 7.0f, 0.1f,     -1e-40f};
#define NPOOL (sizeof POOL / sizeof POOL[0])
static float pf(void) { return POOL[below(NPOOL)]; }

static const float EPS[] = {1e-6f, 0.0f, -1.0f, 0.5f, NAN, INFINITY, 1e-12f,
                            1e-3f};

static const char *const NAMES[] = {
    NULL, "", "root", "panel", "a-very-long-element-name-for-the-strdup-path",
    "x"};

static uint32_t rand_type(void) { return below(10) ? below(8) : 8 + below(3); }
static uint32_t rand_strength(void) {
  static const uint32_t s[] = {1, 10, 100, 1000, 0, 7};
  return s[below(6)];
}

/* One operation, drawn once and applied to both worlds. */
typedef struct {
  int kind;
  int a, b;
  uint32_t t1, t2, u;
  float f[4];
  const char *name;
  int nterms;
  int term[16];
  float coef[16];
} Op;

enum {
  OP_CREATE,
  OP_DESTROY,
  OP_ADD_CHILD,
  OP_REMOVE_CHILD,
  OP_BOUNDS,
  OP_INTRINSIC,
  OP_MARGIN,
  OP_PADDING,
  OP_VISIBLE,
  OP_VARVAR,
  OP_VARCONST,
  OP_LINEAR,
  OP_REMOVE,
  OP_REMOVE_FOREIGN,
  OP_SOLVE,
  OP_EPSILON,
  OP_MAXITER,
  OP_DEBUG,
  OP_INVALIDATE,
  OP_INVALIDATE_ALL,
  OP_CACHE_ENTRY,
  OP_CACHE_CLEAR,
  OP_QUERY,
  OP_PRINT,
  OP_COUNT
};

static const char *const OP_NAMES[] = {
    "create",     "destroy",       "add_child",      "remove_child",
    "bounds",     "intrinsic",     "margin",         "padding",
    "visible",    "var_var",       "var_const",      "linear",
    "remove",     "remove_foreign", "solve",         "epsilon",
    "max_iter",   "debug",         "invalidate",     "invalidate_all",
    "cache_entry", "cache_clear",  "query",          "print"};

static bool is_ancestor(const ConstraintElement *a,
                        const ConstraintElement *e) {
  for (; e; e = e->parent)
    if (e == a)
      return true;
  return false;
}

/* Draws an op valid for the (identical) shape of world w. */
static Op draw(const World *w) {
  Op op;
  memset(&op, 0, sizeof op);
  int weights[OP_COUNT] = {6, 2, 5, 2, 2, 1, 1, 1, 2, 6, 6, 4, 3, 1,
                           6, 1, 2, 1, 2, 1, 1, 1, 3, 1};
  int total = 0;
  for (int i = 0; i < OP_COUNT; i++)
    total += weights[i];
  int pick = (int)below((uint32_t)total);
  for (op.kind = 0; pick >= weights[op.kind]; op.kind++)
    pick -= weights[op.kind];
  if (w->ne == 0 || (op.kind == OP_CREATE && w->ne >= MAXE))
    op.kind = w->ne >= MAXE ? OP_SOLVE : OP_CREATE;

  int ne = w->ne;
  op.a = ne ? (int)below((uint32_t)ne) : 0;
  op.b = ne ? (int)below((uint32_t)ne) : 0;
  op.t1 = rand_type();
  op.t2 = rand_type();
  op.u = rand_strength();
  for (int i = 0; i < 4; i++)
    op.f[i] = pf();
  op.name = NAMES[below(sizeof NAMES / sizeof NAMES[0])];

  switch (op.kind) {
  case OP_DESTROY: {
    /* Only leaves other than element 0 (linear constraints may point into
     * element 0's embedded variables). */
    int cand[MAXE], n = 0;
    for (int i = 1; i < ne; i++)
      if (w->el[i]->child_count == 0)
        cand[n++] = i;
    if (!n)
      op.kind = OP_CREATE;
    else
      op.a = cand[below((uint32_t)n)];
    break;
  }
  case OP_ADD_CHILD:
    if (below(3) == 0)
      op.a = 0; /* grow one child array past 8 */
    if (op.a == op.b || w->el[op.b]->parent ||
        is_ancestor(w->el[op.b], w->el[op.a]))
      op.kind = OP_QUERY;
    break;
  case OP_REMOVE_CHILD:
    /* Either an actual child, or a non-child (C still clears its parent,
     * unless it has a real parent elsewhere, which we keep consistent). */
    if (w->el[op.a]->child_count && below(4)) {
      const ConstraintElement *ch =
          w->el[op.a]->children[below(w->el[op.a]->child_count)];
      op.b = elem_index(w, ch);
    } else if (w->el[op.b]->parent) {
      op.kind = OP_QUERY;
    }
    break;
  case OP_LINEAR: {
    op.nterms = (int)below(15);
    uint32_t nv = w->l->variable_count;
    for (int i = 0; i < op.nterms; i++) {
      op.term[i] = below(4) ? (int)below(nv) : -1 - (int)below(8);
      op.coef[i] = below(3) ? (float)((int)below(9) - 4) : pf();
    }
    op.t1 = below(8) ? below(3) : 3 + below(2);
    break;
  }
  case OP_REMOVE:
    if (w->l->constraint_count == 0)
      op.kind = OP_QUERY;
    else
      op.a = (int)below(w->l->constraint_count);
    break;
  case OP_EPSILON:
    op.f[0] = EPS[below(sizeof EPS / sizeof EPS[0])];
    break;
  case OP_MAXITER:
    op.u = below(4) ? below(12) : 1000;
    break;
  case OP_SOLVE:
    if (below(3))
      op.f[0] = (float)(100 * (1 + below(10))), op.f[1] = (float)(50 * below(9));
    break;
  default:
    break;
  }
  return op;
}

static void apply(World *w, const Op *op, unsigned long long *ret) {
  const Api *A = w->api;
  ConstraintLayouter *l = w->l;
  ConstraintElement *ea = w->ne ? w->el[op->a] : NULL;
  ConstraintElement *eb = w->ne ? w->el[op->b] : NULL;
  Constraint *c;
  ret[0] = ret[1] = ret[2] = ret[3] = ret[4] = 0;
  free(w->out);
  w->out = NULL;

  switch (op->kind) {
  case OP_CREATE: {
    ConstraintElement *e = A->constraint_element_create(l, op->name);
    ret[0] = e != NULL;
    w->el[w->ne++] = e;
    break;
  }
  case OP_DESTROY: {
    if (ea->parent)
      A->constraint_element_remove_child(ea->parent, ea);
    A->constraint_element_destroy(l, ea);
    w->el[op->a] = w->el[--w->ne];
    break;
  }
  case OP_ADD_CHILD:
    A->constraint_element_add_child(ea, eb);
    break;
  case OP_REMOVE_CHILD:
    A->constraint_element_remove_child(ea, eb);
    break;
  case OP_BOUNDS:
    A->constraint_element_set_bounds(ea, op->f[0], op->f[1], op->f[2],
                                     op->f[3]);
    break;
  case OP_INTRINSIC:
    A->constraint_element_set_intrinsic_size(ea, op->f[0], op->f[1]);
    break;
  case OP_MARGIN:
    A->constraint_element_set_margin(ea, op->f[0], op->f[1], op->f[2],
                                     op->f[3]);
    break;
  case OP_PADDING:
    A->constraint_element_set_padding(ea, op->f[0], op->f[1], op->f[2],
                                      op->f[3]);
    break;
  case OP_VISIBLE:
    A->constraint_element_set_visible(ea, op->u & 1);
    break;
  case OP_VARVAR:
    if (op->u % 3 == 0)
      c = A->constraint_add_equal(l, ea, op->t1, eb, op->t2, op->u);
    else if (op->u % 3 == 1)
      c = A->constraint_add_less_than_or_equal(l, ea, op->t1, eb, op->t2,
                                               op->u);
    else
      c = A->constraint_add_greater_than_or_equal(l, ea, op->t1, eb, op->t2,
                                                  op->u);
    ret[0] = c ? c->id : 0;
    break;
  case OP_VARCONST:
    if (op->t2 % 3 == 0)
      c = A->constraint_add_constant_equal(l, ea, op->t1, op->f[0], op->u);
    else if (op->t2 % 3 == 1)
      c = A->constraint_add_constant_less_than_or_equal(l, ea, op->t1,
                                                        op->f[0], op->u);
    else
      c = A->constraint_add_constant_greater_than_or_equal(l, ea, op->t1,
                                                           op->f[0], op->u);
    ret[0] = c ? c->id : 0;
    break;
  case OP_LINEAR: {
    const ConstraintVariable *vars[16];
    for (int i = 0; i < op->nterms; i++)
      vars[i] = op->term[i] >= 0 ? l->variables[op->term[i]]
                                 : &w->el[0]->var_x + (-1 - op->term[i]);
    c = A->constraint_add_linear(l, vars, op->coef, (uint32_t)op->nterms,
                                 op->t1, op->f[0], op->u);
    ret[0] = c ? c->id : 0;
    break;
  }
  case OP_REMOVE:
    A->constraint_remove(l, l->constraints[op->a]);
    break;
  case OP_REMOVE_FOREIGN:
    if (ea->constraint_count)
      A->constraint_remove(l, ea->constraints[0]);
    break;
  case OP_SOLVE:
    capture_begin();
    ret[0] = A->constraint_layout_solve(l, op->f[0], op->f[1]);
    w->out = capture_end();
    break;
  case OP_EPSILON:
    A->constraint_layouter_set_epsilon(l, op->f[0]);
    break;
  case OP_MAXITER:
    A->constraint_layouter_set_max_iterations(l, op->u);
    break;
  case OP_DEBUG:
    A->constraint_layouter_enable_debug(l, op->u & 1);
    break;
  case OP_INVALIDATE:
    A->constraint_element_invalidate(ea);
    break;
  case OP_INVALIDATE_ALL:
    A->constraint_layouter_invalidate_all(l);
    break;
  case OP_CACHE_ENTRY: {
    LayoutCache *lc = l->layout_cache;
    uint32_t i = lc->entry_count < lc->entry_capacity ? lc->entry_count++ : 0;
    lc->entries[i].element_id = op->u & 1 ? ea->id : 0xFFFFu;
    lc->entries[i].generation = op->t1 & 1 ? ea->generation : 77;
    lc->entries[i].is_valid = (op->t2 & 3) != 0;
    lc->entries[i].x = lc->entries[i].y = 0;
    lc->entries[i].width = lc->entries[i].height = 0;
    ret[0] = A->constraint_layout_is_cached(l, ea);
    break;
  }
  case OP_CACHE_CLEAR:
    A->constraint_layout_cache_clear(l);
    break;
  case OP_QUERY: {
    float x, y, wd, h, ms;
    uint32_t it;
    A->constraint_element_get_layout(ea, &x, &y, &wd, &h);
    A->constraint_layouter_get_stats(l, &it, &ms);
    ret[0] = ((unsigned long long)fbits(x) << 32) | fbits(y);
    ret[1] = ((unsigned long long)fbits(wd) << 32) | fbits(h);
    ret[2] = ((unsigned long long)it << 32) | fbits(ms);
    ret[3] = ((unsigned long long)A->constraint_layouter_get_constraint_count(l)
              << 32) |
             A->constraint_layouter_get_variable_count(l);
    ret[4] = ((unsigned long long)A->constraint_layouter_get_element_count(l)
              << 1) |
             A->constraint_layout_is_cached(l, ea);
    break;
  }
  case OP_PRINT:
    capture_begin();
    A->constraint_layouter_print_state(l);
    A->constraint_element_print_layout(ea);
    w->out = capture_end();
    break;
  }
}

/* ----------------------------------------------------------- one-offs */

static void once_checks(void) {
  g_op = "null";
  g_seed = -1;
  for (int side = 0; side < 2; side++) {
    const Api *A = side ? &R_API : &C_API;
    A->constraint_layouter_destroy(NULL);
    A->constraint_layouter_set_epsilon(NULL, 1.0f);
    A->constraint_layouter_set_max_iterations(NULL, 3);
    A->constraint_layouter_enable_debug(NULL, true);
    A->constraint_element_destroy(NULL, NULL);
    capture_begin();
    A->constraint_layouter_print_state(NULL);
    A->constraint_element_print_layout(NULL);
    char *o = capture_end();
    same_str(o, "", "null print");
    free(o);
    same_u64(A->constraint_layouter_get_constraint_count(NULL), 0, "null cc");
    same_u64(A->constraint_layouter_get_variable_count(NULL), 0, "null vc");
    same_u64(A->constraint_layouter_get_element_count(NULL), 0, "null ec");
  }

  /* Cross-destroy: each side frees a populated layouter of the other. */
  g_op = "cross_destroy";
  for (int side = 0; side < 2; side++) {
    const Api *mk = side ? &R_API : &C_API, *rm = side ? &C_API : &R_API;
    ConstraintLayouter *l = mk->constraint_layouter_create();
    ConstraintElement *e = mk->constraint_element_create(l, "e");
    mk->constraint_add_constant_equal(l, e, VAR_WIDTH, 5.0f, 1000);
    mk->constraint_layout_solve(l, 1.0f, 2.0f);
    rm->constraint_layouter_destroy(l);
    g_checks++;
  }
}

int main(void) {
  const char *tmp = getenv("TMPDIR");
  if (!tmp)
    tmp = getenv("TEMP");
  if (!tmp)
    tmp = ".";
  snprintf(g_cap_path, sizeof g_cap_path, "%s/constraint_parity_%ld.out", tmp,
           (long)rand());
  setvbuf(stdout, NULL, _IOFBF, 1 << 16);

  once_checks();

  for (g_seed = 0; g_seed < SEEDS; g_seed++) {
    g_rng = 0x9E3779B97F4A7C15ull ^ ((uint64_t)(g_seed + 1) * 0xD1B54A32D192ED03ull);
    World wc = {&C_API, NULL, {0}, 0, NULL}, wr = {&R_API, NULL, {0}, 0, NULL};
    g_step = -1;
    g_op = "create";
    wc.l = C_API.constraint_layouter_create();
    wr.l = R_API.constraint_layouter_create();
    if (below(5)) {
      uint32_t m = below(12);
      C_API.constraint_layouter_set_max_iterations(wc.l, m);
      R_API.constraint_layouter_set_max_iterations(wr.l, m);
    }
    cmp_world(&wc, &wr);
    for (g_step = 0; g_step < OPS; g_step++) {
      Op op = draw(&wc);
      g_op = OP_NAMES[op.kind];
      unsigned long long rc[5], rr[5];
      apply(&wc, &op, rc);
      apply(&wr, &op, rr);
      for (int i = 0; i < 5; i++)
        same_u64(rc[i], rr[i], "return");
      same_str(wc.out ? wc.out : "", wr.out ? wr.out : "", "stdout");
      cmp_world(&wc, &wr);
    }
    free(wc.out);
    free(wr.out);
    C_API.constraint_layouter_destroy(wc.l);
    R_API.constraint_layouter_destroy(wr.l);
  }
  remove(g_cap_path);

  printf("constraint_layout parity: %lu checks, %lu mismatches (%d seeds x %d "
         "ops)\n",
         g_checks, g_mismatches, SEEDS, OPS);
  if (g_mismatches && !PARITY_REPORT_ONLY)
    return 1;
  return 0;
}
