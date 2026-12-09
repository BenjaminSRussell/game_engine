/*
 * save_system_corrupt_test.c
 * Loads valid and corrupt save files through the C save system. The
 * oversized-header case must be rejected before the payload is read: the
 * payload is larger than the 1 MiB save buffer.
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

static const char *kPath = "save_slot_0.sav";
static const uint32_t kBig = 2u * 1024 * 1024;
static uint8_t g_out[4 * 1024 * 1024];
static uint8_t g_file[28 + 2 * 1024 * 1024];

static void fail(const char *msg) {
    fprintf(stderr, "FAIL: %s\n", msg);
    exit(1);
}

static void patch(long off, const void *bytes, size_t n) {
    FILE *f = fopen(kPath, "r+b");
    if (!f)
        fail("open save for patch");
    fseek(f, off, SEEK_SET);
    fwrite(bytes, 1, n, f);
    fclose(f);
}

static uint32_t checksum_of(const uint8_t *data, size_t n) {
    uint32_t c = 0;
    for (size_t i = 0; i < n; i++)
        c = ((c << 1) | (c >> 31)) ^ data[i];
    return c;
}

int main(void) {
    uint8_t payload[16];
    uint32_t got = 0;
    for (int i = 0; i < 16; i++)
        payload[i] = (uint8_t)(i * 7 + 1);

    if (!save_init())
        fail("save_init");
    if (!save_game(0, payload, sizeof payload))
        fail("save_game");

    /* A valid save loads and round-trips. */
    if (!load_game(0, g_out, sizeof g_out, &got) || got != 16 ||
        memcmp(g_out, payload, 16) != 0)
        fail("valid save should load");

    /* Truncated payload: the header promises 16 bytes, the file has 4. */
    if (truncate(kPath, sizeof(SaveHeader) + 4) != 0)
        fail("truncate");
    if (load_game(0, g_out, sizeof g_out, &got))
        fail("truncated save should not load");
    if (!save_game(0, payload, sizeof payload))
        fail("re-save after truncate");

    /* Bad checksum: flip one payload byte. */
    {
        uint8_t flip = 0xFF;
        patch(sizeof(SaveHeader) + 3, &flip, 1);
    }
    if (load_game(0, g_out, sizeof g_out, &got))
        fail("bad-checksum save should not load");
    if (!save_game(0, payload, sizeof payload))
        fail("re-save after checksum");

    /* Oversized header: a 2 MiB payload with a correct checksum. The save
     * buffer is 1 MiB, so the load must be rejected before the read. */
    {
        uint32_t big = kBig;
        FILE *f;
        patch(offsetof(SaveHeader, uncompressed_size), &big, 4);
        patch(offsetof(SaveHeader, compressed_size), &big, 4);
        f = fopen(kPath, "ab");
        if (!f)
            fail("append big payload");
        memset(g_file, 0xAB, sizeof g_file);
        fwrite(g_file, 1, kBig, f);
        fclose(f);

        f = fopen(kPath, "rb");
        if (!f || fread(g_file, 1, sizeof g_file, f) == 0)
            fail("read back big save");
        fclose(f);
        patch(offsetof(SaveHeader, checksum),
              &(uint32_t){checksum_of(g_file + 28, kBig)}, 4);
    }
    memset(g_out, 0x55, sizeof g_out);
    if (load_game(0, g_out, sizeof g_out, &got))
        fail("oversized save should not load");
    if (g_out[0] != 0x55 || g_out[sizeof g_out - 1] != 0x55)
        fail("oversized load must not write the caller's buffer");

    save_shutdown();
    printf("save system corrupt tests: ok\n");
    return 0;
}
