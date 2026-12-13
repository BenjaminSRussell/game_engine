/*
 * rpc_process_fuzz.c
 * Seeded fuzzer for the RPC wire decoder. It registers a few handlers, then feeds
 * random packets (random bytes, random sizes, plausible headers, reliable and
 * ack flags) into rpc_process_packet, and dispatches names directly. A packet may
 * be rejected; none may crash. Run under ASan+UBSan for the real check.
 *
 *   rpc_process_fuzz <seed> <iterations>
 */

#include "include/network/rpc_system.h"
#include "include/network/packet.h"
#include "include/core/logging/unified_logger.h"
#include <stddef.h>

#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

void unified_logger_log(LogLevel level, LogCategory category, const char *file,
                        int line, const char *function, const char *format, ...) {
    (void)level;
    (void)category;
    (void)file;
    (void)line;
    (void)function;
    (void)format;
}

/* Network send stubs: the decoder replies through these. */
int network_client_send(PacketType type, const void *data, size_t size) {
    (void)type;
    (void)data;
    (void)size;
    return 0;
}

int network_server_send_to_client(uint32_t client_id, PacketType type, const void *data, size_t size) {
    (void)client_id;
    (void)type;
    (void)data;
    (void)size;
    return 0;
}

int network_server_broadcast(PacketType type, const void *data, size_t size) {
    (void)type;
    (void)data;
    (void)size;
    return 0;
}

static volatile uint32_t handled;

static void handler_a(uint32_t s, uint32_t r, void *data, uint32_t size) {
    /* Touch the data so an out-of-range size would be visible to ASan. */
    if (data && size)
        handled += ((uint8_t *)data)[size - 1];
    (void)s;
    (void)r;
}

static void handler_b(uint32_t s, uint32_t r, void *data, uint32_t size) {
    (void)s;
    (void)r;
    (void)data;
    handled += size;
}

static uint64_t rng_state;

static uint32_t rng(void) {
    rng_state ^= rng_state >> 12;
    rng_state ^= rng_state << 25;
    rng_state ^= rng_state >> 27;
    return (uint32_t)((rng_state * 2685821657736338717ULL) >> 32);
}

static const char *names[] = {"move", "fire", "__ACK__", "", "a_very_long_rpc_name_that_exceeds_the_limit_for_names_xxxxxxxxxxxxxxxxxxxxx"};

/* Builds a packet the decoder expects: flags, name, request id, data size, data. */
static uint16_t build_packet(uint8_t *out, uint16_t cap) {
    uint16_t n = 0;
    const char *name = names[rng() % 5];
    size_t nlen = strlen(name);
    uint8_t flags = (uint8_t)rng();
    uint32_t req = rng();
    uint16_t dsize = (uint16_t)(rng() % 3 == 0 ? rng() : rng() % 64);
    out[n++] = flags;
    out[n++] = (uint8_t)(rng() % 4 == 0 ? rng() : nlen);
    if (nlen) {
        memcpy(&out[n], name, nlen);
        n = (uint16_t)(n + nlen);
    }
    memcpy(&out[n], &req, 4);
    n = (uint16_t)(n + 4);
    memcpy(&out[n], &dsize, 2);
    n = (uint16_t)(n + 2);
    for (uint16_t i = 0; i < 64 && n < cap; i++)
        out[n++] = (uint8_t)rng();
    return n;
}

int main(int argc, char **argv) {
    static uint8_t buf[MAX_PACKET_SIZE + 64];
    unsigned long seed = argc > 1 ? strtoul(argv[1], NULL, 10) : 1;
    unsigned long iters = argc > 2 ? strtoul(argv[2], NULL, 10) : 1000;

    rng_state = seed * 0x9E3779B97F4A7C15ULL + 1;
    rpc_init();
    rpc_register("move", handler_a);
    rpc_register("fire", handler_b);

    for (unsigned long it = 0; it < iters; it++) {
        uint16_t size;
        if (rng() % 5 == 0) {
            /* Random bytes at a random size, including below the header. */
            size = (uint16_t)(rng() % (MAX_PACKET_SIZE + 8));
            for (uint16_t i = 0; i < size; i++)
                buf[i] = (uint8_t)rng();
        } else {
            size = build_packet(buf, sizeof buf);
            if (rng() % 4 == 0 && size > 0)
                buf[rng() % size] ^= (uint8_t)(1u << (rng() % 8));
        }
        rpc_process_packet(rng() % 4, buf, size);
        if (rng() % 16 == 0)
            rpc_dispatch(names[rng() % 5], rng() % 4, rng(), buf, rng() % 128);
    }

    rpc_shutdown();
    printf("rpc process fuzz: seed %lu, %lu iterations, no crash\n", seed, iters);
    return 0;
}
