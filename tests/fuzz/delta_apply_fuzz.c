/*
 * delta_apply_fuzz.c
 * Seeded fuzzer for delta_compressor_apply_delta, the receive path for delta
 * diffs. It keeps a few snapshots, then feeds random diffs (random bytes at random
 * sizes, and bit-flipped copies of diffs the compressor itself generated) with
 * varied base sequences. A diff may be rejected; none may crash.
 *
 *   delta_apply_fuzz <seed> <iterations>
 */

#include "network/replication/delta_compression.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static uint64_t rng_state;

static uint32_t rng(void) {
    rng_state ^= rng_state >> 12;
    rng_state ^= rng_state << 25;
    rng_state ^= rng_state >> 27;
    return (uint32_t)((rng_state * 2685821657736338717ULL) >> 32);
}

int main(int argc, char **argv) {
    unsigned long seed = argc > 1 ? strtoul(argv[1], NULL, 10) : 1;
    unsigned long iters = argc > 2 ? strtoul(argv[2], NULL, 10) : 1000;
    static uint8_t diff[DELTA_MAX_STATE_SIZE + 64];
    static uint8_t state[DELTA_MAX_STATE_SIZE];
    DeltaCompressor *c;

    rng_state = seed * 0x9E3779B97F4A7C15ULL + 1;
    c = delta_compressor_create();
    if (!c) {
        fprintf(stderr, "create failed\n");
        return 1;
    }

    for (unsigned long it = 0; it < iters; it++) {
        uint32_t size;
        uint32_t base = rng() % 6;

        /* Refresh the current state and occasionally snapshot it. */
        for (uint32_t i = 0; i < 64; i++)
            state[i] = (uint8_t)rng();
        delta_compressor_set_state(c, state, 64);
        if (rng() % 3 == 0)
            delta_compressor_create_snapshot(c);

        if (rng() % 2 == 0) {
            size = rng() % (DELTA_MAX_STATE_SIZE + 32);
            for (uint32_t i = 0; i < size; i++)
                diff[i] = (uint8_t)rng();
        } else {
            /* A diff the compressor generated from the current state, then flipped. */
            size = DELTA_MAX_STATE_SIZE + 64;
            if (!delta_compressor_generate_delta(c, base, diff, &size))
                size = 0;
            if (size > 0 && rng() % 2 == 0)
                diff[rng() % size] ^= (uint8_t)(1u << (rng() % 8));
        }

        delta_compressor_apply_delta(c, diff, size, base);
    }

    delta_compressor_destroy(c);
    printf("delta apply fuzz: seed %lu, %lu iterations, no crash\n", seed, iters);
    return 0;
}
