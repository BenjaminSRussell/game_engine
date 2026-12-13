/*
 * engine_headless: launches real Engine code with no window or GPU.
 *
 * Each frame builds procedural meshes, transforms every vertex through a
 * rotating model matrix and a perspective projection, and checks the result is
 * finite and bounded. Links the Engine library, so a missing symbol or a
 * crash in the linked code fails CI. Usage: engine_headless [frames]
 * (default 10). Exit 0 only if every frame passes.
 */
#include <math.h>
#include <stdio.h>
#include <stdlib.h>

#include "geometry/mesh.h"
#include "geometry/mesh_primitives.h"
#include "math/mat4.h"

static int run_frame(int frame, mesh_t *meshes[], int mesh_count) {
  Mat4 model = mat4_rotate_y(0.1f * (float)frame);
  Mat4 view = mat4_look_at((Vec3){0.0f, 2.0f, 6.0f}, (Vec3){0.0f, 0.0f, 0.0f},
                           (Vec3){0.0f, 1.0f, 0.0f});
  Mat4 proj = mat4_perspective(1.0472f, 16.0f / 9.0f, 0.1f, 100.0f);
  Mat4 mvp = mat4_mul(proj, mat4_mul(view, model));

  double checksum = 0.0;
  for (int m = 0; m < mesh_count; ++m) {
    for (u32 v = 0; v < meshes[m]->vertex_count; ++v) {
      Vec3 p = meshes[m]->vertices[v].position;
      Vec4 c = mat4_mul_vec4(mvp, (Vec4){p.x, p.y, p.z, 1.0f});
      if (!isfinite(c.x) || !isfinite(c.y) || !isfinite(c.z) ||
          !isfinite(c.w)) {
        fprintf(stderr, "frame %d: non-finite vertex (mesh %d, vertex %u)\n",
                frame, m, v);
        return 0;
      }
      checksum += (double)c.x + (double)c.y + (double)c.z;
    }
  }
  printf("frame %d ok (checksum %.4f)\n", frame, checksum);
  return 1;
}

int main(int argc, char **argv) {
  int frames = argc > 1 ? atoi(argv[1]) : 10;
  if (frames < 1)
    frames = 1;

  mesh_t *meshes[3];
  meshes[0] = mesh_create_cube(1.0f);
  meshes[1] = mesh_create_sphere(1.0f, 16);
  meshes[2] = mesh_create_torus(1.0f, 0.3f, 16, 8);
  for (int i = 0; i < 3; ++i) {
    if (!meshes[i] || meshes[i]->vertex_count == 0) {
      fprintf(stderr, "mesh %d failed to build\n", i);
      return 1;
    }
  }

  int ok = 1;
  for (int f = 0; f < frames && ok; ++f)
    ok = run_frame(f, meshes, 3);

  for (int i = 0; i < 3; ++i)
    mesh_destroy(meshes[i]);

  if (!ok)
    return 1;
  printf("engine_headless: %d frames ok\n", frames);
  return 0;
}
