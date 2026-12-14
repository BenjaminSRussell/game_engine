/*
 * subsystem_manager_parity_test.c
 *
 * Runs the original subsystem registry
 * (src/engine/core/initialization/private/subsystem_manager.c, built with its
 * exported names renamed to c_ref_*) and the Rust port
 * (rust/engine_core_subsystem_manager) on the same seeded operation sequences
 * and compares what each side does, operation by operation.
 *
 * The registry keeps its table private, so it is compared through what it
 * does to the outside:
 *   - every unified_logger_log call (level, category, C function name with
 *     any c_ref_ prefix removed, format, and the fully formatted message);
 *   - every subsystem callback, in order: create (which create function),
 *     initialize (instance, the name pointer and id the registry stored in
 *     it, the config pointer), tick (instance and the exact bits of
 *     delta_time), shutdown and destroy;
 *   - every return value;
 *   - after every operation, a probe: subsystem_registry_get for every name
 *     in the pool (which instance, its stored name pointer and id).
 * Instances come from a per-side pool and are identified by allocation
 * index; names come from a fixed pool and are identified by address, so a
 * stored name pointer is compared, not only its text.
 *
 * Callbacks re-enter the registry (with a recursion guard): get, register,
 * update_all and initialize_all from initialize/tick/shutdown, and
 * shutdown_all from tick, so both sides must walk the table the same way
 * while it changes underneath them (entries added mid-loop, re-sorted,
 * instances replaced or cleared).
 *
 * The registry has no reset, so each seed runs in a fresh child process
 * (fork on POSIX, _spawnv on Windows) that appends its counts to a results
 * file; the parent sums them. Within a child the C side and the Rust side
 * keep separate tables, so each operation runs on C, then on Rust, and the two
 * event streams are compared.
 *
 * Inputs: NULL descriptors, NULL names and create functions, duplicate names
 * (same text at the same and at different addresses, before and after
 * creation), the empty name, a 300-byte name, priorities including INT32_MIN
 * and INT32_MAX and many ties, filling past 64 entries, create functions that
 * return NULL, initialize callbacks that fail, NULL and partial vtables,
 * NULL and non-NULL configs, and delta times including NaN, infinities,
 * -0.0 and subnormals.
 *
 * Not generated: subsystem_registry_initialize_all with nothing registered
 * (C walks past the array: undefined behaviour, see the crate docs), and
 * shutdown_all from inside a shutdown callback (C then dereferences NULL).
 */

#include "core/initialization/public/subsystem_registry.h"
#include "core/logging/unified_logger.h"

#include <stdarg.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifdef _WIN32
#include <process.h>
#else
#include <sys/wait.h>
#include <unistd.h>
#endif

#ifndef PARITY_REPORT_ONLY
#define PARITY_REPORT_ONLY 0
#endif

#define SEEDS 240
#define OPS 300
#define MAX_EVENTS 65536
#define EV_LEN 112
#define POOL 32768
#define FNV_BASIS 1469598103934665603ull
#define FNV_PRIME 1099511628211ull

/* ---- the C reference (renamed) ---- */
bool c_ref_subsystem_registry_register(const SubsystemDescriptor *descriptor);
bool c_ref_subsystem_registry_initialize_all(const EngineConfig *config);
void c_ref_subsystem_registry_shutdown_all(void);
void c_ref_subsystem_registry_update_all(float delta_time);
ISubsystem *c_ref_subsystem_registry_get(const char *name);

typedef struct {
  bool (*reg)(const SubsystemDescriptor *);
  bool (*init_all)(const EngineConfig *);
  void (*shutdown_all)(void);
  void (*update_all)(float);
  ISubsystem *(*get)(const char *);
} Api;

static const Api APIS[2] = {
    {c_ref_subsystem_registry_register, c_ref_subsystem_registry_initialize_all,
     c_ref_subsystem_registry_shutdown_all, c_ref_subsystem_registry_update_all,
     c_ref_subsystem_registry_get},
    {subsystem_registry_register, subsystem_registry_initialize_all,
     subsystem_registry_shutdown_all, subsystem_registry_update_all, subsystem_registry_get}};

static int g_side; /* 0 = C, 1 = Rust */
#define API (&APIS[g_side])

/* ---- deterministic RNG ---- */
static uint64_t rng_next(uint64_t *s) {
  uint64_t x = *s += 0x9E3779B97F4A7C15ull;
  x = (x ^ (x >> 30)) * 0xBF58476D1CE4E5B9ull;
  x = (x ^ (x >> 27)) * 0x94D049BB133111EBull;
  return x ^ (x >> 31);
}
static uint32_t rng_below(uint64_t *s, uint32_t n) { return (uint32_t)(rng_next(s) % n); }

static uint64_t fnv(uint64_t h, const void *data, size_t len) {
  const unsigned char *p = (const unsigned char *)data;
  for (size_t i = 0; i < len; i++) {
    h ^= p[i];
    h *= FNV_PRIME;
  }
  return h;
}

/* ---- event streams (one operation's worth per side) ---- */
typedef struct {
  char ev[MAX_EVENTS][EV_LEN];
  int n;
  int overflow;
} Stream;

static Stream g_streams[2];

static unsigned long long g_n_log, g_n_cb, g_n_ret, g_n_probe;
/* C-side counts of re-entrant calls by kind, failed creates/initializes. */
static unsigned long long g_n_reenter[5], g_n_fail_create, g_n_fail_init;

static void emit(const char *fmt, ...) {
  Stream *s = &g_streams[g_side];
  if (s->n >= MAX_EVENTS) {
    s->overflow = 1;
    return;
  }
  va_list ap;
  va_start(ap, fmt);
  vsnprintf(s->ev[s->n++], EV_LEN, fmt, ap);
  va_end(ap);
}

/* ---- names: identified by address ---- */
static char g_long_name[301];
static char N_render[] = "render", N_render2[] = "render", N_audio[] = "audio",
            N_physics[] = "physics", N_net[] = "net", N_ui[] = "ui", N_a[] = "a",
            N_empty[] = "", N_Render[] = "Render", N_renderx[] = "renderx";
static const char *g_names[] = {N_render, N_render2, N_audio,  N_physics, N_net,      N_ui,
                                N_a,      N_empty,   N_Render, N_renderx, g_long_name};
#define NNAMES ((int)(sizeof g_names / sizeof g_names[0]))

static int name_index(const char *p) {
  if (!p)
    return -1;
  for (int i = 0; i < NNAMES; i++)
    if (g_names[i] == p)
      return i;
  return -2;
}

/* ---- the logger, shared by both sides ---- */
static int g_registered[2]; /* "Registered subsystem" log count per side */

void unified_logger_log(LogLevel level, LogCategory category, const char *file, int line,
                        const char *function, const char *format, ...) {
  (void)file;
  (void)line;
  va_list ap;
  va_start(ap, format);
  va_list ap2;
  va_copy(ap2, ap);
  int len = vsnprintf(NULL, 0, format, ap);
  va_end(ap);
  char *msg = (char *)malloc((size_t)len + 1);
  vsnprintf(msg, (size_t)len + 1, format, ap2);
  va_end(ap2);
  const char *fn = function ? function : "";
  if (strncmp(fn, "c_ref_", 6) == 0)
    fn += 6;
  if (strcmp(format, "Registered subsystem: %s") == 0)
    g_registered[g_side]++;
  uint64_t h = fnv(FNV_BASIS, msg, (size_t)len);
  emit("log %d %d %s [%s] %d:%016llx %.24s", (int)level, (int)category, fn, format, len,
       (unsigned long long)h, msg);
  g_n_log++;
  free(msg);
}

/* ---- subsystem instances ---- */
typedef struct {
  ISubsystem base;
  int idx;
  int slot;
} Inst;

static Inst g_insts[2][POOL];
static int g_inst_count[2];

static const char *inst_id(ISubsystem *p, char *buf, size_t n) {
  if (!p) {
    snprintf(buf, n, "null");
  } else if ((Inst *)p >= g_insts[g_side] && (Inst *)p < g_insts[g_side] + POOL) {
    snprintf(buf, n, "#%d", ((Inst *)p)->idx);
  } else {
    snprintf(buf, n, "foreign");
  }
  return buf;
}

/* Per-seed behaviour of the eight create functions. */
#define SLOTS 8
typedef struct {
  int fail_create_mod; /* create returns NULL on every Nth call (0 = never) */
  int vt_kind;         /* vtable variant */
  int fail_init_mod;   /* initialize returns false on every Nth call (0 = never) */
  int action_pct;      /* chance of a re-entrant action in a callback */
} SlotCfg;

static SlotCfg g_slot[SLOTS];
static int g_create_calls[2][SLOTS];
static int g_init_calls[2][SLOTS];
static uint64_t g_cb_rng[2]; /* consumed only inside callbacks */
static int g_depth[2];

static const EngineConfig g_cfg_a = {0}, g_cfg_b = {0};

static const char *cfg_id(const EngineConfig *c) {
  return c == NULL ? "null" : c == &g_cfg_a ? "A" : c == &g_cfg_b ? "B" : "?";
}

static void probe_get(const char *name);
static void do_register_random(uint64_t *rng);

/* A re-entrant call from inside a callback. `kinds` is a bitmask of the
 * allowed actions: 1 get, 2 register, 4 update_all, 8 initialize_all,
 * 16 shutdown_all. */
static void maybe_reenter(int slot, int kinds) {
  uint64_t *r = &g_cb_rng[g_side];
  if (g_depth[g_side] > 0 || (int)rng_below(r, 100) >= g_slot[slot].action_pct)
    return;
  int pick[5], n = 0;
  for (int b = 0; b < 5; b++)
    if (kinds & (1 << b))
      pick[n++] = b;
  int k = pick[rng_below(r, (uint32_t)n)];
  g_depth[g_side]++;
  emit("reenter %d", k);
  if (g_side == 0)
    g_n_reenter[k]++;
  switch (k) {
  case 0:
    probe_get(g_names[rng_below(r, NNAMES)]);
    break;
  case 1:
    do_register_random(r);
    break;
  case 2:
    API->update_all(0.125f);
    break;
  case 3: {
    bool ok = API->init_all(&g_cfg_b);
    emit("ret reenter init_all %d", ok);
    g_n_ret++;
    break;
  }
  case 4:
    API->shutdown_all();
    break;
  }
  g_depth[g_side]--;
}

static int slot_of(ISubsystem *self) { return ((Inst *)self)->slot; }

static void emit_self(const char *what, ISubsystem *self) {
  char b[32];
  emit("%s %s slot=%d name=%d id=%u", what, inst_id(self, b, sizeof b), slot_of(self),
       name_index(self->name), self->id);
  g_n_cb++;
}

static bool cb_initialize(ISubsystem *self, const EngineConfig *config) {
  int slot = slot_of(self);
  emit_self("initialize", self);
  emit("  cfg=%s", cfg_id(config));
  int call = ++g_init_calls[g_side][slot];
  maybe_reenter(slot, 1 | 2 | 4 | 8);
  int m = g_slot[slot].fail_init_mod;
  bool ok = !(m && call % m == 0);
  emit("  -> %d", ok);
  if (!ok && g_side == 0)
    g_n_fail_init++;
  return ok;
}

static void cb_tick(ISubsystem *self, float dt) {
  uint32_t bits;
  memcpy(&bits, &dt, sizeof bits);
  emit_self("tick", self);
  emit("  dt=%08x", bits);
  maybe_reenter(slot_of(self), 1 | 2 | 8 | 16);
}

static void cb_shutdown(ISubsystem *self) {
  emit_self("shutdown", self);
  maybe_reenter(slot_of(self), 1 | 2);
}

static void cb_destroy(ISubsystem *self) {
  emit_self("destroy", self);
  maybe_reenter(slot_of(self), 1);
}

#define NVT 7
static const ISubsystemVTable g_vtables[NVT] = {
    {cb_initialize, cb_tick, cb_shutdown, cb_destroy}, /* full */
    {0},                                               /* all NULL */
    {NULL, cb_tick, cb_shutdown, cb_destroy},          /* no initialize */
    {cb_initialize, NULL, NULL, NULL},                 /* initialize only */
    {NULL, cb_tick, NULL, NULL},                       /* tick only */
    {cb_initialize, cb_tick, NULL, cb_destroy},        /* no shutdown */
    {cb_initialize, cb_tick, cb_shutdown, NULL},       /* no destroy */
};

static ISubsystem *do_create(int slot) {
  int call = ++g_create_calls[g_side][slot];
  int m = g_slot[slot].fail_create_mod;
  ISubsystem *ret = NULL;
  if (!(m && call % m == 0) && g_inst_count[g_side] < POOL) {
    Inst *in = &g_insts[g_side][g_inst_count[g_side]];
    in->idx = g_inst_count[g_side]++;
    in->slot = slot;
    /* vt_kind 7 = a NULL vtable pointer. */
    in->base.vtable = g_slot[slot].vt_kind == NVT ? NULL : &g_vtables[g_slot[slot].vt_kind];
    in->base.name = N_ui; /* overwritten by the registry */
    in->base.id = 0xDEADu;
    ret = &in->base;
  }
  char b[32];
  emit("create slot=%d -> %s", slot, inst_id(ret, b, sizeof b));
  if (!ret && g_side == 0)
    g_n_fail_create++;
  g_n_cb++;
  return ret;
}

#define CREATOR(k)                                                                         \
  static ISubsystem *create_##k(void) { return do_create(k); }
CREATOR(0)
CREATOR(1)
CREATOR(2)
CREATOR(3)
CREATOR(4)
CREATOR(5)
CREATOR(6)
CREATOR(7)
static ISubsystem *(*const g_creators[SLOTS])(void) = {create_0, create_1, create_2, create_3,
                                                         create_4, create_5, create_6, create_7};

/* ---- operations ---- */
static void probe_get(const char *name) {
  ISubsystem *p = API->get(name);
  char b[32];
  if (p && (Inst *)p >= g_insts[g_side] && (Inst *)p < g_insts[g_side] + POOL) {
    emit("get %d -> %s name=%d id=%u", name_index(name), inst_id(p, b, sizeof b),
         name_index(p->name), p->id);
  } else {
    emit("get %d -> %s", name_index(name), inst_id(p, b, sizeof b));
  }
  g_n_probe++;
}

static const char *const *g_deps_sentinel = (const char *const *)&g_names[2];

static void make_descriptor(uint64_t *r, SubsystemDescriptor *d) {
  static const int32_t prios[] = {0, 0, 1, 1, 2, -1, -2, 5, 100, INT32_MIN, INT32_MAX};
  d->name = g_names[rng_below(r, NNAMES)];
  if (rng_below(r, 40) == 0)
    d->name = NULL;
  d->dependencies = rng_below(r, 2) ? (const char **)g_deps_sentinel : NULL;
  d->dependency_count = rng_below(r, 4);
  d->priority = prios[rng_below(r, sizeof prios / sizeof prios[0])];
  d->create_func = rng_below(r, 40) == 0 ? NULL : g_creators[rng_below(r, SLOTS)];
}

static void do_register_random(uint64_t *r) {
  SubsystemDescriptor d;
  make_descriptor(r, &d);
  bool null_desc = rng_below(r, 50) == 0;
  bool ok = API->reg(null_desc ? NULL : &d);
  emit("ret register name=%d prio=%d -> %d", null_desc ? -9 : name_index(d.name), (int)d.priority,
       ok);
  g_n_ret++;
}

static float pick_dt(uint64_t *r) {
  static const uint32_t special[] = {0x00000000u, 0x80000000u, 0x7fc00000u, 0xffc00001u,
                                     0x7f800000u, 0xff800000u, 0x00000001u, 0x3c888889u,
                                     0x3f800000u, 0xbf000000u, 0x7f7fffffu};
  uint32_t bits;
  if (rng_below(r, 3) == 0) {
    bits = special[rng_below(r, sizeof special / sizeof special[0])];
  } else {
    bits = (uint32_t)rng_next(r);
  }
  float f;
  memcpy(&f, &bits, sizeof f);
  return f;
}

typedef struct {
  int kind;
  SubsystemDescriptor d;
  bool null_desc;
  int cfg;
  float dt;
  const char *name;
} Op;

enum { OP_REGISTER, OP_INIT, OP_SHUTDOWN, OP_UPDATE, OP_GET };

static void run_op(const Op *op) {
  switch (op->kind) {
  case OP_REGISTER: {
    bool ok = API->reg(op->null_desc ? NULL : &op->d);
    emit("ret register -> %d", ok);
    g_n_ret++;
    break;
  }
  case OP_INIT: {
    const EngineConfig *c = op->cfg == 0 ? NULL : op->cfg == 1 ? &g_cfg_a : &g_cfg_b;
    bool ok = API->init_all(c);
    emit("ret init_all -> %d", ok);
    g_n_ret++;
    break;
  }
  case OP_SHUTDOWN:
    API->shutdown_all();
    break;
  case OP_UPDATE:
    API->update_all(op->dt);
    break;
  case OP_GET:
    probe_get(op->name);
    break;
  }
  /* State probe: every pool name, plus a copy of "render" at a new address. */
  for (int i = 0; i < NNAMES; i++)
    probe_get(g_names[i]);
  char copy[] = "render";
  probe_get(copy);
  probe_get(NULL);
}

static int g_shown;

static int compare_op(int seed, int opi, const Op *op) {
  Stream *a = &g_streams[0], *b = &g_streams[1];
  int bad = a->overflow || b->overflow || a->n != b->n;
  int first = -1;
  int n = a->n < b->n ? a->n : b->n;
  for (int i = 0; i < n; i++) {
    if (strcmp(a->ev[i], b->ev[i]) != 0) {
      bad = 1;
      first = i;
      break;
    }
  }
  if (bad && g_shown < 2) {
    g_shown++;
    printf("MISMATCH seed=%d op=%d kind=%d events C=%d Rust=%d overflow=%d/%d\n", seed, opi,
           op->kind, a->n, b->n, a->overflow, b->overflow);
    if (first < 0)
      first = n;
    for (int i = first > 2 ? first - 2 : 0; i < first + 3; i++) {
      printf("  [%d] C:    %s\n", i, i < a->n ? a->ev[i] : "-");
      printf("  [%d] Rust: %s\n", i, i < b->n ? b->ev[i] : "-");
    }
  }
  return bad;
}

/* One seed, in this (fresh) process. Returns the number of mismatching ops. */
static int run_seed(int seed, unsigned long long *events, int *ops) {
  uint64_t r = 0xC0FFEEull ^ ((uint64_t)seed * 0x100000001B3ull);
  for (int i = 0; i < 300; i++)
    g_long_name[i] = (char)('a' + i % 26);
  g_long_name[300] = 0;

  for (int s = 0; s < SLOTS; s++) {
    static const int mods[] = {0, 0, 0, 0, 2, 3, 5, 7};
    g_slot[s].fail_create_mod = rng_below(&r, 4) == 0 ? mods[rng_below(&r, 8)] : 0;
    g_slot[s].fail_init_mod = rng_below(&r, 3) == 0 ? mods[rng_below(&r, 8)] : 0;
    g_slot[s].vt_kind = rng_below(&r, 2) ? 0 : (int)rng_below(&r, NVT + 1);
    g_slot[s].action_pct = seed % 4 == 3 ? 25 : (int)rng_below(&r, 6);
  }
  g_cb_rng[0] = g_cb_rng[1] = rng_next(&r);

  /* Mix: register-heavy (fills past 64), balanced, lifecycle-heavy. */
  static const int weights[3][5] = {{60, 10, 8, 12, 10}, {25, 20, 15, 25, 15}, {8, 30, 25, 30, 7}};
  const int *w = weights[seed % 3];
  int mism = 0;
  for (int i = 0; i < OPS; i++) {
    Op op;
    memset(&op, 0, sizeof op);
    int t = (int)rng_below(&r, 100), k = 0;
    while (t >= w[k]) {
      t -= w[k];
      k++;
    }
    op.kind = k;
    if (op.kind == OP_INIT && g_registered[0] == 0)
      op.kind = OP_GET; /* C would walk past its array (UB) */
    make_descriptor(&r, &op.d);
    op.null_desc = rng_below(&r, 50) == 0;
    op.cfg = (int)rng_below(&r, 3);
    op.dt = pick_dt(&r);
    op.name = rng_below(&r, 10) == 0 ? NULL : g_names[rng_below(&r, NNAMES)];

    for (int side = 0; side < 2; side++) {
      g_side = side;
      g_streams[side].n = 0;
      g_streams[side].overflow = 0;
      run_op(&op);
    }
    *events += (unsigned long long)g_streams[0].n;
    mism += compare_op(seed, i, &op);
  }
  *ops = OPS;
  return mism;
}

static int child_main(int seed, const char *out) {
  unsigned long long events = 0;
  int ops = 0;
  int mism = run_seed(seed, &events, &ops);
  FILE *f = fopen(out, "a");
  if (!f)
    return 3;
  fprintf(f, "%d %d %llu %d %llu %llu %llu %llu %d %llu %llu %llu %llu %llu %llu %llu\n", seed,
          ops, events, mism, g_n_log, g_n_cb, g_n_ret, g_n_probe, g_registered[0], g_n_reenter[0],
          g_n_reenter[1], g_n_reenter[2], g_n_reenter[3], g_n_reenter[4], g_n_fail_create,
          g_n_fail_init);
  fclose(f);
  fflush(stdout);
  return mism ? 1 : 0;
}

int main(int argc, char **argv) {
  if (argc == 5 && strcmp(argv[1], "--seed") == 0)
    return child_main(atoi(argv[2]), argv[4]);

  char out[4096];
  snprintf(out, sizeof out, "%s.results.txt", argv[0]);
  remove(out);

  int crashed = 0;
  for (int seed = 0; seed < SEEDS; seed++) {
    fflush(stdout);
    int rc;
#ifdef _WIN32
    char s[16];
    snprintf(s, sizeof s, "%d", seed);
    const char *args[] = {"child", "--seed", s, "--out", out, NULL};
    rc = (int)_spawnv(_P_WAIT, argv[0], args);
#else
    pid_t pid = fork();
    if (pid == 0) {
      _exit(child_main(seed, out));
    }
    int st = 0;
    waitpid(pid, &st, 0);
    rc = WIFEXITED(st) ? WEXITSTATUS(st) : 128 + WTERMSIG(st);
#endif
    if (rc != 0 && rc != 1) {
      printf("seed %d: child failed (rc=%d)\n", seed, rc);
      crashed++;
    }
  }

  FILE *f = fopen(out, "r");
  unsigned long long events = 0, nlog = 0, ncb = 0, nret = 0, nprobe = 0, re[5] = {0},
                     fcreate = 0, finit = 0;
  int seeds = 0, ops = 0, mism = 0, full = 0;
  if (f) {
    int sd, o, m, reg;
    unsigned long long e, l, c, rt, p, r0, r1, r2, r3, r4, fc, fi;
    while (fscanf(f, "%d %d %llu %d %llu %llu %llu %llu %d %llu %llu %llu %llu %llu %llu %llu", &sd,
                  &o, &e, &m, &l, &c, &rt, &p, &reg, &r0, &r1, &r2, &r3, &r4, &fc, &fi) == 16) {
      re[0] += r0;
      re[1] += r1;
      re[2] += r2;
      re[3] += r3;
      re[4] += r4;
      fcreate += fc;
      finit += fi;
      seeds++;
      ops += o;
      events += e;
      mism += m;
      nlog += l;
      ncb += c;
      nret += rt;
      nprobe += p;
      if (reg >= 64)
        full++;
    }
    fclose(f);
    remove(out);
  }
  printf("subsystem_manager_parity: %d/%d seeds, %d ops, %llu events per side compared "
         "(%llu log, %llu callback, %llu return, %llu get), %d seed(s) filled all 64 slots\n",
         seeds, SEEDS, ops, events, nlog / 2, ncb / 2, nret / 2, nprobe / 2, full);
  printf("subsystem_manager_parity: re-entrant calls get=%llu register=%llu update_all=%llu "
         "initialize_all=%llu shutdown_all=%llu; NULL creates=%llu, failed initializes=%llu\n",
         re[0], re[1], re[2], re[3], re[4], fcreate, finit);
  printf("subsystem_manager_parity: %d mismatching op(s), %d crashed seed(s)\n", mism, crashed);
  int fail = mism != 0 || crashed != 0 || seeds != SEEDS;
  if (fail && !PARITY_REPORT_ONLY) {
    printf("subsystem_manager_parity: FAILED\n");
    return 1;
  }
  printf("subsystem_manager_parity: %s\n", fail ? "differences reported (report only)" : "PASSED");
  return 0;
}
