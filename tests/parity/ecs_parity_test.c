/*
 * ecs_parity_test.c
 *
 * Runs the original C ECS (src/engine/ecs/ecs.c) and the Rust port
 * (libengine_rs, rust/engine_ecs) side by side on the same random operation
 * sequences and compares everything a caller can observe:
 *
 *   - every return value (entities, bools, ids, stats, ComponentInfo fields,
 *     System fields);
 *   - the full world state after each step: World header fields, every
 *     entity record reachable through the API, and the bytes of every
 *     component;
 *   - query results (entity order and component bytes) for several
 *     all/any/none filters;
 *   - system callbacks: order, delta time, and what each callback's query
 *     sees, including callbacks that create entities re-entrantly;
 *   - every log message (level and formatted text);
 *   - save files byte for byte, and load results for intact and corrupted
 *     images.
 *
 * The build compiles ecs.c with -D<name>=c_ref_<name> for every exported
 * name (ENGINE_RS_ECS_SYMBOLS in cmake/rust.cmake), so this file calls the C
 * version as c_ref_<name> and the Rust version under the original name.
 *
 * Inputs avoid the few cases where ecs.c itself has undefined behavior, which
 * no port can match: component ids that were never registered, and
 * structural changes (adding a new component type to an entity or removing
 * one) after an entity was destroyed. ecs_destroy_entity leaves the entity in
 * its archetype, so a later swap-remove can point a reused id's record past
 * the end of its archetype. After a destroy the driver only does
 * non-structural operations until a save/load rebuilds the world.
 *
 * `ecs_parity_test --dump-save FILE` writes the save image of a fixed small
 * world to FILE. That file is committed as
 * rust/engine_ecs/tests/golden/ecs_world_c_reference.bin, and `cargo test`
 * checks that the Rust port writes the same bytes and loads it back.
 */

#include "core/logging/unified_logger.h"
#include "ecs/ecs.h"

#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifndef PARITY_REPORT_ONLY
#define PARITY_REPORT_ONLY 0
#endif

/* rust/engine_ecs/src/lib.rs asserts the same layout. */
_Static_assert(sizeof(Entity) == 4, "Entity layout");
#if UINTPTR_MAX == 0xFFFFFFFFFFFFFFFFu
_Static_assert(sizeof(World) == 64, "World layout");
_Static_assert(sizeof(ComponentInfo) == 64, "ComponentInfo layout");
_Static_assert(sizeof(QueryDesc) == 48, "QueryDesc layout");
_Static_assert(sizeof(SystemContext) == 32, "SystemContext layout");
_Static_assert(sizeof(System) == 96, "System layout");
_Static_assert(sizeof(WorldConfig) == 24, "WorldConfig layout");
_Static_assert(sizeof(WorldStats) == 40, "WorldStats layout");
#endif

/* ---- the original C implementation, renamed by the build ---- */
extern World *c_ref_g_ecs_world;
World *c_ref_ecs_world_create(const WorldConfig *config);
void c_ref_ecs_world_destroy(World *world);
WorldConfig c_ref_ecs_world_create_default_config(void);
Entity c_ref_ecs_create_entity(World *world);
void c_ref_ecs_destroy_entity(World *world, Entity entity);
Entity c_ref_ecs_get_entity_by_id(World *world, u32 id);
u32 c_ref_ecs_get_max_entity_id(World *world);
bool c_ref_ecs_is_valid(World *world, Entity entity);
bool c_ref_ecs_entity_exists(World *world, Entity entity);
bool c_ref_ecs_add_component(World *world, Entity entity, ECSComponentID id,
                             const void *data);
void *c_ref_ecs_get_component(World *world, Entity entity, ECSComponentID id);
bool c_ref_ecs_remove_component(World *world, Entity entity, ECSComponentID id);
bool c_ref_ecs_has_component(World *world, Entity entity, ECSComponentID id);
bool c_ref_ecs_set_component(World *world, Entity entity, ECSComponentID id,
                             const void *data);
ECSComponentID c_ref_ecs_register_component(World *world,
                                            const ComponentInfo *info);
ECSComponentID c_ref_ecs_register_component_simple(World *world,
                                                   const char *name, u32 size);
ECSComponentID c_ref_ecs_get_component_id(World *world, const char *name);
const ComponentInfo *c_ref_ecs_get_component_info(World *world,
                                                  ECSComponentID id);
WorldStats c_ref_ecs_world_get_stats(World *world);
Query *c_ref_ecs_query_create(World *world, const QueryDesc *desc);
void c_ref_ecs_query_destroy(World *world, Query *query);
void c_ref_ecs_query_reset(Query *query);
bool c_ref_ecs_query_next(Query *query, Entity *entity, void **components);
System *c_ref_ecs_system_create(World *world, const char *name,
                                SystemFunc execute, const QueryDesc *desc);
void c_ref_ecs_world_update(World *world, f32 delta_time);
void c_ref_ecs_system_destroy(World *world, System *system);
void c_ref_ecs_system_set_priority(World *world, System *system, u32 priority);
void c_ref_ecs_system_set_enabled(World *world, System *system, bool enabled);
bool c_ref_ecs_world_save(World *world, const char *path);
bool c_ref_ecs_world_load(World *world, const char *path);

/* ---- one API table per side ---- */
typedef struct {
  const char *name;
  World *(*world_create)(const WorldConfig *);
  void (*world_destroy)(World *);
  Entity (*create_entity)(World *);
  void (*destroy_entity)(World *, Entity);
  Entity (*get_entity_by_id)(World *, u32);
  u32 (*get_max_entity_id)(World *);
  bool (*is_valid)(World *, Entity);
  bool (*entity_exists)(World *, Entity);
  bool (*add_component)(World *, Entity, ECSComponentID, const void *);
  void *(*get_component)(World *, Entity, ECSComponentID);
  bool (*remove_component)(World *, Entity, ECSComponentID);
  bool (*has_component)(World *, Entity, ECSComponentID);
  bool (*set_component)(World *, Entity, ECSComponentID, const void *);
  ECSComponentID (*register_component)(World *, const ComponentInfo *);
  ECSComponentID (*register_component_simple)(World *, const char *, u32);
  ECSComponentID (*get_component_id)(World *, const char *);
  const ComponentInfo *(*get_component_info)(World *, ECSComponentID);
  WorldStats (*get_stats)(World *);
  Query *(*query_create)(World *, const QueryDesc *);
  void (*query_destroy)(World *, Query *);
  void (*query_reset)(Query *);
  bool (*query_next)(Query *, Entity *, void **);
  System *(*system_create)(World *, const char *, SystemFunc,
                           const QueryDesc *);
  void (*world_update)(World *, f32);
  void (*system_destroy)(World *, System *);
  void (*system_set_priority)(World *, System *, u32);
  void (*system_set_enabled)(World *, System *, bool);
  bool (*world_save)(World *, const char *);
  bool (*world_load)(World *, const char *);
} Api;

static const Api C_API = {
    "C",
    c_ref_ecs_world_create,
    c_ref_ecs_world_destroy,
    c_ref_ecs_create_entity,
    c_ref_ecs_destroy_entity,
    c_ref_ecs_get_entity_by_id,
    c_ref_ecs_get_max_entity_id,
    c_ref_ecs_is_valid,
    c_ref_ecs_entity_exists,
    c_ref_ecs_add_component,
    c_ref_ecs_get_component,
    c_ref_ecs_remove_component,
    c_ref_ecs_has_component,
    c_ref_ecs_set_component,
    c_ref_ecs_register_component,
    c_ref_ecs_register_component_simple,
    c_ref_ecs_get_component_id,
    c_ref_ecs_get_component_info,
    c_ref_ecs_world_get_stats,
    c_ref_ecs_query_create,
    c_ref_ecs_query_destroy,
    c_ref_ecs_query_reset,
    c_ref_ecs_query_next,
    c_ref_ecs_system_create,
    c_ref_ecs_world_update,
    c_ref_ecs_system_destroy,
    c_ref_ecs_system_set_priority,
    c_ref_ecs_system_set_enabled,
    c_ref_ecs_world_save,
    c_ref_ecs_world_load,
};

static const Api RUST_API = {
    "Rust",
    ecs_world_create,
    ecs_world_destroy,
    ecs_create_entity,
    ecs_destroy_entity,
    ecs_get_entity_by_id,
    ecs_get_max_entity_id,
    ecs_is_valid,
    ecs_entity_exists,
    ecs_add_component,
    ecs_get_component,
    ecs_remove_component,
    ecs_has_component,
    ecs_set_component,
    ecs_register_component,
    ecs_register_component_simple,
    ecs_get_component_id,
    ecs_get_component_info,
    ecs_world_get_stats,
    ecs_query_create,
    ecs_query_destroy,
    ecs_query_reset,
    ecs_query_next,
    ecs_system_create,
    ecs_world_update,
    ecs_system_destroy,
    ecs_system_set_priority,
    ecs_system_set_enabled,
    ecs_world_save,
    ecs_world_load,
};

/* ---- growable byte buffer: everything observable is appended here ---- */
typedef struct {
  unsigned char *data;
  size_t len, cap;
} Buf;

static void buf_put(Buf *b, const void *src, size_t n) {
  if (b->len + n > b->cap) {
    size_t cap = b->cap ? b->cap : 4096;
    while (cap < b->len + n)
      cap *= 2;
    b->data = realloc(b->data, cap);
    if (!b->data) {
      fprintf(stderr, "out of memory\n");
      exit(2);
    }
    b->cap = cap;
  }
  memcpy(b->data + b->len, src, n);
  b->len += n;
}

static void buf_u32(Buf *b, u32 v) { buf_put(b, &v, sizeof v); }

static void buf_str(Buf *b, const char *s) {
  if (!s) {
    buf_u32(b, 0xFFFFFFFFu);
    return;
  }
  u32 n = (u32)strlen(s);
  buf_u32(b, n);
  buf_put(b, s, n);
}

static u32 entity_bits(Entity e) {
  u32 v;
  memcpy(&v, &e, sizeof v);
  return v;
}

/* ---- logger: both sides call this; it records into the active side ---- */
static Buf *g_log;

void unified_logger_log(LogLevel level, LogCategory category, const char *file,
                        int line, const char *function, const char *format,
                        ...) {
  (void)category;
  (void)file;
  (void)line;
  (void)function;
  char text[1024];
  va_list args;
  va_start(args, format);
  vsnprintf(text, sizeof text, format, args);
  va_end(args);
  if (g_log) {
    buf_u32(g_log, (u32)level);
    buf_str(g_log, text);
  }
}

/* ---- deterministic generator ---- */
static u32 g_rng = 1;

static u32 rnd(void) {
  u32 x = g_rng;
  x ^= x << 13;
  x ^= x >> 17;
  x ^= x << 5;
  return g_rng = x;
}

static u32 below(u32 n) { return n ? rnd() % n : 0; }

/* ---- the component registry used by every world ----
 * HealthComponent and ItemComponent take their fixed ids (3 and 19) from
 * get_static_id_for_name, leaving unnamed slots in between; the rest are
 * appended after them. Registration order is fixed so a static name never
 * lands on a slot that is already in use (ecs.c would overwrite it). */
typedef struct {
  const char *name;
  u32 size;
} CompSpec;

static const CompSpec COMPS[] = {
    {"HealthComponent", 4}, {"ItemComponent", 40}, {"Position", 12},
    {"Flag", 1},            {"Matrix", 64},        {"Pair", 8},
};
#define NCOMP (sizeof COMPS / sizeof COMPS[0])

typedef struct {
  const Api *api;
  World *world;
  ECSComponentID ids[NCOMP];
  System *systems[160];
  u32 system_count;
  Buf log;
  Buf trace; /* system callback trace */
} Side;

static Side g_c, g_r;
static Side *g_active; /* the side whose callbacks are running */
static bool g_structural_ok;
static u32 g_fail;
static u32 g_checks;
static const char *g_phase = "";
static u32 g_seed, g_step;

static void report(const char *what) {
  g_fail++;
  if (g_fail <= 20)
    fprintf(stderr, "MISMATCH seed %u step %u (%s): %s\n", g_seed, g_step,
            g_phase, what);
}

static void check_bufs(const Buf *c, const Buf *r, const char *what) {
  g_checks++;
  if (c->len != r->len || memcmp(c->data, r->data, c->len) != 0) {
    char msg[160];
    size_t i = 0;
    while (i < c->len && i < r->len && c->data[i] == r->data[i])
      i++;
    snprintf(msg, sizeof msg, "%s differs (C %zu bytes, Rust %zu, first diff at %zu)",
             what, c->len, r->len, i);
    report(msg);
  }
}

static void check_u32(u32 c, u32 r, const char *what) {
  g_checks++;
  if (c != r) {
    char msg[160];
    snprintf(msg, sizeof msg, "%s: C %u, Rust %u", what, c, r);
    report(msg);
  }
}

/* Runs `stmt` once per side with that side's log active, then compares the
 * logs. `S` names the side inside the statement. Random choices must be
 * made before BOTH, or the two sides would draw different numbers. */
#define BOTH(S, ...)                                                            \
  do {                                                                         \
    Side *S = &g_c;                                                            \
    g_active = S;                                                              \
    g_log = &S->log;                                                           \
    __VA_ARGS__;                                                              \
    S = &g_r;                                                                  \
    g_active = S;                                                              \
    g_log = &S->log;                                                           \
    __VA_ARGS__;                                                              \
    g_log = NULL;                                                              \
    g_active = NULL;                                                           \
    check_bufs(&g_c.log, &g_r.log, "log messages");                            \
    g_c.log.len = g_r.log.len = 0;                                             \
  } while (0)

/* ---- observable state ---- */
static void snapshot_query(Side *s, Buf *b, const QueryDesc *desc) {
  Query *q = s->api->query_create(s->world, desc);
  buf_u32(b, q != NULL);
  if (!q)
    return;
  buf_u32(b, q->archetype_count);
  buf_u32(b, q->component_count);
  void *comps[8];
  Entity e;
  /* Two passes: query_next rewinds at the end. The second pass after a
   * query_reset in the middle. */
  for (int pass = 0; pass < 2; pass++) {
    u32 n = 0;
    memset(comps, 0, sizeof comps);
    while (s->api->query_next(q, &e, comps)) {
      buf_u32(b, entity_bits(e));
      for (u32 i = 0; i < desc->all_count; i++) {
        u32 size = 0;
        for (u32 k = 0; k < NCOMP; k++)
          if (s->ids[k] == desc->all_components[i])
            size = COMPS[k].size;
        if (comps[i])
          buf_put(b, comps[i], size);
        else
          buf_u32(b, 0xDEADu);
      }
      if (pass == 1 && ++n == 3) {
        s->api->query_reset(q);
        buf_u32(b, 0x5E5Eu);
        n = 100;
      }
    }
    buf_u32(b, 0xE0Fu);
  }
  s->api->query_destroy(s->world, q);
}

static void query_descs(Side *s, QueryDesc out[4], ECSComponentID types[3][4]) {
  /* all={Position}; all={Position,Pair} none={Flag}; any={Health,Item};
   * all={Matrix,Health} */
  types[0][0] = s->ids[2];
  types[0][1] = s->ids[5];
  types[1][0] = s->ids[3];
  types[2][0] = s->ids[0];
  types[2][1] = s->ids[1];
  types[2][2] = s->ids[4];
  types[2][3] = s->ids[0];
  memset(out, 0, 4 * sizeof(QueryDesc));
  out[0].all_components = types[0];
  out[0].all_count = 1;
  out[1].all_components = types[0];
  out[1].all_count = 2;
  out[1].none_components = types[1];
  out[1].none_count = 1;
  out[2].any_components = types[2];
  out[2].any_count = 2;
  out[3].all_components = &types[2][2];
  out[3].all_count = 2;
}

static void snapshot(Side *s, Buf *b) {
  World *w = s->world;
  buf_u32(b, w->config.max_entities);
  buf_u32(b, w->config.max_components);
  buf_u32(b, w->config.max_systems);
  buf_u32(b, w->entity_count);
  buf_u32(b, w->component_count);
  buf_u32(b, w->system_count);
  WorldStats st = s->api->get_stats(w);
  buf_put(b, &st, sizeof st);
  u32 max_id = s->api->get_max_entity_id(w);
  buf_u32(b, max_id);
  for (u32 id = 0; id <= max_id + 1; id++) {
    Entity e = s->api->get_entity_by_id(w, id);
    buf_u32(b, entity_bits(e));
    bool valid = s->api->is_valid(w, e);
    buf_u32(b, valid);
    buf_u32(b, s->api->entity_exists(w, e));
    if (!valid)
      continue;
    for (u32 k = 0; k < NCOMP; k++) {
      void *p = s->api->get_component(w, e, s->ids[k]);
      buf_u32(b, p != NULL);
      buf_u32(b, s->api->has_component(w, e, s->ids[k]));
      if (p)
        buf_put(b, p, COMPS[k].size);
    }
  }
  QueryDesc descs[4];
  ECSComponentID types[3][4];
  query_descs(s, descs, types);
  for (int i = 0; i < 4; i++)
    snapshot_query(s, b, &descs[i]);
}

static void compare_state(void) {
  Buf c = {0}, r = {0};
  BOTH(S, snapshot(S, S == &g_c ? &c : &r));
  check_bufs(&c, &r, "world state");
  free(c.data);
  free(r.data);
}

/* ---- systems: callbacks record what they see into the active side ---- */
static void trace_query(Query *q) {
  Side *s = g_active;
  buf_u32(&s->trace, q != NULL);
  if (!q)
    return;
  Entity e;
  void *comps[8] = {0};
  while (s->api->query_next(q, &e, comps)) {
    buf_u32(&s->trace, entity_bits(e));
    if (q->component_count > 0 && comps[0])
      buf_put(&s->trace, comps[0], 4); /* every component is >= 1 byte; the
                                          first in each system query is >= 4 */
  }
}

static void sys_a(SystemContext *ctx) {
  buf_str(&g_active->trace, "a");
  buf_put(&g_active->trace, &ctx->delta_time, sizeof ctx->delta_time);
  buf_u32(&g_active->trace, ctx->world == g_active->world);
  trace_query(ctx->query);
}

static void sys_b(SystemContext *ctx) {
  buf_str(&g_active->trace, "b");
  buf_u32(&g_active->trace, ctx->user_data == NULL);
  trace_query(ctx->query);
}

/* Re-entrant: creates an entity (and, when allowed, gives it a component)
 * from inside ecs_world_update. */
static void sys_spawn(SystemContext *ctx) {
  Side *s = g_active;
  buf_str(&s->trace, "spawn");
  Entity e = s->api->create_entity(ctx->world);
  buf_u32(&s->trace, entity_bits(e));
  if (g_structural_ok) {
    u32 hp = 1234;
    buf_u32(&s->trace, s->api->add_component(ctx->world, e, s->ids[0], &hp));
  }
  buf_u32(&s->trace, ctx->world->entity_count);
}

static const SystemFunc SYS_FUNCS[3] = {sys_a, sys_b, sys_spawn};
static ECSComponentID g_sys_types[2][2][2]; /* [side][desc][k] */
static QueryDesc g_sys_desc[2][2];

/* ---- world setup ---- */
static void register_all(Side *s, World *w, ECSComponentID *ids) {
  for (u32 k = 0; k < NCOMP; k++) {
    if (k == 4) {
      ComponentInfo info = {0};
      info.name = COMPS[k].name;
      info.size = COMPS[k].size;
      info.alignment = 16;
      ids[k] = s->api->register_component(w, &info);
    } else {
      ids[k] = s->api->register_component_simple(w, COMPS[k].name,
                                                 COMPS[k].size);
    }
  }
}

static void setup_sys_descs(Side *s, int side) {
  g_sys_types[side][0][0] = s->ids[0];
  g_sys_types[side][1][0] = s->ids[2];
  g_sys_types[side][1][1] = s->ids[3];
  memset(g_sys_desc[side], 0, sizeof g_sys_desc[side]);
  g_sys_desc[side][0].all_components = g_sys_types[side][0];
  g_sys_desc[side][0].all_count = 1;
  g_sys_desc[side][1].all_components = g_sys_types[side][1];
  g_sys_desc[side][1].all_count = 1;
  g_sys_desc[side][1].none_components = &g_sys_types[side][1][1];
  g_sys_desc[side][1].none_count = 1;
}

/* ---- the random driver ---- */
#define POOL 512
static Entity g_pool[POOL]; /* handles seen so far, including stale ones */
static u32 g_pool_len;

static Entity pick_entity(void) {
  u32 roll = below(20);
  if (roll == 0)
    return (Entity){0, 0};
  if (roll == 1)
    return (Entity){below(1u << 24), below(256)};
  if (g_pool_len == 0)
    return (Entity){1, 1};
  Entity e = g_pool[below(g_pool_len)];
  if (roll == 2)
    e.generation = (e.generation + 1) & 0xFF;
  return e;
}

static void remember(Entity e) {
  if (entity_bits(e) == 0)
    return;
  if (g_pool_len < POOL)
    g_pool[g_pool_len++] = e;
  else
    g_pool[below(POOL)] = e;
}

static void random_bytes(unsigned char *out, u32 n) {
  for (u32 i = 0; i < n; i++)
    out[i] = (unsigned char)rnd();
}

static const char *g_save_path = "ecs_parity_world.bin";

static bool read_file(const char *path, Buf *out) {
  out->len = 0;
  FILE *f = fopen(path, "rb");
  if (!f)
    return false;
  unsigned char tmp[4096];
  size_t n;
  while ((n = fread(tmp, 1, sizeof tmp, f)) > 0)
    buf_put(out, tmp, n);
  fclose(f);
  return true;
}

static void write_file(const char *path, const Buf *b) {
  FILE *f = fopen(path, "wb");
  if (!f)
    return;
  fwrite(b->data, 1, b->len, f);
  fclose(f);
}

static void new_worlds(u32 capacity) {
  WorldConfig cfg = {0};
  cfg.max_entities = capacity;
  cfg.max_systems = 50;
  BOTH(S, {
    S->world = S->api->world_create(capacity ? &cfg : NULL);
    register_all(S, S->world, S->ids);
    S->system_count = 0;
    S->trace.len = 0;
  });
  for (u32 k = 0; k < NCOMP; k++)
    check_u32(g_c.ids[k], g_r.ids[k], "registered component id");
  setup_sys_descs(&g_c, 0);
  setup_sys_descs(&g_r, 1);
  g_structural_ok = true;
  g_pool_len = 0;
}

/* Saves both worlds to the same path in turn and compares the bytes. Then
 * loads the image (intact or corrupted) into a fresh world on each side and
 * compares the result. On success the loaded worlds replace the current
 * ones. */
static void save_and_load(bool corrupt, bool into_current) {
  Buf c_img = {0}, r_img = {0};
  bool c_ok = false, r_ok = false;
  BOTH(S, {
    remove(g_save_path);
    bool ok = S->api->world_save(S->world, g_save_path);
    if (S == &g_c) {
      c_ok = ok;
      read_file(g_save_path, &c_img);
    } else {
      r_ok = ok;
      read_file(g_save_path, &r_img);
    }
  });
  check_u32(c_ok, r_ok, "save result");
  check_bufs(&c_img, &r_img, "save file bytes");
  remove(g_save_path);
  if (!c_ok) {
    free(c_img.data);
    free(r_img.data);
    return;
  }

  Buf img = c_img;
  if (corrupt && img.len > 0) {
    switch (below(4)) {
    case 0:
      img.len = below((u32)img.len); /* truncate */
      break;
    case 1:
      img.data[below((u32)img.len)] ^= (unsigned char)(1u << below(8));
      break;
    case 2: {
      unsigned char extra = (unsigned char)rnd();
      buf_put(&img, &extra, 1);
      break;
    }
    default:
      /* overwrite one u32 field with a small value */
      if (img.len >= 8) {
        u32 pos = 4 * below((u32)img.len / 4);
        u32 v = below(40);
        memcpy(img.data + pos, &v, 4);
      }
    }
  }
  write_file(g_save_path, &img);

  bool lc = false, lr = false;
  if (into_current) {
    BOTH(S, {
      bool ok = S->api->world_load(S->world, g_save_path);
      if (S == &g_c)
        lc = ok;
      else
        lr = ok;
    });
    check_u32(lc, lr, "load into current world");
    if (lc && lr)
      g_structural_ok = true;
  } else {
    World *fresh[2];
    BOTH(S, {
      WorldConfig cfg = {0};
      cfg.max_entities = S->world->config.max_entities;
      cfg.max_systems = 50;
      World *w = S->api->world_create(&cfg);
      ECSComponentID ids[NCOMP];
      register_all(S, w, ids);
      bool ok = S->api->world_load(w, g_save_path);
      if (S == &g_c) {
        lc = ok;
        fresh[0] = w;
      } else {
        lr = ok;
        fresh[1] = w;
      }
    });
    check_u32(lc, lr, "load into fresh world");
    /* The fresh world is now the most recently initialized one, which
     * query_next reads component sizes from, so it replaces the current
     * world even when the load failed. Systems stay with the old world. */
    BOTH(S, {
      S->api->world_destroy(S->world);
      S->world = fresh[S == &g_c ? 0 : 1];
      S->system_count = 0;
    });
    g_structural_ok = true; /* a fresh world, loaded or empty */
  }
  remove(g_save_path);
  free(c_img.data);
  free(r_img.data);
}

static void step(void) {
  u32 op = below(100);
  if (op < 14) {
    g_phase = "create_entity";
    Entity c, r;
    BOTH(S, {
      Entity e = S->api->create_entity(S->world);
      if (S == &g_c)
        c = e;
      else
        r = e;
    });
    check_u32(entity_bits(c), entity_bits(r), "create_entity");
    remember(c);
  } else if (op < 18) {
    g_phase = "destroy_entity";
    Entity e = pick_entity();
    BOTH(S, S->api->destroy_entity(S->world, e));
    g_structural_ok = false;
  } else if (op < 40) {
    g_phase = "add_component";
    Entity e = pick_entity();
    u32 k = below(NCOMP);
    unsigned char data[64];
    random_bytes(data, sizeof data);
    bool with_data = below(8) != 0;
    bool use_add = below(2) != 0;
    bool allowed = g_structural_ok;
    if (!allowed) {
      /* Only overwrite a component the entity already has. */
      bool has_c = c_ref_ecs_has_component(g_c.world, e, g_c.ids[k]);
      bool has_r = ecs_has_component(g_r.world, e, g_r.ids[k]);
      check_u32(has_c, has_r, "has_component before overwrite");
      allowed = has_c && has_r;
    }
    if (allowed) {
      bool c = false, r = false;
      BOTH(S, {
        bool ok = (use_add ? S->api->add_component : S->api->set_component)(
            S->world, e, S->ids[k], with_data ? data : NULL);
        if (S == &g_c)
          c = ok;
        else
          r = ok;
      });
      check_u32(c, r, "add/set_component");
    }
  } else if (op < 50) {
    g_phase = "remove_component";
    if (g_structural_ok) {
      Entity e = pick_entity();
      u32 k = below(NCOMP);
      bool c = false, r = false;
      BOTH(S, {
        bool ok = S->api->remove_component(S->world, e, S->ids[k]);
        if (S == &g_c)
          c = ok;
        else
          r = ok;
      });
      check_u32(c, r, "remove_component");
    }
  } else if (op < 60) {
    g_phase = "get_component";
    Entity e = pick_entity();
    u32 k = below(NCOMP);
    Buf c = {0}, r = {0};
    BOTH(S, {
      Buf *b = S == &g_c ? &c : &r;
      void *p = S->api->get_component(S->world, e, S->ids[k]);
      buf_u32(b, p != NULL);
      if (p)
        buf_put(b, p, COMPS[k].size);
      buf_u32(b, S->api->is_valid(S->world, e));
    });
    check_bufs(&c, &r, "get_component");
    free(c.data);
    free(r.data);
  } else if (op < 66) {
    g_phase = "registry";
    Buf c = {0}, r = {0};
    u32 k = below(NCOMP);
    u32 probe = below(30);
    const char *names[] = {"Position", "Nope", "HealthComponent",
                           "TransformComponent", NULL};
    const char *name = names[below(5)];
    BOTH(S, {
      Buf *b = S == &g_c ? &c : &r;
      buf_u32(b, S->api->register_component_simple(S->world, COMPS[k].name,
                                                   COMPS[k].size));
      buf_u32(b, S->api->get_component_id(S->world, name));
      const ComponentInfo *info = S->api->get_component_info(S->world, probe);
      buf_u32(b, info != NULL);
      if (info) {
        buf_u32(b, info->type);
        buf_str(b, info->name);
        buf_u32(b, info->size);
        buf_u32(b, info->alignment);
        buf_u32(b, info->is_tag);
      }
      WorldStats st = S->api->get_stats(S->world);
      buf_put(b, &st, sizeof st);
    });
    check_bufs(&c, &r, "registry");
    free(c.data);
    free(r.data);
  } else if (op < 76) {
    g_phase = "systems";
    u32 what = below(6);
    u32 idx = g_c.system_count ? below(g_c.system_count) : 0;
    Buf c = {0}, r = {0};
    if (what <= 1 || g_c.system_count == 0) {
      u32 f = below(3);
      int d = (int)below(3) - 1; /* -1: no query */
      const char *name = below(5) ? "sys" : NULL;
      BOTH(S, {
        Buf *b = S == &g_c ? &c : &r;
        System *sys = S->api->system_create(
            S->world, name, SYS_FUNCS[f],
            d < 0 ? NULL : &g_sys_desc[S == &g_c ? 0 : 1][d]);
        buf_u32(b, sys != NULL);
        if (sys) {
          buf_str(b, sys->name);
          buf_u32(b, sys->priority);
          buf_u32(b, sys->enabled);
          buf_u32(b, sys->query.all_count);
          buf_u32(b, sys->query.none_count);
        }
        if (S->system_count < 160)
          S->systems[S->system_count++] = sys;
      });
    } else if (what == 2) {
      BOTH(S, S->api->system_destroy(S->world, S->systems[idx]));
    } else if (what == 3) {
      bool en = below(2);
      BOTH(S, S->api->system_set_enabled(S->world, S->systems[idx], en));
    } else if (what == 4) {
      u32 pr = below(10);
      BOTH(S, S->api->system_set_priority(S->world, S->systems[idx], pr));
    } else {
      /* destroy a pointer that is not a slot start; must be ignored */
      BOTH(S, {
        if (S->systems[idx])
          S->api->system_destroy(
              S->world, (System *)((char *)S->systems[idx] + 8));
      });
    }
    BOTH(S, {
      Buf *b = S == &g_c ? &c : &r;
      buf_u32(b, S->world->system_count);
      WorldStats st = S->api->get_stats(S->world);
      buf_u32(b, st.system_count);
      if (S->system_count && S->systems[idx]) {
        System *sys = S->systems[idx];
        buf_str(b, sys->execute ? sys->name : "(free)");
        buf_u32(b, sys->priority);
        buf_u32(b, sys->enabled);
      }
    });
    check_bufs(&c, &r, "systems");
    free(c.data);
    free(r.data);
  } else if (op < 86) {
    g_phase = "world_update";
    f32 dt = (f32)below(100) / 1000.0f;
    BOTH(S, {
      S->trace.len = 0;
      S->api->world_update(S->world, dt);
    });
    check_bufs(&g_c.trace, &g_r.trace, "system callbacks");
  } else if (op < 92) {
    g_phase = "save/load";
    save_and_load(below(3) == 0, below(2) == 0);
  } else {
    g_phase = "compare state";
    compare_state();
  }
}

static void run_seed(u32 seed, u32 steps) {
  g_seed = seed;
  g_rng = seed * 2654435761u + 1;
  static const u32 capacities[] = {0, 64, 300, 2000};
  g_phase = "create worlds";
  new_worlds(capacities[seed % 4]);
  for (g_step = 0; g_step < steps; g_step++) {
    step();
    if (g_step % 50 == 49) {
      g_phase = "periodic state";
      compare_state();
    }
  }
  g_phase = "final state";
  compare_state();
  save_and_load(false, false);
  compare_state();
  BOTH(S, S->api->world_destroy(S->world));
}

/* ---- the fixed world behind the committed golden save file ----
 * rust/engine_ecs/tests/golden.rs builds the same world. */
static int dump_save(const char *path) {
  World *w = c_ref_ecs_world_create(NULL);
  ECSComponentID health =
      c_ref_ecs_register_component_simple(w, "HealthComponent", 4);
  ECSComponentID pos = c_ref_ecs_register_component_simple(w, "Position", 12);
  ECSComponentID tag = c_ref_ecs_register_component_simple(w, "Tag", 1);
  Entity e[6];
  for (int i = 0; i < 6; i++)
    e[i] = c_ref_ecs_create_entity(w);
  for (int i = 0; i < 6; i++) {
    int hp = 100 + i;
    float p[3] = {(float)i, (float)i * 0.5f, -1.0f};
    unsigned char t = (unsigned char)(0xA0 + i);
    if (i % 2 == 0)
      c_ref_ecs_add_component(w, e[i], health, &hp);
    if (i % 3 != 2)
      c_ref_ecs_add_component(w, e[i], pos, p);
    if (i == 4)
      c_ref_ecs_add_component(w, e[i], tag, &t);
  }
  c_ref_ecs_remove_component(w, e[0], health);
  c_ref_ecs_destroy_entity(w, e[5]);
  bool ok = c_ref_ecs_world_save(w, path);
  c_ref_ecs_world_destroy(w);
  if (!ok) {
    fprintf(stderr, "save to %s failed\n", path);
    return 1;
  }
  printf("wrote %s\n", path);
  return 0;
}

int main(int argc, char **argv) {
  if (argc == 3 && strcmp(argv[1], "--dump-save") == 0)
    return dump_save(argv[2]);

  g_c.api = &C_API;
  g_r.api = &RUST_API;
  const u32 seeds = 200, steps = 1500;
  for (u32 seed = 1; seed <= seeds; seed++)
    run_seed(seed, steps);

  printf("ecs parity: %u seeds x %u random steps, %u comparisons, %u "
         "mismatches\n",
         seeds, steps, g_checks, g_fail);
  free(g_c.log.data);
  free(g_r.log.data);
  free(g_c.trace.data);
  free(g_r.trace.data);
  if (g_fail && !PARITY_REPORT_ONLY)
    return 1;
  return 0;
}
