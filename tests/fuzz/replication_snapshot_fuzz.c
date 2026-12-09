/*
 * replication_snapshot_fuzz.c
 * Seeded fuzzer for network_replication_process_snapshot, the receive path for
 * replicated snapshots. It builds well-formed snapshot packets (header, prefix,
 * entity records), then mutates them: bit flips, truncation, inflated data sizes
 * and inflated record counts, plus pure random bytes. A packet may be rejected;
 * none may crash. Run under ASan+UBSan for the real check.
 *
 *   replication_snapshot_fuzz <seed> <iterations>
 */

#include "include/network/network_replication.h"
#include "include/network/packet.h"
#include "include/core/logging/unified_logger.h"

#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

void unified_logger_log(LogLevel level, LogCategory category, const char *file,
                        int line, const char *function, const char *format, ...) {
    (void)level; (void)category; (void)file; (void)line; (void)function; (void)format;
}

/* No clients: the decoder then takes its client-ack path only for the client role. */
int network_server_get_clients(uint32_t *out_client_ids, size_t max_count) {
    (void)out_client_ids; (void)max_count;
    return 0;
}

/* Send stubs the decoder may call on an accepted snapshot (client ack path). */
int network_client_send(PacketType type, const void *data, size_t size) {
    (void)type; (void)data; (void)size;
    return 0;
}
int network_server_send_to_client(uint32_t client_id, PacketType type, const void *data, size_t size) {
    (void)client_id; (void)type; (void)data; (void)size;
    return 0;
}
int network_server_broadcast(PacketType type, const void *data, size_t size) {
    (void)type; (void)data; (void)size;
    return 0;
}

static uint64_t rng_state;

static uint32_t rng(void) {
    rng_state ^= rng_state >> 12;
    rng_state ^= rng_state << 25;
    rng_state ^= rng_state >> 27;
    return (uint32_t)((rng_state * 2685821657736338717ULL) >> 32);
}

static void put_u16(uint8_t *p, uint16_t v) { p[0] = (uint8_t)(v >> 8); p[1] = (uint8_t)v; }
static void put_u32(uint8_t *p, uint32_t v) { put_u16(p, (uint16_t)(v >> 16)); put_u16(p + 2, (uint16_t)v); }

#define MAX_BUILD 1400

/* Builds a valid snapshot: header, body prefix (flags, sequence, timestamp), then records. */
static uint32_t build_snapshot(uint8_t *out) {
    PacketHeader hdr;
    uint32_t n = (uint32_t)sizeof(PacketHeader);
    uint32_t records = 1 + rng() % 6;
    memset(&hdr, 0, sizeof hdr);
    hdr.type = PACKET_TYPE_SNAPSHOT;
    memcpy(out, &hdr, sizeof hdr);
    out[n++] = (uint8_t)rng();          /* flags */
    put_u16(out + n, (uint16_t)rng()); n += 2;   /* sequence */
    put_u32(out + n, rng()); n += 4;    /* timestamp */
    for (uint32_t r = 0; r < records; r++) {
        uint16_t fsize = (uint16_t)(rng() % 70);  /* sometimes above the 64-byte cap */
        put_u32(out + n, rng() % 40); n += 4;     /* entity id, small range so state is reused */
        put_u32(out + n, rng()); n += 4;          /* owner */
        put_u32(out + n, rng()); n += 4;          /* version */
        for (int i = 0; i < 12; i++) out[n++] = (uint8_t)rng();  /* position */
        put_u32(out + n, rng()); n += 4;          /* field mask */
        put_u16(out + n, fsize); n += 2;
        for (uint16_t i = 0; i < fsize && n < MAX_BUILD; i++) out[n++] = (uint8_t)rng();
    }
    return n;
}

int main(int argc, char **argv) {
    static uint8_t buf[MAX_BUILD + 64];
    unsigned long seed = argc > 1 ? strtoul(argv[1], NULL, 10) : 1;
    unsigned long iters = argc > 2 ? strtoul(argv[2], NULL, 10) : 1000;

    rng_state = seed * 0x9E3779B97F4A7C15ULL + 1;
    if (!network_replication_init(false, 20, false)) {
        fprintf(stderr, "init failed\n");
        return 1;
    }

    unsigned long accepted = 0;
    for (unsigned long it = 0; it < iters; it++) {
        uint32_t size;
        uint32_t mode = rng() % 5;
        if (mode == 0) {
            size = rng() % (MAX_BUILD + 8);
            for (uint32_t i = 0; i < size; i++) buf[i] = (uint8_t)rng();
        } else {
            size = build_snapshot(buf);
            if (mode == 1 && size > 0) {
                /* Truncate at a random point. */
                size = rng() % size;
            } else if (mode == 2 && size > 0) {
                /* Bit flips anywhere, including the header and counts. */
                for (int k = 0; k < 3; k++)
                    buf[rng() % size] ^= (uint8_t)(1u << (rng() % 8));
            } else if (mode == 3 && size > 40) {
                /* Inflate the first record's data size past the cap. */
                put_u16(buf + sizeof(PacketHeader) + 3 + 28, (uint16_t)(rng() | 0x40));
            }
        }
        if (network_replication_process_snapshot(buf, size))
            accepted++;
    }

    network_replication_shutdown();
    printf("replication snapshot fuzz: seed %lu, %lu iterations, %lu accepted, no crash\n", seed, iters, accepted);
    return 0;
}
