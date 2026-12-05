// src/engine/rendering/animation/gpu_skinning_backend.h
//
// Purpose: GPU-backend seam for the compute-shader skinning system.
//
// gpu_skinning.c does not talk to Vulkan/Metal directly. The renderer installs
// a GPUSkinningBackend (function table) with gpu_skinning_set_backend() before
// gpu_skinning_initialize(); tests install a fake. Handles are plain u32 (0 is
// invalid), so this header has no dependency on the renderer's buffer/texture
// headers, which use different handle types.
//
// With no backend installed, gpu_skinning_initialize() fails cleanly (returns
// false) instead of crashing.

#ifndef GPU_SKINNING_BACKEND_H
#define GPU_SKINNING_BACKEND_H

#include "core/math/types.h"

#ifdef __cplusplus
extern "C" {
#endif

typedef u32 GPUSkinBuffer; // 0 = invalid

enum {
  GPUSKIN_BUFFER_VERTEX = BIT(0),
  GPUSKIN_BUFFER_INDEX = BIT(1),
  GPUSKIN_BUFFER_UNIFORM = BIT(2),
  GPUSKIN_BUFFER_STORAGE = BIT(3),
  GPUSKIN_BUFFER_DYNAMIC = BIT(4),
};

enum {
  GPUSKIN_MEMORY_DEVICE_LOCAL = 0,
  GPUSKIN_MEMORY_HOST_VISIBLE = 1,
};

typedef struct GPUSkinBufferDesc {
  usize size;
  u32 usage;
  u32 memory_type;
} GPUSkinBufferDesc;

enum {
  GPUSKIN_TEXTURE_RGBA32F = 1,
};

enum {
  GPUSKIN_TEXTURE_SAMPLED = BIT(0),
  GPUSKIN_TEXTURE_STORAGE = BIT(1),
};

typedef struct GPUSkinTextureDesc {
  u32 width;
  u32 height;
  u32 format;
  u32 usage;
} GPUSkinTextureDesc;

typedef struct GPUSkinningBackend {
  u32 (*shader_load_compute)(const char *path);
  void (*shader_destroy)(u32 shader);
  void (*shader_bind_compute)(u32 shader);
  void (*shader_set_uniform_compute)(u32 shader, const char *name,
                                     const void *data, usize size);
  void (*shader_dispatch_compute)(u32 shader, u32 groups_x, u32 groups_y,
                                  u32 groups_z);
  void (*shader_memory_barrier_compute)(void);

  GPUSkinBuffer (*buffer_create)(const GPUSkinBufferDesc *desc);
  void (*buffer_destroy)(GPUSkinBuffer buffer);
  void (*buffer_upload_data)(GPUSkinBuffer buffer, const void *data,
                             usize size);
  void (*buffer_bind_compute)(GPUSkinBuffer buffer, u32 binding);
  void (*buffer_bind_image_compute)(GPUSkinBuffer buffer, u32 binding);

  TextureID (*texture_create)(const GPUSkinTextureDesc *desc);
  void (*texture_destroy)(TextureID texture);
  void (*texture_bind_compute)(TextureID texture, u32 binding);
} GPUSkinningBackend;

// The table must outlive its use; pass NULL to uninstall.
void gpu_skinning_set_backend(const GPUSkinningBackend *backend);

#ifdef __cplusplus
}
#endif

#endif // GPU_SKINNING_BACKEND_H
