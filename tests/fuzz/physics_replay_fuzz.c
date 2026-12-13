/*
 * physics_replay_fuzz.c
 * Seeded mutation fuzzer for the deterministic replay loader. It writes a valid
 * replay, then loads many mutants of it: bit flips, counts set to edge values,
 * truncation and appended garbage. Any mutant may fail to load; none may crash
 * or hang. Run under ASan+UBSan for the real check.
 *
 *   physics_replay_fuzz <seed> <iterations>
 */

#include "deterministic_replay.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define MAX_FILE (64 * 1024)
#define MUT_FILE "fuzz_mutant.rpl"
#define GOOD_FILE "fuzz_good.rpl"

static uint64_t rng_state;

static uint32_t rng(void) {
    /* xorshift64*: deterministic for a given seed. */
    rng_state ^= rng_state >> 12;
    rng_state ^= rng_state << 25;
    rng_state ^= rng_state >> 27;
    return (uint32_t)((rng_state * 2685821657736338717ULL) >> 32);
}

static void die(const char *msg) {
    fprintf(stderr, "FUZZ ERROR: %s\n", msg);
    exit(2);
}

static size_t read_all(const char *path, uint8_t *buf, size_t cap) {
    FILE *f = fopen(path, "rb");
    size_t n;
    if (!f)
        die("open");
    n = fread(buf, 1, cap, f);
    fclose(f);
    return n;
}

static void write_all(const char *path, const uint8_t *buf, size_t n) {
    FILE *f = fopen(path, "wb");
    if (!f)
        die("write");
    if (n)
        fwrite(buf, 1, n, f);
    fclose(f);
}

static void save_good(void) {
    replay_context_t *ctx = NULL;
    body_state_t body[3];
    if (replay_init(&ctx) != REPLAY_SUCCESS)
        die("init");
    memset(body, 0, sizeof body);
    for (int i = 0; i < 3; i++)
        body[i].body_id = (uint32_t)i;
    replay_start_recording(ctx, 3);
    for (int i = 0; i < 4; i++)
        replay_save_frame(ctx, body, 3);
    replay_stop_recording(ctx);
    if (replay_save_to_file(ctx, GOOD_FILE) != REPLAY_SUCCESS)
        die("save good file");
    replay_shutdown(ctx);
}

static void mutate(uint8_t *buf, size_t *len) {
    static const uint32_t interesting[] = {0u, 1u, 2u, 0x7FFFFFFFu, 0x80000000u,
                                           0xFFFFFFFFu, 0xFFFFFFF0u, 0x10000u};
    int kind = (int)(rng() % 5);
    if (kind == 0 && *len > 0) {
        /* Flip a few bits anywhere. */
        for (int k = 0; k < 1 + (int)(rng() % 4); k++)
            buf[rng() % *len] ^= (uint8_t)(1u << (rng() % 8));
    } else if (kind == 1 && *len >= 4) {
        /* Set a 32-bit field (a count, size or checksum) to an edge value. */
        size_t off = (rng() % (*len - 3));
        uint32_t v = (rng() & 1) ? interesting[rng() % 8] : rng();
        memcpy(buf + off, &v, 4);
    } else if (kind == 2) {
        /* Truncate. */
        *len = rng() % (*len + 1);
    } else if (kind == 3) {
        /* Append garbage. */
        size_t extra = 1 + rng() % 64;
        for (size_t k = 0; k < extra && *len < MAX_FILE; k++)
            buf[(*len)++] = (uint8_t)rng();
    } else if (*len > 0) {
        /* Overwrite a run with one byte value. */
        size_t off = rng() % *len;
        size_t run = 1 + rng() % 32;
        if (off + run > *len)
            run = *len - off;
        memset(buf + off, (int)(rng() & 0xFF), run);
    }
}

int main(int argc, char **argv) {
    static uint8_t good[MAX_FILE];
    static uint8_t mut[MAX_FILE];
    unsigned long seed = argc > 1 ? strtoul(argv[1], NULL, 10) : 1;
    unsigned long iters = argc > 2 ? strtoul(argv[2], NULL, 10) : 1000;
    size_t good_len;
    replay_context_t *ctx = NULL;
    unsigned long loaded = 0, rejected = 0;

    rng_state = seed * 0x9E3779B97F4A7C15ULL + 1;
    if (replay_init(&ctx) != REPLAY_SUCCESS)
        die("init");
    save_good();
    good_len = read_all(GOOD_FILE, good, sizeof good);

    for (unsigned long it = 0; it < iters; it++) {
        size_t len = good_len;
        memcpy(mut, good, good_len);
        for (int m = 0; m < 1 + (int)(rng() % 3); m++)
            mutate(mut, &len);
        write_all(MUT_FILE, mut, len);

        if (replay_load_from_file(ctx, MUT_FILE) == REPLAY_SUCCESS)
            loaded++;
        else
            rejected++;
    }

    replay_shutdown(ctx);
    remove(GOOD_FILE);
    remove(MUT_FILE);
    printf("physics replay fuzz: seed %lu, %lu iterations, %lu loaded, %lu rejected, no crash\n",
           seed, iters, loaded, rejected);
    return 0;
}
