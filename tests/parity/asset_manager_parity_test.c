/*
 * asset_manager_parity_test.c
 *
 * Runs the original asset manager (src/engine/core/resource/asset_manager.c,
 * built with its exported names renamed to c_ref_*) and the Rust port
 * (rust/engine_core_asset_manager) on the same seeded operation sequences and
 * compares them operation by operation.
 *
 * The module's outside calls are stubbed here and recorded, identically for
 * both sides:
 *   - unified_logger_log: level, category, C function name (any c_ref_
 *     prefix removed), format and the fully formatted message;
 *   - the VFS (vfs_exists/open/size/read/close): a scripted file table, the
 *     same for both sides. Each path may be missing, fail to open, have a
 *     size of 0, a small size, or a size calloc cannot satisfy, and may read
 *     short. Files are identified by per-side open order, buffers by size;
 *   - the instance registry (asset_instance_registry_*): every call is
 *     recorded (registry identified as "this manager's", assets by slot) and
 *     then forwarded to the real src/engine/core/resource/asset_instance.c,
 *     included below under real_* names, so instance lookups return real
 *     results.
 * Every return value is recorded (assets by slot index, instances by index
 * in the manager's registry with their contents). After every operation the
 * whole manager is compared field by field through the C header's layout:
 * count, capacity, vfs, ecs_world, the never-set fields (thread pool,
 * watcher, callbacks, LOD config, mutex bytes), the registry, and every asset
 * slot up to capacity (id and path bytes, type, size, loaded, ref_count, and
 * data: the same driver buffer for registered assets, equal bytes for loaded
 * ones).
 *
 * Inputs: capacities 0..6 and 40, NULL managers and NULL VFS, ids that
 * repeat (same text at different addresses), the empty id, a 200-byte id and
 * a 300-byte path (truncated by strncpy), registered assets whose 128-byte id
 * has no NUL (strcmp then reads into the path), types including negatives,
 * ref counts including 0 and UINT32_MAX (retain wraps, release stops at 0),
 * filling to capacity, and every stub entry point with arbitrary arguments
 * (LODConfig, Vec3 and Quat by value).
 *
 * Not generated (C crashes): asset_manager_load with a NULL id or path that
 * reaches strncpy.
 */

#include "core/asset_manager.h"
#include "core/logging/unified_logger.h"

#include <stdarg.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifndef PARITY_REPORT_ONLY
#define PARITY_REPORT_ONLY 0
#endif

/* ---- the real instance registry, under real_* names ---------------------- */

#define asset_instance_registry_init real_registry_init
#define asset_instance_registry_destroy real_registry_destroy
#define asset_instance_registry_create real_registry_create
#define asset_instance_registry_destroy_instance real_registry_destroy_instance
#define asset_instance_registry_get real_registry_get
#define asset_instance_registry_get_instances_for_asset real_registry_get_instances_for_asset
#include "core/resource/asset_instance.c"
#undef asset_instance_registry_init
#undef asset_instance_registry_destroy
#undef asset_instance_registry_create
#undef asset_instance_registry_destroy_instance
#undef asset_instance_registry_get
#undef asset_instance_registry_get_instances_for_asset

/* ---- the C reference (renamed) ------------------------------------------ */

#define DECL(name) c_ref_##name
AssetManager *DECL(asset_manager_create)(u32, World *, VFS *);
void DECL(asset_manager_destroy)(AssetManager *);
Asset *DECL(asset_manager_load)(AssetManager *, const char *, AssetType, const char *);
Asset *DECL(asset_manager_get)(AssetManager *, const char *);
void DECL(asset_manager_unload)(AssetManager *, const char *);
void DECL(asset_manager_retain)(Asset *);
void DECL(asset_manager_release)(Asset *);
void DECL(asset_manager_register_asset)(AssetManager *, Asset *);
void DECL(asset_manager_preload)(AssetManager *, const char *);
void DECL(asset_manager_report)(AssetManager *);
void DECL(asset_manager_enable_hot_reload)(AssetManager *, const char *);
void DECL(asset_manager_disable_hot_reload)(AssetManager *);
void DECL(asset_manager_register_reload_callback)(AssetManager *, const char *,
                                                  AssetReloadCallback, void *);
void DECL(asset_manager_reload_asset)(AssetManager *, const char *);
void DECL(asset_manager_update)(AssetManager *);
void DECL(asset_manager_preload_async)(AssetManager *, const char *,
                                       LoadingProgressCallback, void *);
void DECL(asset_manager_set_lod_config)(AssetManager *, LODConfig);
void DECL(asset_manager_enable_lod)(AssetManager *, bool);
Asset *DECL(asset_manager_get_mesh_lod)(AssetManager *, const char *, LODLevel);
Asset *DECL(asset_manager_get_texture_lod)(AssetManager *, const char *, u32);
AssetInstance *DECL(asset_manager_create_instance)(AssetManager *, const char *,
                                                   Vec3, Quat);
void DECL(asset_manager_destroy_instance)(AssetManager *, uint32_t);
AssetInstance *DECL(asset_manager_get_instance)(AssetManager *, uint32_t);
uint32_t DECL(asset_manager_get_instances_for_asset)(AssetManager *, const char *,
                                                     AssetInstance **, uint32_t);

/* ---- recording ------------------------------------------------------------ */

#define MAX_EVENTS 96
#define EVENT_LEN 320

typedef struct {
  char ev[MAX_EVENTS][EVENT_LEN];
  int n;
  int overflow;
} Stream;

static Stream g_stream[2];
static int g_side; /* 0 = C reference, 1 = Rust */
static AssetManager *g_mgr[2];

static void rec(const char *fmt, ...) {
  Stream *s = &g_stream[g_side];
  if (s->n >= MAX_EVENTS) {
    s->overflow++;
    return;
  }
  va_list ap;
  va_start(ap, fmt);
  vsnprintf(s->ev[s->n], EVENT_LEN, fmt, ap);
  va_end(ap);
  s->n++;
}

/* ---- driver-owned objects -------------------------------------------------- */

static char g_vfs_obj[2];   /* two fake VFS handles, shared by both sides */
static char g_world_obj[2]; /* two fake World handles */
static unsigned char g_src_data[4][16];

#define N_SRC 4
static Asset g_src[N_SRC]; /* assets handed to register_asset */

static const char *vfs_name(const void *v) {
  if (!v)
    return "NULL";
  if (v == &g_vfs_obj[0])
    return "vfs0";
  if (v == &g_vfs_obj[1])
    return "vfs1";
  return "vfs?";
}

static void desc_asset(char *out, size_t n, const AssetManager *m, const Asset *a) {
  if (!a) {
    snprintf(out, n, "NULL");
    return;
  }
  if (m && m->assets && a >= m->assets && a < m->assets + m->capacity) {
    snprintf(out, n, "slot%d", (int)(a - m->assets));
    return;
  }
  for (int k = 0; k < N_SRC; k++)
    if (a == &g_src[k]) {
      snprintf(out, n, "src%d", k);
      return;
    }
  snprintf(out, n, "asset?");
}

static void desc_data(char *out, size_t n, const void *d) {
  if (!d) {
    snprintf(out, n, "NULL");
    return;
  }
  for (int k = 0; k < 4; k++)
    if (d == g_src_data[k]) {
      snprintf(out, n, "srcdata%d", k);
      return;
    }
  snprintf(out, n, "heap");
}

static void desc_reg(char *out, size_t n, const AssetInstanceRegistry *r) {
  AssetManager *m = g_mgr[g_side];
  if (m && r == &m->instance_registry)
    snprintf(out, n, "reg(mgr)");
  else
    snprintf(out, n, "reg?");
}

static void desc_inst(char *out, size_t n, const AssetInstance *i) {
  AssetManager *m = g_mgr[g_side];
  if (!i) {
    snprintf(out, n, "NULL");
    return;
  }
  if (m && m->instance_registry.instances && i >= m->instance_registry.instances &&
      i < m->instance_registry.instances + m->instance_registry.capacity) {
    char a[32];
    desc_asset(a, sizeof a, m, i->source_asset);
    snprintf(out, n, "inst%d{id=%u src=%s ent=%u tc=%u act=%d}",
             (int)(i - m->instance_registry.instances), i->instance_id, a,
             i->entity_id, i->transform_component_id, (int)i->is_active);
    return;
  }
  snprintf(out, n, "inst?");
}

/* ---- logger stub ---------------------------------------------------------- */

void unified_logger_log(LogLevel level, LogCategory category, const char *file,
                        int line, const char *function, const char *format, ...) {
  (void)file;
  (void)line;
  const char *fn = function ? function : "(null)";
  if (strncmp(fn, "c_ref_", 6) == 0)
    fn += 6;
  char msg[256];
  va_list ap;
  va_start(ap, format);
  vsnprintf(msg, sizeof msg, format, ap);
  va_end(ap);
  rec("log %d %d %s [%s] %s", (int)level, (int)category, fn, format, msg);
}

/* ---- VFS stub: a scripted file table ------------------------------------- */

#define N_PATHS 8
static char g_long_path[301];
static const char *g_paths[N_PATHS + 1]; /* last one stays NULL */

typedef struct {
  bool exists;
  bool open_fails;
  u64 size;
  bool short_read;
} FileScript;
static FileScript g_script[N_PATHS + 1];

typedef struct {
  int path_index;
  int open_seq;
  bool open;
} FakeFile;
#define MAX_FILES 4096
static FakeFile g_files[2][MAX_FILES];
static int g_file_count[2];

static int path_index(const char *p) {
  if (!p)
    return N_PATHS;
  for (int i = 0; i < N_PATHS; i++)
    if (strcmp(p, g_paths[i]) == 0)
      return i;
  return -1;
}

bool vfs_exists(VFS *vfs, const char *path) {
  int i = path_index(path);
  bool r = vfs && i >= 0 && i < N_PATHS && g_script[i].exists;
  rec("vfs_exists %s path%d -> %d", vfs_name(vfs), i, (int)r);
  return r;
}

VFSFile *vfs_open(VFS *vfs, const char *path, VFSMode mode) {
  int i = path_index(path);
  bool ok = vfs && i >= 0 && i < N_PATHS && !g_script[i].open_fails &&
            g_file_count[g_side] < MAX_FILES;
  if (!ok) {
    rec("vfs_open %s path%d mode%d -> NULL", vfs_name(vfs), i, (int)mode);
    return NULL;
  }
  int k = g_file_count[g_side]++;
  g_files[g_side][k] = (FakeFile){i, k, true};
  rec("vfs_open %s path%d mode%d -> file%d", vfs_name(vfs), i, (int)mode, k);
  return (VFSFile *)&g_files[g_side][k];
}

static FakeFile *as_file(VFSFile *f, int *k) {
  FakeFile *ff = (FakeFile *)f;
  if (ff >= g_files[g_side] && ff < g_files[g_side] + MAX_FILES) {
    *k = (int)(ff - g_files[g_side]);
    return ff;
  }
  *k = -1;
  return NULL;
}

void vfs_close(VFSFile *file) {
  int k;
  FakeFile *f = as_file(file, &k);
  rec("vfs_close file%d open=%d", k, f ? (int)f->open : -1);
  if (f)
    f->open = false;
}

u64 vfs_size(VFSFile *file) {
  int k;
  FakeFile *f = as_file(file, &k);
  u64 s = f ? g_script[f->path_index].size : 0;
  rec("vfs_size file%d -> %llu", k, (unsigned long long)s);
  return s;
}

static unsigned char content_byte(int path, u64 i) {
  return (unsigned char)(path * 37 + (int)(i * 11) + 5);
}

u64 vfs_read(VFSFile *file, void *buffer, u64 size) {
  int k;
  FakeFile *f = as_file(file, &k);
  u64 r = 0;
  if (f && buffer) {
    for (u64 i = 0; i < size; i++)
      ((unsigned char *)buffer)[i] = content_byte(f->path_index, i);
    r = g_script[f->path_index].short_read ? (size ^ 1) : size;
  }
  rec("vfs_read file%d buf=%s size=%llu -> %llu", k, buffer ? "ok" : "NULL",
      (unsigned long long)size, (unsigned long long)r);
  return r;
}

/* ---- instance registry: record, then forward to the real one ------------- */

void asset_instance_registry_init(AssetInstanceRegistry *r, uint32_t cap) {
  char d[32];
  desc_reg(d, sizeof d, r);
  rec("reg_init %s cap=%u", d, cap);
  real_registry_init(r, cap);
}

void asset_instance_registry_destroy(AssetInstanceRegistry *r) {
  char d[32];
  desc_reg(d, sizeof d, r);
  rec("reg_destroy %s count=%u", d, r ? r->count : 0);
  real_registry_destroy(r);
}

AssetInstance *asset_instance_registry_create(AssetInstanceRegistry *r, Asset *a) {
  char d[32], ad[32], id[160];
  desc_reg(d, sizeof d, r);
  desc_asset(ad, sizeof ad, g_mgr[g_side], a);
  AssetInstance *i = real_registry_create(r, a);
  desc_inst(id, sizeof id, i);
  rec("reg_create %s %s -> %s", d, ad, id);
  return i;
}

void asset_instance_registry_destroy_instance(AssetInstanceRegistry *r, uint32_t id) {
  char d[32];
  desc_reg(d, sizeof d, r);
  rec("reg_destroy_instance %s id=%u", d, id);
  real_registry_destroy_instance(r, id);
}

AssetInstance *asset_instance_registry_get(AssetInstanceRegistry *r, uint32_t id) {
  char d[32], idesc[160];
  desc_reg(d, sizeof d, r);
  AssetInstance *i = real_registry_get(r, id);
  desc_inst(idesc, sizeof idesc, i);
  rec("reg_get %s id=%u -> %s", d, id, idesc);
  return i;
}

uint32_t asset_instance_registry_get_instances_for_asset(AssetInstanceRegistry *r,
                                                         const char *asset_id,
                                                         AssetInstance **out,
                                                         uint32_t max) {
  char d[32];
  desc_reg(d, sizeof d, r);
  uint32_t n = real_registry_get_instances_for_asset(r, asset_id, out, max);
  rec("reg_for_asset %s id=%s out=%s max=%u -> %u", d, asset_id ? asset_id : "NULL",
      out ? "ok" : "NULL", max, n);
  return n;
}

/* ---- the two sides behind one interface ---------------------------------- */

typedef struct {
  AssetManager *(*create)(u32, World *, VFS *);
  void (*destroy)(AssetManager *);
  Asset *(*load)(AssetManager *, const char *, AssetType, const char *);
  Asset *(*get)(AssetManager *, const char *);
  void (*unload)(AssetManager *, const char *);
  void (*retain)(Asset *);
  void (*release)(Asset *);
  void (*register_asset)(AssetManager *, Asset *);
  void (*preload)(AssetManager *, const char *);
  void (*report)(AssetManager *);
  void (*enable_hot_reload)(AssetManager *, const char *);
  void (*disable_hot_reload)(AssetManager *);
  void (*register_reload_callback)(AssetManager *, const char *, AssetReloadCallback,
                                   void *);
  void (*reload_asset)(AssetManager *, const char *);
  void (*update)(AssetManager *);
  void (*preload_async)(AssetManager *, const char *, LoadingProgressCallback, void *);
  void (*set_lod_config)(AssetManager *, LODConfig);
  void (*enable_lod)(AssetManager *, bool);
  Asset *(*get_mesh_lod)(AssetManager *, const char *, LODLevel);
  Asset *(*get_texture_lod)(AssetManager *, const char *, u32);
  AssetInstance *(*create_instance)(AssetManager *, const char *, Vec3, Quat);
  void (*destroy_instance)(AssetManager *, uint32_t);
  AssetInstance *(*get_instance)(AssetManager *, uint32_t);
  uint32_t (*get_instances_for_asset)(AssetManager *, const char *, AssetInstance **,
                                      uint32_t);
} Api;

#define API(prefix)                                                                  \
  {prefix##asset_manager_create, prefix##asset_manager_destroy,                     \
   prefix##asset_manager_load, prefix##asset_manager_get,                           \
   prefix##asset_manager_unload, prefix##asset_manager_retain,                      \
   prefix##asset_manager_release, prefix##asset_manager_register_asset,             \
   prefix##asset_manager_preload, prefix##asset_manager_report,                     \
   prefix##asset_manager_enable_hot_reload, prefix##asset_manager_disable_hot_reload, \
   prefix##asset_manager_register_reload_callback, prefix##asset_manager_reload_asset, \
   prefix##asset_manager_update, prefix##asset_manager_preload_async,               \
   prefix##asset_manager_set_lod_config, prefix##asset_manager_enable_lod,          \
   prefix##asset_manager_get_mesh_lod, prefix##asset_manager_get_texture_lod,       \
   prefix##asset_manager_create_instance, prefix##asset_manager_destroy_instance,   \
   prefix##asset_manager_get_instance, prefix##asset_manager_get_instances_for_asset}

static const Api g_api[2] = {API(c_ref_), API()};

/* ---- random -------------------------------------------------------------- */

static uint64_t g_rng;
static uint32_t rnd(void) {
  g_rng ^= g_rng << 13;
  g_rng ^= g_rng >> 7;
  g_rng ^= g_rng << 17;
  return (uint32_t)(g_rng >> 11);
}
static uint32_t below(uint32_t n) { return rnd() % n; }

/* ---- id pool ------------------------------------------------------------- */

#define N_IDS 7
static char g_long_id[201];
static char g_dup_a[2]; /* "a" at a second address */
static const char *g_ids[N_IDS];

static void init_pools(void) {
  memset(g_long_id, 'L', 200);
  g_long_id[200] = 0;
  memset(g_long_path, 'P', 300);
  g_long_path[300] = 0;
  strcpy(g_dup_a, "a");
  const char *ids[N_IDS] = {"a", "b", "c", "", g_long_id, g_dup_a, "tex/stone"};
  memcpy(g_ids, ids, sizeof ids);
  const char *paths[N_PATHS] = {"a.png",       "b.obj", "c.wav",      "",
                                g_long_path, "d.cfg", "missing.bin", "e.dat"};
  memcpy(g_paths, paths, sizeof paths);
  g_paths[N_PATHS] = NULL;
  for (int k = 0; k < 4; k++)
    for (int j = 0; j < 16; j++)
      g_src_data[k][j] = (unsigned char)(k * 16 + j);
}

static void rescript(int i) {
  FileScript *s = &g_script[i];
  s->exists = below(6) != 0;
  s->open_fails = below(7) == 0;
  switch (below(8)) {
  case 0:
    s->size = 0;
    break;
  case 1:
    s->size = ((u64)1 << 62) + below(1000); /* calloc fails */
    break;
  default:
    s->size = 1 + below(48);
    break;
  }
  s->short_read = below(5) == 0;
}

static void make_src(int k) {
  Asset *a = &g_src[k];
  memset(a, 0, sizeof *a);
  switch (below(4)) {
  case 0: /* 128 bytes, no NUL: strcmp continues into path */
    memset(a->id, 'Z', sizeof a->id);
    break;
  default:
    strncpy(a->id, g_ids[below(N_IDS)], sizeof a->id - 1);
    break;
  }
  snprintf(a->path, sizeof a->path, "reg/%u", below(100));
  a->type = (AssetType)((int)below(14) - 2);
  a->data = below(3) ? (void *)g_src_data[below(4)] : NULL;
  a->size = below(4) == 0 ? 0xFFFFFFFFu : below(16);
  a->loaded = below(2);
  switch (below(4)) {
  case 0:
    a->ref_count = 0;
    break;
  case 1:
    a->ref_count = 0xFFFFFFFFu;
    break;
  default:
    a->ref_count = below(5);
    break;
  }
}

/* ---- comparison ---------------------------------------------------------- */

static long g_mismatch_ops, g_ops, g_events, g_state_checks, g_seeds_bad;
static long g_loads_ok, g_loads_fail, g_registered, g_instances;
static int g_printed;

static bool same_stream(void) {
  if (g_stream[0].n != g_stream[1].n || g_stream[0].overflow != g_stream[1].overflow)
    return false;
  for (int i = 0; i < g_stream[0].n; i++)
    if (strcmp(g_stream[0].ev[i], g_stream[1].ev[i]) != 0)
      return false;
  return true;
}

static void slot_desc(char *out, size_t n, const AssetManager *m, const Asset *a) {
  char dd[16];
  desc_data(dd, sizeof dd, a->data);
  unsigned long h = 5381;
  if (a->data && strcmp(dd, "heap") == 0)
    for (u32 i = 0; i < a->size && i < 4096; i++)
      h = h * 33 + ((const unsigned char *)a->data)[i];
  unsigned long hid = 5381, hpath = 5381;
  for (size_t i = 0; i < sizeof a->id; i++)
    hid = hid * 33 + (unsigned char)a->id[i];
  for (size_t i = 0; i < sizeof a->path; i++)
    hpath = hpath * 33 + (unsigned char)a->path[i];
  (void)m;
  snprintf(out, n, "id#%lx path#%lx type=%d data=%s/%lx size=%u loaded=%d rc=%u", hid,
           hpath, (int)a->type, dd, h, a->size, (int)a->loaded, a->ref_count);
}

/* Appends the manager's full state to the current side's stream. */
static void snapshot(void) {
  AssetManager *m = g_mgr[g_side];
  if (!m) {
    rec("state NULL");
    return;
  }
  g_state_checks++;
  LODConfig zero_lod;
  memset(&zero_lod, 0, sizeof zero_lod);
  const unsigned char *mx = (const unsigned char *)&m->mutex;
  int mutex_nonzero = 0;
  for (size_t i = 0; i < sizeof m->mutex; i++)
    mutex_nonzero |= mx[i];
  rec("state count=%u cap=%u assets=%s vfs=%s world=%s tp=%p w=%p cb=%p %u/%u "
      "lod=%d lod_en=%d mutex=%d",
      m->count, m->capacity, m->assets ? "ok" : "NULL", vfs_name(m->vfs),
      m->ecs_world == (World *)&g_world_obj[0]   ? "w0"
      : m->ecs_world == (World *)&g_world_obj[1] ? "w1"
      : m->ecs_world                             ? "w?"
                                                 : "NULL",
      (void *)m->thread_pool, (void *)m->watcher, (void *)m->reload_callbacks,
      m->callback_count, m->callback_capacity,
      memcmp(&m->lod_config, &zero_lod, sizeof zero_lod) != 0, (int)m->lod_enabled,
      mutex_nonzero);
  const AssetInstanceRegistry *r = &m->instance_registry;
  rec("reg cap=%u count=%u next=%u inst=%s", r->capacity, r->count, r->next_id,
      r->instances ? "ok" : "NULL");
  for (u32 i = 0; i < r->count && r->instances; i++) {
    char d[160];
    desc_inst(d, sizeof d, &r->instances[i]);
    rec("  %s", d);
  }
  for (u32 i = 0; i < m->capacity && m->assets; i++) {
    char d[200];
    slot_desc(d, sizeof d, m, &m->assets[i]);
    rec("  slot%u %s", i, d);
  }
}

static void report_mismatch(uint64_t seed, int op, const char *what) {
  g_mismatch_ops++;
  if (g_printed >= 6)
    return;
  g_printed++;
  printf("MISMATCH seed=%llu op=%d (%s) events C=%d Rust=%d\n", (unsigned long long)seed,
         op, what, g_stream[0].n, g_stream[1].n);
  int n = g_stream[0].n > g_stream[1].n ? g_stream[0].n : g_stream[1].n;
  int shown = 0;
  for (int i = 0; i < n && shown < 8; i++) {
    const char *a = i < g_stream[0].n ? g_stream[0].ev[i] : "(none)";
    const char *b = i < g_stream[1].n ? g_stream[1].ev[i] : "(none)";
    if (strcmp(a, b) != 0) {
      printf("  [%d] C:    %s\n  [%d] Rust: %s\n", i, a, i, b);
      shown++;
    }
  }
}

/* Frees what destroy leaks (the asset array and loaded data). */
static void free_leaks(Asset *assets, u32 count) {
  if (!assets)
    return;
  for (u32 i = 0; i < count; i++) {
    char dd[16];
    desc_data(dd, sizeof dd, assets[i].data);
    if (strcmp(dd, "heap") == 0) {
      /* A registered copy of a loaded slot never happens (register sources
       * only use driver buffers), so each heap pointer is freed once. */
      free(assets[i].data);
    }
  }
  free(assets);
}

/* ---- one operation, run on one side -------------------------------------- */

typedef struct {
  int kind;
  int mgr_null; /* use a NULL manager */
  u32 cap;
  int world, vfs;
  int id, path; /* indexes; -1 = NULL */
  int type;
  int slot; /* asset slot for retain/release, -1 = NULL */
  int src;
  u32 u;
  float f[8];
  int b;
} Op;

enum {
  OP_CREATE,
  OP_DESTROY,
  OP_LOAD,
  OP_GET,
  OP_RETAIN,
  OP_RELEASE,
  OP_REGISTER,
  OP_UNLOAD,
  OP_STUBS,
  OP_LOD,
  OP_CREATE_INSTANCE,
  OP_DESTROY_INSTANCE,
  OP_GET_INSTANCE,
  OP_FOR_ASSET,
  OP_COUNT
};

static const char *op_name[OP_COUNT] = {
    "create",  "destroy",  "load",           "get",              "retain",
    "release", "register", "unload",         "stubs",            "lod",
    "create_instance", "destroy_instance", "get_instance", "instances_for_asset"};

static const char *id_of(int i) { return i < 0 ? NULL : g_ids[i]; }
static const char *path_of(int i) { return i < 0 ? NULL : g_paths[i]; }

static void run_op(const Op *op) {
  const Api *api = &g_api[g_side];
  AssetManager *m = op->mgr_null ? NULL : g_mgr[g_side];
  char d[200];
  switch (op->kind) {
  case OP_CREATE: {
    AssetManager *old = g_mgr[g_side];
    if (old) {
      Asset *assets = old->assets;
      u32 count = old->count;
      api->destroy(old);
      g_mgr[g_side] = NULL;
      free_leaks(assets, count);
    }
    World *w = op->world < 0 ? NULL : (World *)&g_world_obj[op->world];
    VFS *v = op->vfs < 0 ? NULL : (VFS *)&g_vfs_obj[op->vfs];
    /* reg_init runs inside create, before the manager pointer is known, so
     * it records "reg?"; the state snapshot then shows the initialised
     * registry inside the new manager. */
    AssetManager *nm = api->create(op->cap, w, v);
    g_mgr[g_side] = nm;
    rec("create cap=%u -> %s", op->cap, nm ? "mgr" : "NULL");
    break;
  }
  case OP_DESTROY: {
    if (op->mgr_null) {
      api->destroy(NULL);
      rec("destroy NULL");
      break;
    }
    AssetManager *old = g_mgr[g_side];
    Asset *assets = old ? old->assets : NULL;
    u32 count = old ? old->count : 0;
    api->destroy(old);
    g_mgr[g_side] = NULL;
    free_leaks(assets, count);
    rec("destroy");
    break;
  }
  case OP_LOAD: {
    Asset *a = api->load(m, id_of(op->id), (AssetType)op->type, path_of(op->path));
    desc_asset(d, sizeof d, g_mgr[g_side], a);
    rec("load id%d path%d type=%d -> %s", op->id, op->path, op->type, d);
    break;
  }
  case OP_GET: {
    Asset *a = api->get(m, id_of(op->id));
    desc_asset(d, sizeof d, g_mgr[g_side], a);
    rec("get id%d -> %s", op->id, d);
    break;
  }
  case OP_RETAIN:
  case OP_RELEASE: {
    AssetManager *cur = g_mgr[g_side];
    Asset *a = NULL;
    if (op->slot >= 0 && cur && cur->assets && (u32)op->slot < cur->count)
      a = &cur->assets[op->slot];
    if (op->kind == OP_RETAIN)
      api->retain(a);
    else
      api->release(a);
    rec("%s slot%d", op_name[op->kind], a ? op->slot : -1);
    break;
  }
  case OP_REGISTER:
    api->register_asset(m, op->src < 0 ? NULL : &g_src[op->src]);
    rec("register src%d", op->src);
    break;
  case OP_UNLOAD:
    api->unload(m, id_of(op->id));
    rec("unload");
    break;
  case OP_STUBS:
    api->preload(m, path_of(op->path));
    api->report(m);
    api->enable_hot_reload(m, path_of(op->path));
    api->disable_hot_reload(m);
    api->register_reload_callback(m, id_of(op->id), NULL, &g_world_obj[0]);
    api->reload_asset(m, id_of(op->id));
    api->update(m);
    api->preload_async(m, path_of(op->path), NULL, &g_world_obj[1]);
    rec("stubs");
    break;
  case OP_LOD: {
    LODConfig cfg;
    memset(&cfg, 0, sizeof cfg);
    memcpy(cfg.distances, op->f, sizeof cfg.distances);
    cfg.hysteresis = op->f[4];
    cfg.use_geometric_error = op->b;
    cfg.target_error = op->f[5];
    api->set_lod_config(m, cfg);
    api->enable_lod(m, op->b);
    Asset *a = api->get_mesh_lod(m, id_of(op->id), (LODLevel)(op->u % 4));
    Asset *b = api->get_texture_lod(m, id_of(op->id), op->u);
    rec("lod -> %s %s", a ? "asset" : "NULL", b ? "asset" : "NULL");
    break;
  }
  case OP_CREATE_INSTANCE: {
    Vec3 p;
    Quat q;
    memset(&p, 0, sizeof p);
    memset(&q, 0, sizeof q);
    memcpy(&p, op->f, 3 * sizeof(float));
    memcpy(&q, op->f + 3, 4 * sizeof(float));
    AssetInstance *i = api->create_instance(m, id_of(op->id), p, q);
    desc_inst(d, sizeof d, i);
    rec("create_instance id%d -> %s", op->id, d);
    break;
  }
  case OP_DESTROY_INSTANCE:
    api->destroy_instance(m, op->u);
    rec("destroy_instance %u", op->u);
    break;
  case OP_GET_INSTANCE: {
    AssetInstance *i = api->get_instance(m, op->u);
    desc_inst(d, sizeof d, i);
    rec("get_instance %u -> %s", op->u, d);
    break;
  }
  case OP_FOR_ASSET: {
    AssetInstance *out[8];
    memset(out, 0, sizeof out);
    uint32_t max = op->u % 9;
    uint32_t n = api->get_instances_for_asset(m, id_of(op->id), op->b ? out : NULL, max);
    rec("instances_for_asset id%d max=%u -> %u", op->id, max, n);
    for (uint32_t k = 0; k < n && k < 8; k++) {
      desc_inst(d, sizeof d, out[k]);
      rec("  out%u %s", k, d);
    }
    break;
  }
  }
}

static Op gen_op(void) {
  Op op;
  memset(&op, 0, sizeof op);
  AssetManager *cur = g_mgr[0];
  uint32_t w = below(100);
  if (!cur && below(4) != 0)
    op.kind = OP_CREATE;
  else if (w < 5)
    op.kind = OP_CREATE;
  else if (w < 8)
    op.kind = OP_DESTROY;
  else if (w < 36)
    op.kind = OP_LOAD;
  else if (w < 46)
    op.kind = OP_GET;
  else if (w < 53)
    op.kind = OP_RETAIN;
  else if (w < 60)
    op.kind = OP_RELEASE;
  else if (w < 68)
    op.kind = OP_REGISTER;
  else if (w < 70)
    op.kind = OP_UNLOAD;
  else if (w < 72)
    op.kind = OP_STUBS;
  else if (w < 74)
    op.kind = OP_LOD;
  else if (w < 84)
    op.kind = OP_CREATE_INSTANCE;
  else if (w < 89)
    op.kind = OP_DESTROY_INSTANCE;
  else if (w < 95)
    op.kind = OP_GET_INSTANCE;
  else
    op.kind = OP_FOR_ASSET;

  op.mgr_null = below(20) == 0;
  op.cap = below(8) == 0 ? 40 : below(7);
  op.world = (int)below(3) - 1;
  op.vfs = below(8) == 0 ? -1 : (int)below(2);
  op.id = below(25) == 0 ? -1 : (int)below(N_IDS);
  op.path = (int)below(N_PATHS);
  op.type = (int)below(14) - 2;
  op.slot = below(10) == 0 ? -1 : (int)below(cur && cur->count ? cur->count + 1 : 2);
  op.src = below(12) == 0 ? -1 : (int)below(N_SRC);
  op.u = below(4) == 0 ? rnd() : below(12);
  for (int i = 0; i < 8; i++)
    op.f[i] = (float)((int)below(2001) - 1000) / 8.0f;
  op.b = (int)below(2);

  if (op.kind == OP_LOAD) {
    /* C crashes in strncpy on a NULL id or path that gets that far, so a
     * NULL id only goes with the NULL path (vfs_exists rejects it). */
    if (below(25) == 0) {
      op.path = -1;
      if (below(2))
        op.id = -1;
    } else if (op.id < 0) {
      op.id = 0;
    }
  }
  if (op.kind == OP_REGISTER && op.src >= 0 && below(2))
    make_src(op.src);
  if (op.kind == OP_LOAD && below(10) == 0)
    rescript((int)below(N_PATHS));
  return op;
}

static void run_seed(uint64_t seed, int ops) {
  g_rng = seed * 0x9E3779B97F4A7C15ull + 0x1234567ull;
  for (int i = 0; i < N_PATHS; i++)
    rescript(i);
  for (int k = 0; k < N_SRC; k++)
    make_src(k);
  g_mgr[0] = g_mgr[1] = NULL;
  g_file_count[0] = g_file_count[1] = 0;
  bool bad = false;
  for (int i = 0; i < ops; i++) {
    Op op = gen_op();
    for (int side = 0; side < 2; side++) {
      g_side = side;
      g_stream[side].n = 0;
      g_stream[side].overflow = 0;
      run_op(&op);
      snapshot();
    }
    g_ops++;
    g_events += g_stream[0].n;
    for (int e = 0; op.kind == OP_LOAD && e < g_stream[0].n; e++)
      if (strncmp(g_stream[0].ev[e], "load ", 5) == 0) {
        if (strstr(g_stream[0].ev[e], "-> slot"))
          g_loads_ok++;
        else
          g_loads_fail++;
      }
    for (int e = 0; e < g_stream[0].n; e++) {
      if (strstr(g_stream[0].ev[e], "Registered asset"))
        g_registered++;
      if (strncmp(g_stream[0].ev[e], "reg_create", 10) == 0 &&
          !strstr(g_stream[0].ev[e], "-> NULL"))
        g_instances++;
    }
    if (!same_stream()) {
      report_mismatch(seed, i, op_name[op.kind]);
      bad = true;
    }
  }
  for (int side = 0; side < 2; side++) {
    g_side = side;
    AssetManager *m = g_mgr[side];
    if (m) {
      Asset *assets = m->assets;
      u32 count = m->count;
      g_api[side].destroy(m);
      g_mgr[side] = NULL;
      free_leaks(assets, count);
    }
  }
  if (bad)
    g_seeds_bad++;
}

int main(void) {
  init_pools();
  const int seeds = 3000, ops = 80;
  for (int s = 0; s < seeds; s++)
    run_seed((uint64_t)s + 1, ops);
  printf("asset_manager_parity: %d seeds, %ld ops, %ld events per side compared, "
         "%ld full-state checks\n",
         seeds, g_ops, g_events, g_state_checks);
  printf("asset_manager_parity: loads ok=%ld failed=%ld, registered=%ld, "
         "instances created=%ld\n",
         g_loads_ok, g_loads_fail, g_registered, g_instances);
  printf("asset_manager_parity: %ld mismatching op(s) in %ld seed(s)\n", g_mismatch_ops,
         g_seeds_bad);
  if (g_mismatch_ops) {
    printf("asset_manager_parity: FAILED\n");
    return PARITY_REPORT_ONLY ? 0 : 1;
  }
  printf("asset_manager_parity: PASSED\n");
  return 0;
}
