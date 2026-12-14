/*
 * lod_system_parity_test.c
 *
 * Runs the original LOD system (src/engine/geometry/lod/lod_system.c, built
 * with its exports renamed to c_ref_*) and the Rust port
 * (rust/engine_geometry_lod_system) in lockstep. Each implementation keeps
 * its own global table; every step calls the C reference, then Rust, with
 * the same arguments:
 *   - A random walk of 400000 steps over all 17 exports: init and shutdown,
 *     register (shared meshes or NULL; NULL, empty, 63/64/80-byte and
 *     format-looking names), unregister, both generate calls, select (edge
 *     and random screen sizes: signed zeros, the switch distances and their
 *     float neighbours, denormals, infinities, NaN), get_current_lod,
 *     set_lod_chain (NULL, fresh chains of 1..8 LODs with sorted, unsorted
 *     and edge switch distances, and the chain already installed), get chain,
 *     hysteresis / bias (edge and random values), force / unforce (small,
 *     large and huge levels), get_statistics (every NULL combination, seeded
 *     outputs) and both print calls.
 *   - Directed cases the walk must avoid because C reads out of bounds:
 *     a forced level on a chain with lod_count 0 (and, on x86-64, a huge
 *     level whose float -> u32 conversion is undefined), and selection on
 *     chains with lod_count 9..12, which read past the arrays but inside the
 *     chain struct.
 * Compared at every step: the return value (mesh pointers directly, chain
 *   pointers as an index into each side's chain pool), every statistics
 *   output word, everything printed to stdout (byte for byte), and the log of
 *   calls into the stubbed lod_generator.c (lod_generate_chain,
 *   lod_generate_chain_advanced, lod_chain_destroy) with their arguments.
 * The stubs build each side's chains in that side's own pool with identical
 *   contents, so a side that keeps or frees the wrong chain is caught.
 * stdout is redirected to a temporary file for the run; the report goes to
 * stderr. The C reference is built with -ffp-contract=off.
 */

#include "geometry/lod/lod_system.h"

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

int c_ref_lod_system_init(void);
void c_ref_lod_system_shutdown(void);
uint32_t c_ref_lod_system_register_mesh(const mesh_t* mesh, const char* name);
bool c_ref_lod_system_unregister_mesh(uint32_t mesh_id);
bool c_ref_lod_system_generate_lods(uint32_t mesh_id, const lod_generation_config_t* config);
bool c_ref_lod_system_generate_lods_simple(uint32_t mesh_id, const float* ratios, uint32_t count);
mesh_t* c_ref_lod_system_select_lod(uint32_t mesh_id, float screen_size);
uint32_t c_ref_lod_system_get_current_lod(uint32_t mesh_id);
bool c_ref_lod_system_set_lod_chain(uint32_t mesh_id, lod_chain_t* chain);
lod_chain_t* c_ref_lod_system_get_lod_chain(uint32_t mesh_id);
void c_ref_lod_system_set_global_hysteresis(float hysteresis);
void c_ref_lod_system_set_global_bias(float bias);
void c_ref_lod_system_force_lod_level(uint32_t level);
void c_ref_lod_system_disable_force_lod(void);
void c_ref_lod_system_get_statistics(uint32_t* total_meshes, uint32_t* meshes_with_lods,
                                     uint32_t* total_lod_switches);
void c_ref_lod_system_print_statistics(void);
void c_ref_lod_system_print_mesh_info(uint32_t mesh_id);

#define STEPS 400000
#define MESHES 16
#define POOL 60000
#define LOG_MAX 64

enum { SIDE_C = 0, SIDE_RS = 1 };

static uint64_t g_rng = 0x2545F4914F6CDD1Dull;
static long g_checks;
static long g_mismatches;

static uint32_t next_u32(void) {
    g_rng ^= g_rng << 13;
    g_rng ^= g_rng >> 7;
    g_rng ^= g_rng << 17;
    return (uint32_t)(g_rng >> 32);
}

static float from_bits(uint32_t b) {
    float f;
    memcpy(&f, &b, sizeof f);
    return f;
}

static float rand_unit(void) { return (float)(next_u32() >> 8) / 16777216.0f; }

/* ---- shared inputs ----------------------------------------------------- */

static mesh_t g_meshes[MESHES];
static lod_chain_t g_pool[2][POOL];
static int g_pool_next[2];
static int g_side;

static int mesh_index(const mesh_t* m) {
    if (!m) return -1;
    if (m >= g_meshes && m < g_meshes + MESHES) return (int)(m - g_meshes);
    return -2;
}

static long chain_index(int side, const lod_chain_t* c) {
    if (!c) return -1;
    if (c >= g_pool[side] && c < g_pool[side] + POOL) return (long)(c - g_pool[side]);
    return -2;
}

static lod_chain_t* pool_take(int side) {
    if (g_pool_next[side] >= POOL) return NULL;
    lod_chain_t* c = &g_pool[side][g_pool_next[side]++];
    memset(c, 0, sizeof *c);
    return c;
}

/* ---- recording stubs for lod_generator.c -------------------------------- */

typedef struct {
    int op;
    long a, b, c;
} call_rec_t;

static call_rec_t g_log[2][LOG_MAX];
static int g_log_n[2];

static void record(int op, long a, long b, long c) {
    int s = g_side;
    if (g_log_n[s] < LOG_MAX) {
        call_rec_t r = {op, a, b, c};
        g_log[s][g_log_n[s]] = r;
    }
    g_log_n[s]++;
}

static void fill_chain(lod_chain_t* c, const mesh_t* source, const float* ratios, uint32_t count) {
    int base = mesh_index(source);
    c->lods[0] = (mesh_t*)source;
    c->switch_distances[0] = 1.0f;
    c->geometric_errors[0] = 0.0f;
    c->lod_count = 1;
    for (uint32_t i = 0; i < count && c->lod_count < 8; i++) {
        c->lods[c->lod_count] = &g_meshes[(base + 1 + (int)i) % MESHES];
        c->switch_distances[c->lod_count] = ratios[i];
        c->geometric_errors[c->lod_count] = (float)i * 0.125f;
        c->lod_count++;
    }
}

lod_chain_t* lod_generate_chain(const mesh_t* source, const float* ratios, uint32_t count) {
    uint32_t first = 0;
    if (ratios) memcpy(&first, ratios, sizeof first);
    record(1, mesh_index(source), (long)count, ratios ? (long)first : -1);
    if (!source || !ratios || count == 0 || ratios[0] < 0.0f) return NULL;
    lod_chain_t* c = pool_take(g_side);
    if (!c) return NULL;
    fill_chain(c, source, ratios, count);
    return c;
}

lod_chain_t* lod_generate_chain_advanced(const mesh_t* source, const lod_generation_config_t* config) {
    record(2, mesh_index(source), config ? (long)(config->feature_angle) : -1, 0);
    if (!source || !config || config->feature_angle < 0.0f) return NULL;
    lod_chain_t* c = pool_take(g_side);
    if (!c) return NULL;
    fill_chain(c, source, config->reduction_ratios, 4);
    c->config = *config;
    return c;
}

void lod_chain_destroy(lod_chain_t* chain) { record(3, chain_index(g_side, chain), 0, 0); }

/* ---- stdout capture ------------------------------------------------------ */

static FILE* g_reader;
static char g_out_path[512];
static long g_out_mark;

static long out_pos(void) {
    fflush(stdout);
    return ftell(stdout);
}

static void read_range(long from, long to, char** buf) {
    long n = to - from;
    *buf = (char*)malloc((size_t)n + 1);
    fseek(g_reader, from, SEEK_SET);
    size_t got = fread(*buf, 1, (size_t)n, g_reader);
    (*buf)[got] = '\0';
}

/* ---- comparison ---------------------------------------------------------- */

static const char* g_step_name = "";
static long g_step;

static void mismatch(const char* what, long want, long got) {
    g_mismatches++;
    if (g_mismatches <= 25)
        fprintf(stderr, "MISMATCH step %ld %s: %s: C %ld, Rust %ld\n", g_step, g_step_name, what, want,
                got);
}

static void check_long(const char* what, long want, long got) {
    g_checks++;
    if (want != got) mismatch(what, want, got);
}

/* Starts a step: clears the stub logs and marks the output position. */
static void begin(const char* name) {
    g_step_name = name;
    g_log_n[0] = g_log_n[1] = 0;
    g_out_mark = out_pos();
    g_side = SIDE_C;
}

static long g_c_end;

/* Between the C call and the Rust call. */
static void mid(void) {
    g_c_end = out_pos();
    g_side = SIDE_RS;
}

/* Ends a step: compares the stub logs and the printed text. */
static void end(void) {
    long r_end = out_pos();
    check_long("stub call count", g_log_n[0], g_log_n[1]);
    int n = g_log_n[0] < g_log_n[1] ? g_log_n[0] : g_log_n[1];
    if (n > LOG_MAX) n = LOG_MAX;
    for (int i = 0; i < n; i++) {
        check_long("stub op", g_log[0][i].op, g_log[1][i].op);
        check_long("stub arg a", g_log[0][i].a, g_log[1][i].a);
        check_long("stub arg b", g_log[0][i].b, g_log[1][i].b);
        check_long("stub arg c", g_log[0][i].c, g_log[1][i].c);
    }
    g_checks++;
    if (g_c_end - g_out_mark != r_end - g_c_end) {
        mismatch("output length", g_c_end - g_out_mark, r_end - g_c_end);
    } else if (r_end > g_c_end) {
        char *a, *b;
        read_range(g_out_mark, g_c_end, &a);
        read_range(g_c_end, r_end, &b);
        if (memcmp(a, b, (size_t)(r_end - g_c_end)) != 0) {
            mismatch("output text", 0, 1);
            if (g_mismatches <= 25) fprintf(stderr, "  C: [%s]\n  Rust: [%s]\n", a, b);
        }
        free(a);
        free(b);
    }
    g_side = SIDE_C;
}

/* ---- input generators ---------------------------------------------------- */

static uint32_t g_max_id;

static uint32_t pick_id(void) {
    uint32_t r = next_u32() % 100;
    if (r < 3) return UINT32_MAX;
    if (r < 6) return next_u32();
    return next_u32() % (g_max_id + 4);
}

static const float k_switch[] = {1.0f, 0.75f, 0.5f, 0.25f, 0.125f, 0.1f, 0.05f, 0.0f};

static float pick_screen(void) {
    uint32_t r = next_u32() % 100;
    if (r < 40) return rand_unit() * 1.2f;
    if (r < 60) {
        float s = k_switch[next_u32() % 8];
        uint32_t k = next_u32() % 3;
        return k == 0 ? s : k == 1 ? nextafterf(s, -1.0f) : nextafterf(s, 2.0f);
    }
    switch (next_u32() % 12) {
        case 0: return 0.0f;
        case 1: return -0.0f;
        case 2: return INFINITY;
        case 3: return -INFINITY;
        case 4: return NAN;
        case 5: return from_bits(0xFFC00001u);
        case 6: return from_bits(1u);
        case 7: return FLT_MAX;
        case 8: return -1.0f;
        case 9: return 2.0f;
        case 10: return from_bits(next_u32());
        default: return rand_unit() * 2.0f - 1.0f;
    }
}

static float pick_bias(void) {
    switch (next_u32() % 14) {
        case 0: return 0.0f;
        case 1: return -0.0f;
        case 2: return -0.25f;
        case 3: return 0.25f;
        case 4: return NAN;
        case 5: return INFINITY;
        case 6: return -INFINITY;
        case 7: return 1e-40f;
        case 8: return 1e30f;
        case 9: return from_bits(next_u32());
        case 10: return 0.0005f;
        case 11: return -0.0005f;
        default: return rand_unit() - 0.5f;
    }
}

static float pick_hysteresis(void) {
    switch (next_u32() % 12) {
        case 0: return 0.0f;
        case 1: return -0.0f;
        case 2: return 1.0f;
        case 3: return nextafterf(1.0f, 2.0f);
        case 4: return -1e-45f;
        case 5: return NAN;
        case 6: return INFINITY;
        case 7: return 0.0625f;   /* exact tie at three decimals */
        case 8: return 0.3125f;
        case 9: return from_bits(next_u32());
        default: return rand_unit() * 1.4f - 0.2f;
    }
}

static uint32_t pick_level(void) {
    uint32_t r = next_u32() % 100;
    if (r < 70) return next_u32() % 10;
    if (r < 85) return 8 + next_u32() % 100;
    if (r < 95) return 1u << (next_u32() % 31);
    /* Large values whose float rounding stays below 2^32. */
    return 0xFFFFFF00u - (next_u32() % 1000) * 256u;
}

static char g_long80[81];
static char g_long63[64];
static char g_long64[65];

static const char* pick_name(void) {
    switch (next_u32() % 10) {
        case 0: return NULL;
        case 1: return "";
        case 2: return g_long80;
        case 3: return g_long63;
        case 4: return g_long64;
        case 5: return "%s %u %n";
        case 6: return "caf\xc3\xa9";
        case 7: return "hero";
        default: return "prop";
    }
}

static float g_ratios[12];

static void fill_ratios(void) {
    for (int i = 0; i < 12; i++) {
        uint32_t r = next_u32() % 10;
        g_ratios[i] = r < 6 ? rand_unit() : r < 8 ? k_switch[next_u32() % 8] : pick_screen();
    }
    if (next_u32() % 10 == 0) g_ratios[0] = -1.0f; /* the stub then fails */
}

static lod_generation_config_t g_config;

static void fill_config(void) {
    memset(&g_config, 0, sizeof g_config);
    for (int i = 0; i < 4; i++) g_config.reduction_ratios[i] = next_u32() % 4 ? rand_unit() : pick_screen();
    g_config.feature_angle = next_u32() % 8 == 0 ? -1.0f : (float)(next_u32() % 90);
}

/* Builds one chain in each side's pool with the same contents. */
static void make_chain_pair(lod_chain_t** c_out, lod_chain_t** r_out, uint32_t lod_count) {
    lod_chain_t* c = pool_take(SIDE_C);
    lod_chain_t* r = pool_take(SIDE_RS);
    *c_out = c;
    *r_out = r;
    if (!c || !r) return;
    uint32_t sorted = next_u32() % 3;
    float prev = 1.0f;
    for (uint32_t i = 0; i < 8; i++) {
        c->lods[i] = &g_meshes[next_u32() % MESHES];
        float s;
        if (sorted) {
            s = i == 0 ? 1.0f : prev * rand_unit();
        } else {
            s = pick_screen();
        }
        prev = s;
        c->switch_distances[i] = s;
        c->geometric_errors[i] = rand_unit();
    }
    c->lod_count = lod_count;
    *r = *c;
}

/* ---- the walk ------------------------------------------------------------ */

static void step_random(void) {
    uint32_t op = next_u32() % 100;

    if (op < 2 && (op == 1 || next_u32() % 3 != 0)) {
        begin("init");
        int a = c_ref_lod_system_init();
        mid();
        int b = lod_system_init();
        end();
        check_long("init result", a, b);
    } else if (op < 1) {
        begin("shutdown");
        c_ref_lod_system_shutdown();
        mid();
        lod_system_shutdown();
        end();
    } else if (op < 12) {
        int mi = next_u32() % 20 == 0 ? -1 : (int)(next_u32() % MESHES);
        const mesh_t* m = mi < 0 ? NULL : &g_meshes[mi];
        const char* name = pick_name();
        begin("register");
        uint32_t a = c_ref_lod_system_register_mesh(m, name);
        mid();
        uint32_t b = lod_system_register_mesh(m, name);
        end();
        check_long("register id", a, b);
        if (a != UINT32_MAX && a > g_max_id) g_max_id = a;
    } else if (op < 18) {
        uint32_t id = pick_id();
        begin("unregister");
        bool a = c_ref_lod_system_unregister_mesh(id);
        mid();
        bool b = lod_system_unregister_mesh(id);
        end();
        check_long("unregister result", a, b);
    } else if (op < 23) {
        uint32_t id = pick_id();
        fill_config();
        const lod_generation_config_t* cfg = next_u32() % 10 == 0 ? NULL : &g_config;
        begin("generate_lods");
        bool a = c_ref_lod_system_generate_lods(id, cfg);
        mid();
        bool b = lod_system_generate_lods(id, cfg);
        end();
        check_long("generate_lods result", a, b);
    } else if (op < 28) {
        uint32_t id = pick_id();
        fill_ratios();
        uint32_t count = next_u32() % 11;
        const float* ratios = next_u32() % 12 == 0 ? NULL : g_ratios;
        begin("generate_lods_simple");
        bool a = c_ref_lod_system_generate_lods_simple(id, ratios, count);
        mid();
        bool b = lod_system_generate_lods_simple(id, ratios, count);
        end();
        check_long("generate_lods_simple result", a, b);
    } else if (op < 58) {
        uint32_t id = pick_id();
        float s = pick_screen();
        begin("select_lod");
        mesh_t* a = c_ref_lod_system_select_lod(id, s);
        mid();
        mesh_t* b = lod_system_select_lod(id, s);
        end();
        check_long("select_lod mesh", mesh_index(a), mesh_index(b));
        g_checks++;
        if (a != b) mismatch("select_lod pointer", 0, 1);
    } else if (op < 63) {
        uint32_t id = pick_id();
        begin("get_current_lod");
        uint32_t a = c_ref_lod_system_get_current_lod(id);
        mid();
        uint32_t b = lod_system_get_current_lod(id);
        end();
        check_long("current lod", a, b);
    } else if (op < 70) {
        uint32_t id = pick_id();
        uint32_t kind = next_u32() % 10;
        lod_chain_t *cc = NULL, *rc = NULL;
        if (kind == 0) {
            /* NULL chain */
        } else if (kind == 1) {
            /* The chain each side already has (C destroys it, then keeps it). */
            cc = c_ref_lod_system_get_lod_chain(id);
            rc = lod_system_get_lod_chain(id);
            check_long("current chain", chain_index(SIDE_C, cc), chain_index(SIDE_RS, rc));
        } else {
            make_chain_pair(&cc, &rc, 1 + next_u32() % 8);
        }
        begin("set_lod_chain");
        bool a = c_ref_lod_system_set_lod_chain(id, cc);
        mid();
        bool b = lod_system_set_lod_chain(id, rc);
        end();
        check_long("set_lod_chain result", a, b);
    } else if (op < 74) {
        uint32_t id = pick_id();
        begin("get_lod_chain");
        lod_chain_t* a = c_ref_lod_system_get_lod_chain(id);
        mid();
        lod_chain_t* b = lod_system_get_lod_chain(id);
        end();
        check_long("chain", chain_index(SIDE_C, a), chain_index(SIDE_RS, b));
    } else if (op < 77) {
        float h = pick_hysteresis();
        begin("set_global_hysteresis");
        c_ref_lod_system_set_global_hysteresis(h);
        mid();
        lod_system_set_global_hysteresis(h);
        end();
    } else if (op < 81) {
        float bias = pick_bias();
        begin("set_global_bias");
        c_ref_lod_system_set_global_bias(bias);
        mid();
        lod_system_set_global_bias(bias);
        end();
    } else if (op < 84) {
        uint32_t level = pick_level();
        begin("force_lod_level");
        c_ref_lod_system_force_lod_level(level);
        mid();
        lod_system_force_lod_level(level);
        end();
    } else if (op < 88) {
        begin("disable_force_lod");
        c_ref_lod_system_disable_force_lod();
        mid();
        lod_system_disable_force_lod();
        end();
    } else if (op < 93) {
        uint32_t mask = next_u32() % 8;
        uint32_t seed = next_u32();
        uint32_t ca[3] = {seed, seed + 1, seed + 2}, ra[3] = {seed, seed + 1, seed + 2};
        begin("get_statistics");
        c_ref_lod_system_get_statistics(mask & 1 ? &ca[0] : NULL, mask & 2 ? &ca[1] : NULL,
                                        mask & 4 ? &ca[2] : NULL);
        mid();
        lod_system_get_statistics(mask & 1 ? &ra[0] : NULL, mask & 2 ? &ra[1] : NULL,
                                  mask & 4 ? &ra[2] : NULL);
        end();
        check_long("total meshes", ca[0], ra[0]);
        check_long("meshes with lods", ca[1], ra[1]);
        check_long("total switches", ca[2], ra[2]);
    } else if (op < 96) {
        begin("print_statistics");
        c_ref_lod_system_print_statistics();
        mid();
        lod_system_print_statistics();
        end();
    } else {
        uint32_t id = pick_id();
        begin("print_mesh_info");
        c_ref_lod_system_print_mesh_info(id);
        mid();
        lod_system_print_mesh_info(id);
        end();
    }
}

/* ---- directed cases -------------------------------------------------------- */

static void both_reset(void) {
    begin("reset");
    c_ref_lod_system_shutdown();
    c_ref_lod_system_disable_force_lod();
    c_ref_lod_system_set_global_bias(0.0f);
    check_long("reinit C", 0, c_ref_lod_system_init());
    mid();
    lod_system_shutdown();
    lod_system_disable_force_lod();
    lod_system_set_global_bias(0.0f);
    check_long("reinit Rust", 0, lod_system_init());
    end();
}

static void select_both(const char* what, uint32_t id, float s) {
    begin(what);
    mesh_t* a = c_ref_lod_system_select_lod(id, s);
    mid();
    mesh_t* b = lod_system_select_lod(id, s);
    end();
    g_checks++;
    if (a != b) mismatch(what, (long)(intptr_t)a, (long)(intptr_t)b);
}

static void directed(void) {
    lod_chain_t *cc, *rc;

    both_reset();
    begin("register directed");
    uint32_t ida = c_ref_lod_system_register_mesh(&g_meshes[0], "directed");
    mid();
    uint32_t idb = lod_system_register_mesh(&g_meshes[0], "directed");
    end();
    check_long("directed id", ida, idb);

    /* lod_count 0 with a forced level: index fminf(level, 4294967296.0f). */
    make_chain_pair(&cc, &rc, 0);
    begin("set chain lod_count 0");
    check_long("set c", 1, c_ref_lod_system_set_lod_chain(ida, cc));
    mid();
    check_long("set rs", 1, lod_system_set_lod_chain(idb, rc));
    end();
    for (uint32_t level = 0; level < 8; level++) {
        begin("force");
        c_ref_lod_system_force_lod_level(level);
        mid();
        lod_system_force_lod_level(level);
        end();
        select_both("forced select on empty chain", ida, 0.5f);
    }
#if defined(__x86_64__) || defined(_M_X64)
    /* (u32)4294967296.0f is undefined; GCC on x86-64 gives 0. */
    begin("force huge");
    c_ref_lod_system_force_lod_level(UINT32_MAX);
    mid();
    lod_system_force_lod_level(UINT32_MAX);
    end();
    select_both("forced UINT32_MAX on empty chain", ida, 0.5f);
#endif
    begin("unforce");
    c_ref_lod_system_disable_force_lod();
    mid();
    lod_system_disable_force_lod();
    end();

    /* lod_count 9..12: reads past switch_distances[] / lods[] inside the struct. */
    for (uint32_t count = 9; count <= 12; count++) {
        make_chain_pair(&cc, &rc, count);
        if (!cc) break;
        begin("set long chain");
        check_long("set c", 1, c_ref_lod_system_set_lod_chain(ida, cc));
        mid();
        check_long("set rs", 1, lod_system_set_lod_chain(idb, rc));
        end();
        for (int k = 0; k < 200; k++) select_both("select on long chain", ida, pick_screen());
        begin("current");
        uint32_t a = c_ref_lod_system_get_current_lod(ida);
        mid();
        uint32_t b = lod_system_get_current_lod(idb);
        end();
        check_long("current after long chain", a, b);
    }
    /* Leave a sane chain so shutdown's destroy calls stay comparable. */
    make_chain_pair(&cc, &rc, 3);
    begin("set sane chain");
    c_ref_lod_system_set_lod_chain(ida, cc);
    mid();
    lod_system_set_lod_chain(idb, rc);
    end();
    begin("final print");
    c_ref_lod_system_print_mesh_info(ida);
    c_ref_lod_system_print_statistics();
    mid();
    lod_system_print_mesh_info(idb);
    lod_system_print_statistics();
    end();
    begin("final shutdown");
    c_ref_lod_system_shutdown();
    mid();
    lod_system_shutdown();
    end();
}

int main(void) {
    const char* tmp = getenv("TMPDIR");
    if (!tmp) tmp = getenv("TEMP");
    if (!tmp) tmp = "/tmp";
    snprintf(g_out_path, sizeof g_out_path, "%s/lod_system_parity_%lu.out", tmp,
             (unsigned long)(next_u32() ^ (uint32_t)(uintptr_t)&g_rng));
    if (!freopen(g_out_path, "wb", stdout)) {
        fprintf(stderr, "cannot redirect stdout to %s\n", g_out_path);
        return 2;
    }
    g_reader = fopen(g_out_path, "rb");
    if (!g_reader) {
        fprintf(stderr, "cannot read back %s\n", g_out_path);
        return 2;
    }

    /* Layout the Rust side assumes (MeshHead prefix, LodChain). */
#if UINTPTR_MAX == 0xFFFFFFFFFFFFFFFFu
    check_long("offsetof(mesh_t, vertex_count)", 80, (long)offsetof(mesh_t, vertex_count));
    check_long("offsetof(mesh_t, index_count)", 96, (long)offsetof(mesh_t, index_count));
    check_long("sizeof(lod_chain_t)", 176, (long)sizeof(lod_chain_t));
    check_long("offsetof(lod_chain_t, lod_count)", 128, (long)offsetof(lod_chain_t, lod_count));
#endif
    check_long("sizeof(lod_generation_config_t)", 44, (long)sizeof(lod_generation_config_t));

    memset(g_long80, 'x', 80);
    memset(g_long63, 'y', 63);
    memset(g_long64, 'z', 64);
    for (int i = 0; i < MESHES; i++) {
        memset(&g_meshes[i], 0, sizeof g_meshes[i]);
        g_meshes[i].vertex_count = 100u * (uint32_t)i + 7u;
        g_meshes[i].index_count = 3u * (uint32_t)i * (uint32_t)i + (uint32_t)i % 3u;
    }

    /* Everything before init, then the walk. */
    for (g_step = 0; g_step < 200; g_step++) step_random();
    both_reset();
    for (; g_step < STEPS; g_step++) step_random();
    directed();

    fclose(g_reader);
    fclose(stdout);
    remove(g_out_path);

    fprintf(stderr, "lod_system parity: %ld checks, %ld mismatches (chains used: %d per side)\n", g_checks,
            g_mismatches, g_pool_next[0]);
    if (g_mismatches && !PARITY_REPORT_ONLY) return 1;
    return 0;
}
