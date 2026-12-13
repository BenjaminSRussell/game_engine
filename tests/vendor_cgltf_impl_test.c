/*
 * vendor_cgltf_impl_test.c
 * src/engine/vendor/cgltf/cgltf_impl.c included a header path that does not exist
 * ("include/vendor/cgltf.h"), so the translation unit never compiled. The header
 * lives at src/engine/cgltf.h. This test links the implementation and parses a
 * minimal glTF document through the public API.
 */

#include "../src/engine/cgltf.h"

#include <stdio.h>
#include <string.h>

static const char kMinimalGltf[] =
    "{\"asset\":{\"version\":\"2.0\"},\"scenes\":[{\"nodes\":[]}],\"scene\":0}";

int main(void) {
    cgltf_options options;
    cgltf_data *data = NULL;
    cgltf_result result;

    memset(&options, 0, sizeof options);
    result = cgltf_parse(&options, kMinimalGltf, sizeof kMinimalGltf - 1, &data);
    if (result != cgltf_result_success) {
        fprintf(stderr, "FAIL: cgltf_parse returned %d\n", (int)result);
        return 1;
    }
    if (!data || data->scenes_count != 1 || data->meshes_count != 0) {
        fprintf(stderr, "FAIL: unexpected parsed shape\n");
        if (data) cgltf_free(data);
        return 1;
    }
    cgltf_free(data);
    printf("vendor cgltf impl test: ok\n");
    return 0;
}
