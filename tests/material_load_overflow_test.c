/*
 * material_load_overflow_test.c
 * A material line with a name longer than the 64-byte name field must load
 * without writing past the material. Before the fix, material_load_from_file
 * copied the whole name, and the bytes ran into the texture and shader ids,
 * which must stay zero when the file does not set them.
 */

#include "core/logging/unified_logger.h"
#include "materials/customization_loader.h"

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

/* Mirrors the Material layout in customization_loader.c (private there). */
typedef struct {
    float x, y, z;
} MirrorVec3;

typedef struct {
    int id;
    char name[64];
    MirrorVec3 albedo;
    MirrorVec3 normal;
    MirrorVec3 metallic;
    MirrorVec3 roughness;
    MirrorVec3 emissive;
    float transparency;
    int texture_id;
    int shader_id;
    int loaded;
} MirrorMaterial;

static void fail(const char *msg) {
    fprintf(stderr, "FAIL: %s\n", msg);
    exit(1);
}

int main(void) {
    char name[201];
    char line[320];
    FILE *f;
    int loaded;
    const MirrorMaterial *m;
    const MirrorMaterial *all;
    int before;
    int count = 0;

    material_customization_init();

    /* A 200-character name, no property tokens. */
    memset(name, 'A', 200);
    name[200] = '\0';
    snprintf(line, sizeof line, "material_%s\n", name);
    f = fopen("mat_long.txt", "w");
    if (!f)
        fail("open file");
    fputs(line, f);
    fclose(f);

    before = material_get_count();
    loaded = material_load_from_file("mat_long.txt");
    if (loaded != 1)
        fail("expected one material to load");
    if (material_get_count() != before + 1)
        fail("material count did not grow by one");

    /* Defaults come first, so the loaded material is the last one. */
    all = (const MirrorMaterial *)material_get_all(&count);
    m = &all[count - 1];

    /* The file sets neither texture nor shader, so both stay zero. */
    if (m->texture_id != 0)
        fail("name overflow wrote texture_id");
    if (m->shader_id != 0)
        fail("name overflow wrote shader_id");
    if (m->name[sizeof m->name - 1] != '\0')
        fail("name is not terminated inside its field");

    material_customization_shutdown();
    remove("mat_long.txt");
    printf("material load overflow tests: ok\n");
    return 0;
}
