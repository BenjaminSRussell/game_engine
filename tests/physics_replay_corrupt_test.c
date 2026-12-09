/*
 * physics_replay_corrupt_test.c
 * Loads corrupt replay files through the deterministic replay loader. A frame
 * whose body count is too large to allocate must fail cleanly; a truncated or
 * bad-checksum file must not leave the context in a state the next load can
 * corrupt.
 */

#include "deterministic_replay.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static void fail(const char *msg) {
    fprintf(stderr, "FAIL: %s\n", msg);
    exit(1);
}

#define MAGIC 0x52454C41u /* REPLAY_MAGIC_NUMBER in deterministic_replay.c */
#define REPLAY_VERSION_FILE 1 /* REPLAY_VERSION in deterministic_replay.c */

/* Writes a file: header (frame_count), then frame 0 with the given body count
 * and checksum, and no body data. */
static void write_file(const char *path, uint32_t frame_count, uint32_t body_count0,
                       uint32_t checksum0) {
    FILE *f = fopen(path, "wb");
    replay_header_t header;
    uint32_t zero = 0;
    if (!f)
        fail("open file");
    memset(&header, 0, sizeof header);
    header.magic_number = MAGIC;
    header.version = REPLAY_VERSION_FILE;
    header.header_size = sizeof header;
    header.frame_count = frame_count;
    header.body_count = 1;
    fwrite(&header, sizeof header, 1, f);
    fwrite(&zero, sizeof zero, 1, f);       /* frame_number */
    fwrite(&zero, sizeof zero, 1, f);       /* timestamp */
    fwrite(&body_count0, sizeof body_count0, 1, f);
    fwrite(&zero, sizeof zero, 1, f);       /* input_count */
    fwrite(&checksum0, sizeof checksum0, 1, f);
    fclose(f);
}

static void save_good(const char *path) {
    replay_context_t *ctx = NULL;
    body_state_t body;
    if (replay_init(&ctx) != REPLAY_SUCCESS)
        fail("init for save");
    memset(&body, 0, sizeof body);
    if (replay_start_recording(ctx, 1) != REPLAY_SUCCESS)
        fail("start recording");
    for (int i = 0; i < 3; i++)
        if (replay_save_frame(ctx, &body, 1) != REPLAY_SUCCESS)
            fail("save frame");
    replay_stop_recording(ctx);
    if (replay_save_to_file(ctx, path) != REPLAY_SUCCESS)
        fail("save file");
    replay_shutdown(ctx);
}

int main(void) {
    replay_context_t *ctx = NULL;

    if (replay_init(&ctx) != REPLAY_SUCCESS)
        fail("init");

    save_good("pr_good.rpl");
    if (replay_load_from_file(ctx, "pr_good.rpl") != REPLAY_SUCCESS)
        fail("valid file should load");

    /* A frame claiming a body count too large to allocate. The loader must
     * report out-of-memory, not write through a NULL buffer. */
    write_file("pr_huge.rpl", 1, 0x7FFFFFF0u, 0);
    if (replay_load_from_file(ctx, "pr_huge.rpl") == REPLAY_SUCCESS)
        fail("oversized body count should not load");

    /* A bad checksum on a two-frame file, then a valid load. The failed load
     * must not leave the context holding frame state the next load frees
     * beyond its end. */
    write_file("pr_badsum.rpl", 2, 0, 0x12345678u);
    if (replay_load_from_file(ctx, "pr_badsum.rpl") == REPLAY_SUCCESS)
        fail("bad checksum should not load");
    if (replay_load_from_file(ctx, "pr_good.rpl") != REPLAY_SUCCESS)
        fail("valid file should load after a failed load");

    replay_shutdown(ctx);
    remove("pr_good.rpl");
    remove("pr_huge.rpl");
    remove("pr_badsum.rpl");
    printf("physics replay corrupt tests: ok\n");
    return 0;
}
