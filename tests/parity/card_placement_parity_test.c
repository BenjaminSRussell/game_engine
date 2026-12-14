/*
 * card_placement_parity_test.c
 *
 * Runs the original Lumen card placement registry
 * (src/engine/lighting/lumen/surface_cache/card_placement.c, built with its
 * exports renamed to c_ref_*) and the Rust port
 * (rust/engine_lighting_card_placement) side by side. Each side has its own
 * global table; every call goes to both with the same arguments and the
 * results must match:
 *   - a scripted pass over the cases of tests/card_placement_test.c (calls
 *     before init, NULL pointers, double init, fill to 256, -2 when full,
 *     holes, shutdown keeping slots until the next init);
 *   - random operation streams (create with NULL handle/desc and random
 *     flags, destroy of live, free, edge and random ids, is_valid, get_info
 *     with NULL out, get_count, get_memory_usage, the update/mark_dirty/
 *     process_pending stubs, init, shutdown, debug_print).
 * Returns and out-parameters compare exactly. Out-parameters are pre-filled
 * with the same sentinel bytes on both sides, so a write on a failing call
 * is caught too (the three padding bytes of lumen_card_placement_info_t are
 * not compared). Every 64 operations the whole table is compared through
 * is_valid and get_info for ids 0..259, plus get_count.
 * debug_print goes to stdout, so stdout is redirected to a file and the C
 * and Rust lines are compared pairwise at the end; this report goes to
 * stderr.
 */

#include "lighting/lumen/surface_cache/card_placement.h"

#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifndef PARITY_REPORT_ONLY
#define PARITY_REPORT_ONLY 0
#endif

int c_ref_lumen_card_placement_init(void);
void c_ref_lumen_card_placement_shutdown(void);
int c_ref_lumen_card_placement_create(lumen_card_placement_handle_t* out_handle,
                                      const lumen_card_placement_desc_t* desc);
void c_ref_lumen_card_placement_destroy(lumen_card_placement_handle_t handle);
int c_ref_lumen_card_placement_update(lumen_card_placement_handle_t handle, const void* data, size_t size);
bool c_ref_lumen_card_placement_is_valid(lumen_card_placement_handle_t handle);
int c_ref_lumen_card_placement_get_info(lumen_card_placement_handle_t handle,
                                        lumen_card_placement_info_t* out_info);
void c_ref_lumen_card_placement_mark_dirty(lumen_card_placement_handle_t handle);
int c_ref_lumen_card_placement_process_pending(void);
uint32_t c_ref_lumen_card_placement_get_count(void);
size_t c_ref_lumen_card_placement_get_memory_usage(void);
void c_ref_lumen_card_placement_debug_print(void);

#define CAP 256
#define STREAMS 200
#define OPS_PER_STREAM 6000
#define SWEEP_EVERY 64
#define INFO_CMP_BYTES (offsetof(lumen_card_placement_info_t, initialized) + 1)
#define STDOUT_FILE "card_placement_parity_stdout.txt"

static uint64_t g_rng = 0x9E3779B97F4A7C15ull;
static long g_checks;
static long g_mismatches;
static long g_debug_prints;
static const char* g_where = "";

static uint32_t next_u32(void) {
    g_rng ^= g_rng << 13;
    g_rng ^= g_rng >> 7;
    g_rng ^= g_rng << 17;
    return (uint32_t)(g_rng >> 32);
}

static void mismatch(const char* what, uint32_t arg, unsigned long long want, unsigned long long got) {
    g_mismatches++;
    if (g_mismatches <= 20)
        fprintf(stderr, "MISMATCH [%s] %s(%u): C %llu, Rust %llu\n", g_where, what, arg, want, got);
}

static void check(const char* what, uint32_t arg, unsigned long long want, unsigned long long got) {
    g_checks++;
    if (want != got) mismatch(what, arg, want, got);
}

static lumen_card_placement_handle_t h(uint32_t id) {
    lumen_card_placement_handle_t handle;
    handle.id = id;
    return handle;
}

static int op_init(void) {
    int a = c_ref_lumen_card_placement_init();
    int b = lumen_card_placement_init();
    check("init", 0, (unsigned)a, (unsigned)b);
    return a;
}

static void op_shutdown(void) {
    c_ref_lumen_card_placement_shutdown();
    lumen_card_placement_shutdown();
}

/* null_out / null_desc select NULL pointers. Returns the C result and the
 * C out handle id. */
static int op_create(uint32_t flags, int null_out, int null_desc, uint32_t* out_id) {
    lumen_card_placement_desc_t desc_a, desc_b;
    lumen_card_placement_handle_t out_a, out_b;
    uint32_t sentinel = next_u32();
    int a, b;
    memset(&desc_a, 0, sizeof desc_a);
    memset(&desc_b, 0, sizeof desc_b);
    desc_a.flags = desc_b.flags = flags;
    desc_a.user_data = desc_b.user_data = (void*)(uintptr_t)sentinel;
    out_a.id = out_b.id = sentinel;
    a = c_ref_lumen_card_placement_create(null_out ? NULL : &out_a, null_desc ? NULL : &desc_a);
    b = lumen_card_placement_create(null_out ? NULL : &out_b, null_desc ? NULL : &desc_b);
    check("create", flags, (unsigned)a, (unsigned)b);
    check("create out id", flags, out_a.id, out_b.id);
    if (out_id) *out_id = out_a.id;
    return a;
}

static void op_destroy(uint32_t id) {
    c_ref_lumen_card_placement_destroy(h(id));
    lumen_card_placement_destroy(h(id));
}

static void op_is_valid(uint32_t id) {
    check("is_valid", id, c_ref_lumen_card_placement_is_valid(h(id)), lumen_card_placement_is_valid(h(id)));
}

static void op_get_info(uint32_t id, int null_out) {
    lumen_card_placement_info_t a, b;
    int ra, rb;
    memset(&a, 0xAB, sizeof a);
    memset(&b, 0xAB, sizeof b);
    ra = c_ref_lumen_card_placement_get_info(h(id), null_out ? NULL : &a);
    rb = lumen_card_placement_get_info(h(id), null_out ? NULL : &b);
    check("get_info", id, (unsigned)ra, (unsigned)rb);
    g_checks++;
    if (memcmp(&a, &b, INFO_CMP_BYTES) != 0) {
        unsigned char ia, ib;
        memcpy(&ia, (unsigned char*)&a + offsetof(lumen_card_placement_info_t, initialized), 1);
        memcpy(&ib, (unsigned char*)&b + offsetof(lumen_card_placement_info_t, initialized), 1);
        mismatch("get_info out (id<<40|flags<<8|initialized)", id,
                 ((unsigned long long)a.id << 40) ^ ((unsigned long long)a.flags << 8) ^ ia,
                 ((unsigned long long)b.id << 40) ^ ((unsigned long long)b.flags << 8) ^ ib);
    }
}

static void op_count(void) {
    check("get_count", 0, c_ref_lumen_card_placement_get_count(), lumen_card_placement_get_count());
}

static void op_memory(void) {
    check("get_memory_usage", 0, c_ref_lumen_card_placement_get_memory_usage(),
          lumen_card_placement_get_memory_usage());
}

static void op_stubs(uint32_t id) {
    uint32_t payload = next_u32();
    size_t size = next_u32() & 63;
    const void* data = (next_u32() & 1) ? (const void*)&payload : NULL;
    check("update", id, (unsigned)c_ref_lumen_card_placement_update(h(id), data, size),
          (unsigned)lumen_card_placement_update(h(id), data, size));
    c_ref_lumen_card_placement_mark_dirty(h(id));
    lumen_card_placement_mark_dirty(h(id));
    check("process_pending", 0, (unsigned)c_ref_lumen_card_placement_process_pending(),
          (unsigned)lumen_card_placement_process_pending());
}

static void op_debug_print(void) {
    c_ref_lumen_card_placement_debug_print();
    fflush(stdout);
    lumen_card_placement_debug_print();
    fflush(stdout);
    g_debug_prints++;
}

static void sweep(void) {
    uint32_t id;
    for (id = 0; id < CAP + 4; id++) {
        op_is_valid(id);
        op_get_info(id, 0);
    }
    op_is_valid(UINT32_MAX);
    op_count();
}

static uint32_t random_id(void) {
    uint32_t r = next_u32() % 100;
    if (r < 80) return next_u32() % (CAP + 4);
    if (r < 90) return CAP - 2 + next_u32() % 4;
    return next_u32();
}

static void scripted(void) {
    lumen_card_placement_handle_t slots[CAP];
    uint32_t id, hole_id, i;
    g_where = "scripted";

    /* Before init. */
    op_is_valid(0);
    op_create(0, 0, 0, NULL);
    op_count();
    op_get_info(0, 0);
    op_stubs(0);
    op_destroy(0);
    op_debug_print();

    op_init();
    op_init();
    op_create(1, 1, 0, NULL);
    op_create(1, 0, 1, NULL);
    op_create(1, 1, 1, NULL);
    op_count();
    op_create(0xABCD, 0, 0, &id);
    op_get_info(id, 0);
    op_get_info(id, 1);
    op_get_info(CAP, 0);
    op_destroy(CAP);
    op_destroy(5);
    op_destroy(UINT32_MAX);
    op_count();
    op_stubs(id);
    op_memory();
    op_debug_print();
    op_init(); /* init while live keeps the slot */
    sweep();
    op_destroy(id);
    op_destroy(id);
    sweep();

    for (i = 0; i < CAP; i++) {
        op_create(i * 2654435761u, 0, 0, &slots[i].id);
    }
    op_count();
    op_create(1, 0, 0, NULL); /* -2, out handle untouched */
    op_debug_print();
    op_destroy(slots[9].id);
    op_create(77, 0, 0, &hole_id);
    op_create(78, 0, 0, NULL);
    sweep();

    op_shutdown();
    sweep();
    op_create(1, 0, 0, NULL);
    op_destroy(slots[2].id); /* no-op after shutdown */
    op_memory();
    op_debug_print();
    op_init(); /* wipes the kept slots */
    sweep();
    op_create(5, 0, 0, NULL);
    sweep();
    op_shutdown();
    (void)hole_id;
}

static void random_stream(void) {
    long n;
    g_where = "random";
    for (n = 0; n < OPS_PER_STREAM; n++) {
        uint32_t r = next_u32() % 1000;
        if (r < 380) {
            uint32_t m = next_u32() % 100;
            op_create(next_u32(), m < 3, m >= 3 && m < 6, NULL);
        } else if (r < 600) {
            op_destroy(random_id());
        } else if (r < 700) {
            op_is_valid(random_id());
        } else if (r < 800) {
            op_get_info(random_id(), next_u32() % 50 == 0);
        } else if (r < 850) {
            op_count();
        } else if (r < 870) {
            op_memory();
        } else if (r < 960) {
            op_stubs(random_id());
        } else if (r < 985) {
            op_init();
        } else if (r < 995) {
            op_shutdown();
        } else {
            op_debug_print();
        }
        if (n % SWEEP_EVERY == 0) sweep();
    }
    sweep();
}

static void compare_stdout(void) {
    FILE* f;
    char a[128], b[128];
    long pairs = 0;
    g_where = "debug_print";
    fflush(stdout);
    f = fopen(STDOUT_FILE, "r");
    if (!f) {
        fprintf(stderr, "cannot reopen %s\n", STDOUT_FILE);
        g_mismatches++;
        return;
    }
    while (fgets(a, sizeof a, f)) {
        g_checks++;
        if (!fgets(b, sizeof b, f)) {
            mismatch("debug_print missing Rust line", 0, 1, 0);
            break;
        }
        if (strcmp(a, b) != 0) {
            g_mismatches++;
            if (g_mismatches <= 20) fprintf(stderr, "MISMATCH debug_print: C \"%s\" Rust \"%s\"\n", a, b);
        }
        pairs++;
    }
    fclose(f);
    check("debug_print line pairs", 0, (unsigned long long)g_debug_prints, (unsigned long long)pairs);
}

int main(void) {
    long start, s;
    if (!freopen(STDOUT_FILE, "w", stdout)) {
        fprintf(stderr, "cannot redirect stdout to %s\n", STDOUT_FILE);
        return 1;
    }

    scripted();
    fprintf(stderr, "scripted: %ld checks\n", g_checks);

    start = g_checks;
    for (s = 0; s < STREAMS; s++) {
        op_init();
        random_stream();
        op_shutdown();
    }
    fprintf(stderr, "random: %d streams x %d ops, %ld checks\n", STREAMS, OPS_PER_STREAM, g_checks - start);

    start = g_checks;
    compare_stdout();
    fprintf(stderr, "debug_print: %ld line pairs, %ld checks\n", g_debug_prints, g_checks - start);
    fclose(stdout);
    remove(STDOUT_FILE);

    fprintf(stderr, "card_placement parity: %ld checks, %ld mismatches\n", g_checks, g_mismatches);
    if (g_mismatches && !PARITY_REPORT_ONLY) return 1;
    return 0;
}
