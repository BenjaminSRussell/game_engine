/*
 * food_ui_parity_test.c
 *
 * Runs the original food tooltip (src/engine/gameplay/food_ui.c, built with
 * its four exports renamed to c_ref_*) and the Rust port (libengine_rs,
 * rust/engine_gameplay_food/src/food_ui.rs) against a recording UIManager.
 * Both read the same food table (the Rust food system; food_get_item is not
 * renamed). Each seed registers random foods (names, restore values that
 * include exact rounding ties, negatives, huge values, inf and NaN, and up to
 * eight nutrients of known and unknown types), then runs random show, hide,
 * destroy and create operations on one context per side. Every
 * create_element call is compared field by field (type, id, position, size,
 * colours, text bytes, font size, flags), as is every destroy_element handle
 * and the context after each operation. The mock sometimes returns NULL from
 * create_element, so the null-element paths are compared too.
 */

#include "include/core/logger.h"
#include "include/gameplay/food_system.h"
#include "include/gameplay/food_ui.h"
#include "include/gameplay/inventory/item_database.h"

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
#define OPS 400

_Static_assert(sizeof(UIElementDesc) == 112, "UIElementDesc layout");
_Static_assert(offsetof(UIElementDesc, position) == 16, "UIElementDesc layout");
_Static_assert(offsetof(UIElementDesc, text) == 80, "UIElementDesc layout");
_Static_assert(offsetof(UIElementDesc, font_size) == 96, "UIElementDesc layout");
_Static_assert(offsetof(UIElementDesc, user_data) == 104, "UIElementDesc layout");
_Static_assert(offsetof(UIManager, create_element) == 32, "UIManager layout");
_Static_assert(sizeof(food_ui_context_t) == 56, "food_ui_context_t layout");
_Static_assert(sizeof(Vec2) == 16 && _Alignof(Vec2) == 16, "Vec2 layout");

food_ui_context_t *c_ref_food_ui_create(UIManager *ui_manager);
void c_ref_food_ui_destroy(food_ui_context_t *context);
void c_ref_food_ui_show_tooltip(food_ui_context_t *context, uint32_t food_id,
                                Vec2 position);
void c_ref_food_ui_hide_tooltip(food_ui_context_t *context);

/* ---- engine services the Rust food system calls ---- */
u64 get_current_time_ms(void) { return 0; }
void unified_logger_log(LogLevel level, LogCategory category, const char *file,
                        int line, const char *function, const char *format,
                        ...) {
  (void)level;
  (void)category;
  (void)file;
  (void)line;
  (void)function;
  (void)format;
}

/* ---- random numbers ---- */
static uint64_t g_rng;
static uint32_t next_u32(void) {
  g_rng ^= g_rng << 13;
  g_rng ^= g_rng >> 7;
  g_rng ^= g_rng << 17;
  return (uint32_t)(g_rng >> 16);
}
static uint32_t below(uint32_t n) { return n ? next_u32() % n : 0; }

static float rand_value(void) {
  switch (below(10)) {
  case 0:
    return (float)below(400) * 0.25f - 50.0f; /* exact .x5 ties */
  case 1:
    return (float)below(2000) * 0.05f; /* near-ties */
  case 2:
    return -(float)below(1000) / 7.0f;
  case 3:
    return ldexpf((float)(below(2000) + 1), (int)below(200) - 100);
  case 4:
    return below(2) ? INFINITY : -INFINITY;
  case 5:
    return below(2) ? NAN : -NAN;
  case 6:
    return below(2) ? 0.0f : -0.0f;
  case 7:
    return 3.0e38f;
  default:
    return (float)below(100000) / 100.0f;
  }
}

/* ---- the recording UI manager ---- */
static unsigned long g_checks, g_mismatches;
static int g_seed, g_step;
static const char *g_op = "";

static void mismatch(const char *what, long long c, long long r) {
  g_mismatches++;
  if (g_mismatches <= 40)
    fprintf(stderr, "MISMATCH seed %d step %d op %s: %s: C %lld, Rust %lld\n",
            g_seed, g_step, g_op, what, c, r);
}

static void same_i(long long c, long long r, const char *what) {
  g_checks++;
  if (c != r)
    mismatch(what, c, r);
}

#define LOG_CAP 64
typedef struct {
  int create; /* 1 create, 0 destroy */
  uintptr_t handle;
  UIElementDesc desc;
  char id[64];
  char text[1100];
  int has_text;
} UiCall;

typedef struct {
  UIManager ui;
  int side;
  UiCall log[LOG_CAP];
  int count;
  uintptr_t next_handle;
  int null_every; /* create_element returns NULL every n-th call when > 0 */
} Mock;

static Mock g_mock[2];

static UIElement *mock_create(UIManager *ui, const UIElementDesc *desc) {
  Mock *m = (Mock *)ui;
  uintptr_t handle = 0;
  m->next_handle++;
  if (!(m->null_every && m->next_handle % (uintptr_t)m->null_every == 0))
    handle = m->next_handle * 16;
  if (m->count < LOG_CAP) {
    UiCall *e = &m->log[m->count];
    memset(e, 0, sizeof *e);
    e->create = 1;
    e->handle = handle;
    e->desc = *desc;
    snprintf(e->id, sizeof e->id, "%s", desc->id ? desc->id : "(null)");
    if (desc->text) {
      e->has_text = 1;
      snprintf(e->text, sizeof e->text, "%s", desc->text);
    }
  }
  m->count++;
  return (UIElement *)handle;
}

static void mock_destroy(UIManager *ui, UIElement *element) {
  Mock *m = (Mock *)ui;
  if (m->count < LOG_CAP) {
    UiCall *e = &m->log[m->count];
    memset(e, 0, sizeof *e);
    e->handle = (uintptr_t)element;
  }
  m->count++;
}

static int same_float(float a, float b) {
  return memcmp(&a, &b, sizeof a) == 0;
}

static void compare_logs(void) {
  Mock *c = &g_mock[0], *r = &g_mock[1];
  same_i(c->count, r->count, "ui call count");
  int n = c->count < r->count ? c->count : r->count;
  if (n > LOG_CAP)
    n = LOG_CAP;
  for (int i = 0; i < n; i++) {
    UiCall *a = &c->log[i], *b = &r->log[i];
    same_i(a->create, b->create, "call kind");
    same_i((long long)a->handle, (long long)b->handle, "element handle");
    if (!a->create || !b->create)
      continue;
    const UIElementDesc *x = &a->desc, *y = &b->desc;
    same_i(x->type, y->type, "desc type");
    g_checks++;
    if (strcmp(a->id, b->id) != 0)
      mismatch("desc id", i, i);
    g_checks++;
    if (!same_float(x->position.x, y->position.x) ||
        !same_float(x->position.y, y->position.y) ||
        !same_float(x->size.x, y->size.x) || !same_float(x->size.y, y->size.y))
      mismatch("desc position/size", i, i);
    g_checks++;
    if (memcmp(x->color.e, y->color.e, sizeof x->color.e) != 0 ||
        memcmp(x->background_color.e, y->background_color.e,
               sizeof x->background_color.e) != 0)
      mismatch("desc colours", i, i);
    same_i(a->has_text, b->has_text, "desc has text");
    g_checks++;
    if (strcmp(a->text, b->text) != 0) {
      mismatch("desc text", i, i);
      if (g_mismatches <= 5)
        fprintf(stderr, "  C: [%s]\n  Rust: [%s]\n", a->text, b->text);
    }
    g_checks++;
    if (!same_float(x->font_size, y->font_size) || x->visible != y->visible ||
        x->enabled != y->enabled || x->interactive != y->interactive ||
        x->font != y->font || x->user_data != y->user_data)
      mismatch("desc font/flags", i, i);
  }
  c->count = r->count = 0;
}

static void compare_contexts(food_ui_context_t *c, food_ui_context_t *r) {
  same_i(c != NULL, r != NULL, "context exists");
  if (!c || !r)
    return;
  same_i((long long)(uintptr_t)c->tooltip_panel,
         (long long)(uintptr_t)r->tooltip_panel, "ctx panel");
  same_i((long long)(uintptr_t)c->name_label,
         (long long)(uintptr_t)r->name_label, "ctx name");
  same_i((long long)(uintptr_t)c->description_label,
         (long long)(uintptr_t)r->description_label, "ctx description");
  same_i((long long)(uintptr_t)c->stats_label,
         (long long)(uintptr_t)r->stats_label, "ctx stats");
  same_i((long long)(uintptr_t)c->nutrients_label,
         (long long)(uintptr_t)r->nutrients_label, "ctx nutrients");
  same_i(c->is_visible, r->is_visible, "ctx visible");
  same_i(c->ui_manager == &g_mock[0].ui, r->ui_manager == &g_mock[1].ui,
         "ctx manager");
}

static void rand_text(char *out, size_t cap) {
  static const char alphabet[] = "abcXYZ 019-_%.,\t";
  size_t len = below((uint32_t)cap + 8); /* sometimes longer than the field */
  for (size_t i = 0; i < len; i++)
    out[i] = alphabet[below(sizeof alphabet - 1)];
  out[len] = '\0';
}

static uint32_t g_food_ids[64];
static int g_food_count;

static void add_foods(void) {
  g_food_count = 0;
  int foods = 1 + (int)below(12);
  for (int f = 0; f < foods; f++) {
    char name[64], desc[160];
    rand_text(name, 40);
    rand_text(desc, 140);
    uint32_t id = food_add_item(name, desc, rand_value(), rand_value(),
                                rand_value(), rand_value());
    if (!id)
      continue;
    g_food_ids[g_food_count++] = id;
    int nutrients = (int)below(11);
    for (int k = 0; k < nutrients; k++)
      food_add_nutrient(id, (nutrient_type_t)below(10), rand_value(),
                        (float)below(100) / 100.0f);
  }
}

static uint32_t pick_food(void) {
  if (g_food_count == 0 || below(8) == 0)
    return below(3) ? 0 : 1000 + below(10);
  return g_food_ids[below((uint32_t)g_food_count)];
}

static void run_seed(int seed) {
  g_seed = seed;
  g_rng = 0x9E3779B97F4A7C15ull ^ ((uint64_t)seed * 0x100000001B3ull);
  if (!g_rng)
    g_rng = 1;

  item_database_init(0);
  food_system_init();
  add_foods();

  int null_every = below(3) == 0 ? 2 + (int)below(5) : 0;
  for (int s = 0; s < 2; s++) {
    memset(&g_mock[s], 0, sizeof g_mock[s]);
    g_mock[s].ui.create_element = mock_create;
    g_mock[s].ui.destroy_element = mock_destroy;
    g_mock[s].side = s;
    g_mock[s].null_every = null_every;
  }
  food_ui_context_t *c = c_ref_food_ui_create(&g_mock[0].ui);
  food_ui_context_t *r = food_ui_create((UIManager *)&g_mock[1].ui);

  for (g_step = 0; g_step < OPS; g_step++) {
    switch (below(10)) {
    case 0:
      g_op = "hide";
      c_ref_food_ui_hide_tooltip(c);
      food_ui_hide_tooltip(r);
      break;
    case 1:
      g_op = "destroy+create";
      c_ref_food_ui_destroy(c);
      food_ui_destroy(r);
      c = c_ref_food_ui_create(&g_mock[0].ui);
      r = food_ui_create(&g_mock[1].ui);
      break;
    default: {
      g_op = "show";
      uint32_t id = pick_food();
      Vec2 pos;
      memset(&pos, 0, sizeof pos);
      pos.x = rand_value();
      pos.y = rand_value();
      if (below(4) == 0) {
        pos.x = (float)below(1920);
        pos.y = (float)below(1080);
      }
      c_ref_food_ui_show_tooltip(c, id, pos);
      food_ui_show_tooltip(r, id, pos);
      break;
    }
    }
    compare_logs();
    compare_contexts(c, r);
  }
  c_ref_food_ui_destroy(c);
  food_ui_destroy(r);
  compare_logs();

  /* Null arguments. */
  g_op = "null";
  same_i(c_ref_food_ui_create(NULL) == NULL, food_ui_create(NULL) == NULL,
         "create(NULL)");
  c_ref_food_ui_destroy(NULL);
  food_ui_destroy(NULL);
  c_ref_food_ui_hide_tooltip(NULL);
  food_ui_hide_tooltip(NULL);

  food_system_shutdown();
  item_database_shutdown();
}

int main(void) {
  for (int seed = 0; seed < SEEDS; seed++)
    run_seed(seed);
  printf("food ui parity: %lu checks, %lu mismatches (%d seeds x %d ops)\n",
         g_checks, g_mismatches, SEEDS, OPS);
  if (PARITY_REPORT_ONLY)
    return 0;
  return g_mismatches ? 1 : 0;
}
