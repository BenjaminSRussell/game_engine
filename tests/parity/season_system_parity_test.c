/*
 * season_system_parity_test.c
 *
 * Runs the original season clock (src/engine/environment/season_system.c,
 * built with its three exports renamed to c_ref_*) and the Rust port
 * (rust/engine_env_season_system) side by side. Each side has its own
 * process-wide clock (C keeps it in file statics, Rust in its own statics).
 *
 * Per seed, both clocks get the same stream of calls: init, get, and update
 * with dt drawn from frame times (fixed and jittered 1/30..1/240 s, run for
 * long stretches so rounding accumulates), ordinary values up to two
 * seasons, values within a few ulps of the season boundaries (300, 600,
 * 900, 1200 s, also relative to the time the driver tracks), large values
 * around and past the 64-season clamp (19200 s), and edge values (0, -0,
 * negatives, NaN, +-inf, subnormals, FLT_MIN, FLT_MAX).
 *
 * The driver records get_current_season() on both sides after every call
 * and compares them call by call. stdout is redirected to a temporary file
 * for the run, so each side's printf/puts output goes through the C
 * library's own stdout stream and is read back: the single-call seeds
 * compare the exact bytes written by each call, the frame-time runs the
 * exact bytes of the whole run (C runs it first, then Rust). The hidden
 * time-in-season is not exported; a difference in it shows up as a season
 * change (and its announcement) on a different call, which the long
 * frame-time runs and the boundary-aimed dt values force.
 */

#include "environment/season_system.h"

#include <fcntl.h>
#include <float.h>
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#ifdef _WIN32
#include <io.h>
#include <process.h>
#define getpid _getpid
#else
#include <unistd.h>
#endif
#ifndef O_BINARY
#define O_BINARY 0
#endif

#ifndef PARITY_REPORT_ONLY
#define PARITY_REPORT_ONLY 0
#endif

#define SEEDS 1500
#define OPS 600

void c_ref_season_system_init(void);
void c_ref_season_system_update(float dt);
Season c_ref_get_current_season(void);

enum { SIDE_C = 0, SIDE_RS = 1 };

/* ---- driver PRNG (never libc rand) ---- */
static uint64_t g_rng;
static uint64_t next_u64(void) {
    uint64_t z = (g_rng += 0x9E3779B97F4A7C15ull);
    z = (z ^ (z >> 30)) * 0xBF58476D1CE4E5B9ull;
    z = (z ^ (z >> 27)) * 0x94D049BB133111EBull;
    return z ^ (z >> 31);
}
static uint32_t rnd(uint32_t n) { return n ? (uint32_t)(next_u64() % n) : 0; }
static float rf(float lo, float hi) {
    return lo + (float)((double)(next_u64() >> 11) / 9007199254740992.0) * (hi - lo);
}
static uint32_t fbits(float f) {
    uint32_t u;
    memcpy(&u, &f, 4);
    return u;
}
static float from_bits(uint32_t u) {
    float f;
    memcpy(&f, &u, 4);
    return f;
}
/* f moved by k ulps (k may be negative); stays finite for the values used. */
static float ulps(float f, int k) {
    while (k > 0) {
        f = nextafterf(f, INFINITY);
        k--;
    }
    while (k < 0) {
        f = nextafterf(f, -INFINITY);
        k++;
    }
    return f;
}

/* ---- stdout capture ---- */
static char g_path[512];
static int g_saved_fd = -1;
static FILE *g_reader;
static long g_pos;

static int capture_begin(void) {
    const char *dir = getenv("TMPDIR");
    if (!dir || !*dir)
        dir = getenv("TEMP");
    if (!dir || !*dir)
        dir = ".";
    snprintf(g_path, sizeof g_path, "%s/season_parity_out_%d.txt", dir, (int)getpid());
    fflush(stdout);
    g_saved_fd = dup(1);
    int fd = open(g_path, O_WRONLY | O_CREAT | O_TRUNC | O_BINARY, 0600);
    if (g_saved_fd < 0 || fd < 0 || dup2(fd, 1) < 0) {
        fprintf(stderr, "cannot redirect stdout to %s\n", g_path);
        return 0;
    }
    close(fd);
    g_reader = fopen(g_path, "rb");
    if (!g_reader) {
        fprintf(stderr, "cannot read back %s\n", g_path);
        return 0;
    }
    g_pos = 0;
    return 1;
}

static void capture_end(void) {
    fflush(stdout);
    dup2(g_saved_fd, 1);
    close(g_saved_fd);
    fclose(g_reader);
    remove(g_path);
}

/* Bytes written to stdout since the last call; up to cap of them are copied
 * into buf. Returns the full count. */
static size_t take_output(char *buf, size_t cap) {
    fflush(stdout);
    long end = (long)lseek(1, 0, SEEK_CUR);
    size_t n = (size_t)(end - g_pos);
    size_t keep = n < cap ? n : cap;
    if (keep) {
        fseek(g_reader, g_pos, SEEK_SET);
        if (fread(buf, 1, keep, g_reader) != keep)
            memset(buf, 0, keep);
    }
    g_pos = end;
    return n;
}

/* ---- comparison ---- */
static unsigned long g_checks, g_mismatches, g_updates, g_inits, g_gets, g_changes;
static int g_seed, g_step;
static const char *g_op;

static void mismatch(int call, float dt, const char *what) {
    g_mismatches++;
    if (g_mismatches <= 20)
        fprintf(stderr, "MISMATCH seed %d step %d op %s call %d dt %a (0x%08x): %s\n", g_seed,
                g_step, g_op, call, (double)dt, fbits(dt), what);
}

/* Model of the time in season, tracked by the driver in double and only used
 * to aim dt at the boundaries; the two sides are compared, not the model. */
static double g_model_time;
static int g_prev_season;

typedef enum { OP_INIT, OP_GET, OP_UPDATE } OpKind;

#define MAX_BATCH 200000
static OpKind g_kind[MAX_BATCH];
static float g_dts[MAX_BATCH];
static unsigned char g_season[2][MAX_BATCH];
static char g_out[2][MAX_BATCH * 40 + 64];

/* Runs the whole batch on the C clock, then on the Rust clock, recording
 * get_current_season() after every call; compares those per call and the
 * stdout bytes of the whole batch. A batch of one gives per-call output. */
static void run_batch(int count) {
    size_t n[2];
    for (int side = 0; side < 2; side++) {
        for (int i = 0; i < count; i++) {
            switch (g_kind[i]) {
            case OP_INIT:
                if (side == SIDE_C)
                    c_ref_season_system_init();
                else
                    season_system_init();
                break;
            case OP_UPDATE:
                if (side == SIDE_C)
                    c_ref_season_system_update(g_dts[i]);
                else
                    season_system_update(g_dts[i]);
                break;
            case OP_GET:
                break;
            }
            g_season[side][i] =
                (unsigned char)(side == SIDE_C ? c_ref_get_current_season() : get_current_season());
        }
        n[side] = take_output(g_out[side], sizeof g_out[side]);
    }
    for (int i = 0; i < count; i++) {
        g_checks++;
        if (g_season[0][i] != g_season[1][i]) {
            char msg[64];
            snprintf(msg, sizeof msg, "season C %d Rust %d", g_season[0][i], g_season[1][i]);
            mismatch(i, g_dts[i], msg);
            break;
        }
    }
    g_checks++;
    size_t cmp = n[0] < sizeof g_out[0] ? n[0] : sizeof g_out[0];
    if (n[0] != n[1] || memcmp(g_out[0], g_out[1], cmp) != 0) {
        size_t at = 0;
        while (at < cmp && at < n[1] && g_out[0][at] == g_out[1][at])
            at++;
        char msg[200];
        snprintf(msg, sizeof msg, "stdout C %zu bytes, Rust %zu bytes, first difference at byte %zu",
                 n[0], n[1], at);
        mismatch(count == 1 ? 0 : -1, count == 1 ? g_dts[0] : 0.0f, msg);
    }
    for (int i = 0; i < count; i++) {
        if (g_kind[i] == OP_INIT) {
            g_inits++;
            g_model_time = 0.0;
        } else if (g_kind[i] == OP_GET) {
            g_gets++;
        } else {
            float dt = g_dts[i];
            g_updates++;
            if (g_season[0][i] != g_prev_season)
                g_changes++;
            if (dt > 0.0f) {
                double d = dt > 19200.0f ? 19200.0 : (double)dt;
                g_model_time = fmod(g_model_time + d, 300.0);
            }
        }
        g_prev_season = g_season[0][i];
    }
}

static void run_one(OpKind kind, float dt) {
    g_kind[0] = kind;
    g_dts[0] = dt;
    run_batch(1);
}

/* ---- dt generators ---- */
static const float k_frames[] = {1.0f / 30.0f, 1.0f / 60.0f, 1.0f / 144.0f, 1.0f / 240.0f,
                                 0.016f,       0.0333f,      0.1f,           0.25f};

static float dt_edge(void) {
    switch (rnd(16)) {
    case 0: return 0.0f;
    case 1: return -0.0f;
    case 2: return NAN;
    case 3: return -NAN;
    case 4: return INFINITY;
    case 5: return -INFINITY;
    case 6: return FLT_MIN;
    case 7: return from_bits(1u + rnd(0x7FFFFFu)); /* subnormal */
    case 8: return FLT_MAX;
    case 9: return -FLT_MAX;
    case 10: return -rf(0.0f, 1000.0f);
    case 11: return from_bits(0x7F800001u | rnd(0x7FFFFFu)); /* NaN payloads */
    case 12: return 19200.0f;
    case 13: return ulps(19200.0f, 1);
    case 14: return ulps(19200.0f, -1);
    default: return ulps(1.0e-30f, (int)rnd(5));
    }
}

static float dt_boundary(void) {
    /* Aim at the next boundary (or a few seasons further) from the modelled
     * time, give or take a few ulps; or an absolute multiple of 300. */
    float base;
    if (rnd(2)) {
        base = (float)(300.0 * (double)(1 + rnd(4)) - g_model_time);
        if (!(base > 0.0f))
            base = 300.0f;
    } else {
        base = 300.0f * (float)(1 + rnd(4));
    }
    return ulps(base, (int)rnd(9) - 4);
}

static float dt_random(void) {
    switch (rnd(10)) {
    case 0:
    case 1:
    case 2: return dt_edge();
    case 3:
    case 4: return dt_boundary();
    case 5: return rf(19000.0f, 40000.0f);
    case 6: return rf(0.0f, 1.0f);
    case 7: return k_frames[rnd(8)];
    default: return rf(0.0f, 600.0f);
    }
}

int main(void) {
    if (!capture_begin())
        return 2;
    for (g_seed = 0; g_seed < SEEDS; g_seed++) {
        g_rng = 0x5EA50ull * 1000003ull + (uint64_t)g_seed;
        g_step = -1;
        g_op = "init";
        run_one(OP_INIT, 0.0f);

        if (g_seed % 8 == 0) {
            /* Frame-time seeds: long runs of small adds (several seasons
             * each), so rounding in the running total builds up and the
             * boundary lands on whichever frame it lands on. */
            for (g_step = 0; g_step < 4; g_step++) {
                float frame = k_frames[rnd(8)];
                float jitter = rnd(2) ? 0.0f : frame * 0.25f;
                int count = (int)(300.0f / frame * (float)(1 + rnd(5)));
                if (count > MAX_BATCH)
                    count = MAX_BATCH;
                g_op = jitter != 0.0f ? "frame run (jittered)" : "frame run";
                for (int i = 0; i < count; i++) {
                    g_kind[i] = rnd(5000) ? OP_UPDATE : (rnd(2) ? OP_GET : OP_INIT);
                    g_dts[i] = frame + (jitter != 0.0f ? rf(-jitter, jitter) : 0.0f);
                }
                run_batch(count);
            }
            continue;
        }

        for (g_step = 0; g_step < OPS; g_step++) {
            uint32_t r = rnd(100);
            if (r < 3) {
                g_op = "init";
                run_one(OP_INIT, 0.0f);
            } else if (r < 6) {
                g_op = "get";
                run_one(OP_GET, 0.0f);
            } else {
                g_op = "update";
                run_one(OP_UPDATE, dt_random());
            }
        }
    }
    capture_end();
    printf("season_system parity: %d seeds (%d frame-time runs, %d x %d single calls), "
           "%lu updates (%lu changed the season), %lu inits, %lu gets, %lu checks, "
           "%lu mismatches\n",
           SEEDS, (SEEDS + 7) / 8 * 4, SEEDS - (SEEDS + 7) / 8, OPS, g_updates, g_changes,
           g_inits, g_gets, g_checks, g_mismatches);
    if (g_mismatches && !PARITY_REPORT_ONLY)
        return 1;
    return 0;
}
