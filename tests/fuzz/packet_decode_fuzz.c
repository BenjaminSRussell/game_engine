/*
 * packet_decode_fuzz.c
 * Seeded fuzzer for the packet decoder: feeds random bytes and sizes into
 * packet_init_read, then calls every typed read, the fragment header reader,
 * the decompressor and fragment reassembly. Any input may be rejected; none may
 * crash. Run under ASan+UBSan for the real check.
 *
 *   packet_decode_fuzz <seed> <iterations>
 */

#include "include/network/packet.h"

#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

void unified_logger_log(int level, int category, const char *file, int line,
                        const char *function, const char *format, ...) {
    (void)level;
    (void)category;
    (void)file;
    (void)line;
    (void)function;
    (void)format;
}

static uint64_t rng_state;

static uint32_t rng(void) {
    rng_state ^= rng_state >> 12;
    rng_state ^= rng_state << 25;
    rng_state ^= rng_state >> 27;
    return (uint32_t)((rng_state * 2685821657736338717ULL) >> 32);
}

/* Fill a buffer with a mix of random bytes and small/edge values. */
static void fill(uint8_t *buf, size_t n) {
    for (size_t i = 0; i < n; i++)
        buf[i] = (uint8_t)((rng() % 4 == 0) ? (rng() % 3 == 0 ? 0xFF : 0x80) : rng());
}

static void exercise(const Packet *src_packet_bytes_unused, const uint8_t *in, uint16_t size,
                      FragmentBuffer *fb) {
    Packet p;
    uint8_t out_u8;
    uint16_t out_u16;
    uint32_t out_u32;
    uint64_t out_u64;
    float out_f;
    char str[64];
    uint8_t bytes[300];
    FragmentHeader fh;
    (void)src_packet_bytes_unused;

    if (!packet_init_read(&p, in, size))
        return;

    /* Each read may fail once the data runs out. Keep reading until one fails
     * or the reads are exhausted. */
    for (int i = 0; i < 20; i++) {
        uint32_t which = rng() % 12;
        uint16_t bsz = (uint16_t)(rng() % 300);
        switch (which) {
        case 0: packet_read_u8(&p, &out_u8); break;
        case 1: packet_read_u16(&p, &out_u16); break;
        case 2: packet_read_u32(&p, &out_u32); break;
        case 3: packet_read_u64(&p, &out_u64); break;
        case 4: packet_read_float(&p, &out_f); break;
        case 5: packet_read_string(&p, str, (uint16_t)(rng() % 65)); break;
        case 6: packet_read_bytes(&p, bytes, bsz); break;
        case 7: packet_read_fragment_header(&p, &fh); break;
        case 8: packet_read_i16(&p, (int16_t *)&out_u16); break;
        case 9: packet_read_i32(&p, (int32_t *)&out_u32); break;
        case 10: packet_read_i8(&p, (int8_t *)&out_u8); break;
        default: break;
        }
    }

    /* Decompress: only meaningful when the flag is set, so set it sometimes. */
    if (rng() % 2) {
        p.buffer[offsetof(PacketHeader, flags)] |= NET_PACKET_FLAG_COMPRESSED;
    }
    packet_decompress(&p);

    /* Reassembly with whatever fragment header the bytes describe. */
    if (fb) {
        Packet f;
        if (packet_init_read(&f, in, size)) {
            packet_reassemble_fragment(fb, &f);
        }
    }
}

int main(int argc, char **argv) {
    static uint8_t in[MAX_PACKET_SIZE + 64];
    unsigned long seed = argc > 1 ? strtoul(argv[1], NULL, 10) : 1;
    unsigned long iters = argc > 2 ? strtoul(argv[2], NULL, 10) : 1000;
    FragmentBuffer fb;
    unsigned long accepted = 0;

    rng_state = seed * 0x9E3779B97F4A7C15ULL + 1;
    memset(&fb, 0, sizeof fb);

    for (unsigned long it = 0; it < iters; it++) {
        /* Sizes cover below-header, normal, and above-MAX cases. */
        uint16_t size = (uint16_t)(rng() % 4 == 0 ? rng() % 40 : rng() % (MAX_PACKET_SIZE + 8));
        fill(in, size);
        if (size >= sizeof(PacketHeader) && rng() % 2) {
            /* Keep the header's size field plausible so later paths run. */
            uint32_t data_size = (uint32_t)(size - sizeof(PacketHeader));
            if (rng() % 2)
                memcpy(in + offsetof(PacketHeader, data_size), &(uint16_t){(uint16_t)data_size}, 2);
        }
        exercise(NULL, in, size, &fb);
        accepted++;
        if (rng() % 64 == 0)
            memset(&fb, 0, sizeof fb);
    }

    printf("packet decode fuzz: seed %lu, %lu iterations, no crash\n", seed, accepted);
    return 0;
}
