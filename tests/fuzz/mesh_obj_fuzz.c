/*
 * mesh_obj_fuzz.c
 * Seeded fuzzer for the OBJ mesh loader. It writes random OBJ-like text (vertex,
 * texcoord and normal lines; faces with valid, zero, negative and huge indices;
 * garbage lines), loads it, and frees any mesh that came back. A file may load or
 * fail; none may crash. Run under ASan+UBSan for the real check.
 *
 *   mesh_obj_fuzz <seed> <iterations>
 */

#include "mesh_loader.h"
#include "mesh.h"

#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define OBJ_FILE "fuzz_mesh.obj"

static uint64_t rng_state;

static uint32_t rng(void) {
    rng_state ^= rng_state >> 12;
    rng_state ^= rng_state << 25;
    rng_state ^= rng_state >> 27;
    return (uint32_t)((rng_state * 2685821657736338717ULL) >> 32);
}

/* An index: mostly small, sometimes zero, negative, or huge. */
static void put_index(FILE *f, int max_valid) {
    switch (rng() % 8) {
    case 0: fprintf(f, "%d", -(int)(rng() % 6) - 1); break;
    case 1: fprintf(f, "0"); break;
    case 2: fprintf(f, "%u", rng()); break;
    case 3: fprintf(f, "2147483647"); break;
    default: fprintf(f, "%d", 1 + (int)(rng() % (max_valid > 0 ? max_valid + 2 : 3))); break;
    }
}

static void write_obj(int verts, int uvs, int norms) {
    FILE *f = fopen(OBJ_FILE, "w");
    int lines = 1 + (int)(rng() % 60);
    if (!f)
        exit(2);
    for (int i = 0; i < verts; i++)
        fprintf(f, "v %f %f %f\n", (double)(rng() % 100) / 7.0, 0.5, -1.25);
    for (int i = 0; i < uvs; i++)
        fprintf(f, "vt %f %f\n", 0.25, (double)(rng() % 10));
    for (int i = 0; i < norms; i++)
        fprintf(f, "vn 0 1 0\n");
    for (int l = 0; l < lines; l++) {
        int kind = (int)(rng() % 10);
        if (kind < 4) {
            int n = 3 + (int)(rng() % 36); /* up to 38 corners: past the 32 cap */
            fprintf(f, "f");
            for (int k = 0; k < n; k++) {
                fprintf(f, " ");
                put_index(f, verts);
                if (rng() % 2) {
                    fprintf(f, "/");
                    put_index(f, uvs);
                    if (rng() % 2) {
                        fprintf(f, "/");
                        put_index(f, norms);
                    }
                }
            }
            fprintf(f, "\n");
        } else if (kind < 7) {
            fprintf(f, "v %d %d\n", (int)rng(), (int)rng());
        } else if (kind == 7) {
            fprintf(f, "# comment %u\n", rng());
        } else if (kind == 8) {
            fprintf(f, "garbage %u %s\n", rng(), "x/y/z");
        } else {
            fprintf(f, "\n");
        }
    }
    fclose(f);
}

int main(int argc, char **argv) {
    unsigned long seed = argc > 1 ? strtoul(argv[1], NULL, 10) : 1;
    unsigned long iters = argc > 2 ? strtoul(argv[2], NULL, 10) : 1000;
    unsigned long loaded = 0;

    rng_state = seed * 0x9E3779B97F4A7C15ULL + 1;
    for (unsigned long it = 0; it < iters; it++) {
        int verts = (int)(rng() % 12);
        int uvs = (int)(rng() % 6);
        int norms = (int)(rng() % 6);
        mesh_t *mesh;
        write_obj(verts, uvs, norms);
        mesh = mesh_load_obj(OBJ_FILE);
        if (mesh) {
            loaded++;
            mesh_destroy(mesh);
        }
    }

    remove(OBJ_FILE);
    printf("mesh obj fuzz: seed %lu, %lu iterations, %lu loaded, no crash\n", seed, iters, loaded);
    return 0;
}
