/*
 * save_system_fuzz.c
 * Seeded mutation fuzzer for the C save loader. It writes a valid save, then
 * loads mutants of its file: bit flips, header fields set to edge values,
 * truncation, appended garbage and byte runs. A mutant may be rejected; none may
 * crash. Run under ASan+UBSan for the real check.
 *
 *   save_system_fuzz <seed> <iterations>
 */

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

typedef struct {
    char magic[8];
    uint32_t version, timestamp, checksum, compressed_size, uncompressed_size;
} SaveHeader;

bool save_init(void);
void save_shutdown(void);
bool save_game(uint32_t slot, const void *data, uint32_t size);
bool load_game(uint32_t slot, void *out, uint32_t max, uint32_t *out_size);

void unified_logger_log(int level, int category, const char *file, int line,
                        const char *function, const char *format, ...) {
    (void)level;
    (void)category;
    (void)file;
    (void)line;
    (void)function;
    (void)format;
}

#define MAX_FILE (64 * 1024)
#define SLOT_PATH "save_slot_0.sav"

static uint64_t rng_state;

static uint32_t rng(void) {
    rng_state ^= rng_state >> 12;
    rng_state ^= rng_state << 25;
    rng_state ^= rng_state >> 27;
    return (uint32_t)((rng_state * 2685821657736338717ULL) >> 32);
}

static void die(const char *msg) {
    fprintf(stderr, "FUZZ ERROR: %s\n", msg);
    exit(2);
}

static void mutate(uint8_t *buf, size_t *len) {
    static const uint32_t interesting[] = {0u, 1u, 0x7FFFFFFFu, 0x80000000u,
                                           0xFFFFFFFFu, 0x100000u, 0x100001u, 0x200000u};
    int kind = (int)(rng() % 5);
    if (kind == 0 && *len > 0) {
        for (int k = 0; k < 1 + (int)(rng() % 4); k++)
            buf[rng() % *len] ^= (uint8_t)(1u << (rng() % 8));
    } else if (kind == 1 && *len >= 4) {
        size_t off = rng() % (*len - 3);
        uint32_t v = (rng() & 1) ? interesting[rng() % 8] : rng();
        memcpy(buf + off, &v, 4);
    } else if (kind == 2) {
        *len = rng() % (*len + 1);
    } else if (kind == 3) {
        size_t extra = 1 + rng() % 64;
        for (size_t k = 0; k < extra && *len < MAX_FILE; k++)
            buf[(*len)++] = (uint8_t)rng();
    } else if (*len > 0) {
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
    static uint8_t out[4 * 1024 * 1024];
    unsigned long seed = argc > 1 ? strtoul(argv[1], NULL, 10) : 1;
    unsigned long iters = argc > 2 ? strtoul(argv[2], NULL, 10) : 1000;
    uint8_t payload[32];
    size_t good_len;
    unsigned long loaded = 0, rejected = 0;

    rng_state = seed * 0x9E3779B97F4A7C15ULL + 1;
    for (int i = 0; i < 32; i++)
        payload[i] = (uint8_t)(i * 3 + 1);
    if (!save_init())
        die("save_init");
    if (!save_game(0, payload, sizeof payload))
        die("save_game");

    {
        FILE *f = fopen(SLOT_PATH, "rb");
        if (!f)
            die("open good save");
        good_len = fread(good, 1, sizeof good, f);
        fclose(f);
    }

    for (unsigned long it = 0; it < iters; it++) {
        size_t len = good_len;
        uint32_t got = 0;
        FILE *f;
        memcpy(mut, good, good_len);
        for (int m = 0; m < 1 + (int)(rng() % 3); m++)
            mutate(mut, &len);
        f = fopen(SLOT_PATH, "wb");
        if (!f)
            die("write mutant");
        if (len)
            fwrite(mut, 1, len, f);
        fclose(f);

        if (load_game(0, out, sizeof out, &got))
            loaded++;
        else
            rejected++;
    }

    save_shutdown();
    remove(SLOT_PATH);
    printf("save system fuzz: seed %lu, %lu iterations, %lu loaded, %lu rejected, no crash\n",
           seed, iters, loaded, rejected);
    return 0;
}
