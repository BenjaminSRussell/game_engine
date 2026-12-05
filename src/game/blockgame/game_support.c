// Runtime support for the BlockGame application.
//
// Provides the few symbols the game references that have no real
// implementation in the buildable engine tree:
//  * singletons assigned by monolithic_main.c,
//  * small math / chunk / weather helpers,
//  * "null" backends for audio, the GPU renderer, underwater filter and
//    particle renderer. These are intentionally inert: the headless launch
//    (--headless) never opens an audio device or GPU, and windowed builds use
//    the real platform backends through the platform layer instead.
#include <audio/audio_system.h>
#include <audio/underwater_filter.h>
#include <chunk/chunk.h>
#include <combat/combat.h>
#include <effects/vfx/particle_system.h>
#include <math/mat4.h>
#include <npc/npc_abilities.h>
#include <physics/advanced_physics.h>
#include <player/player_vehicle.h>
#include <rendering/particle_renderer.h>
#include <rendering/renderer.h>
#include <string.h>
#include <weather/weather.h>

// ---- singletons -----------------------------------------------------------
ChunkManager *g_chunk_manager = NULL;
struct PlayerSystem *g_player_system = NULL;

// ---- chunk access ---------------------------------------------------------
BlockID chunk_manager_get_block(ChunkManager *manager, i32 x, i32 y, i32 z) {
  if (!manager) return BLOCK_AIR;
  Chunk *chunk = chunk_manager_get(manager, world_to_chunk_pos(x, y, z));
  if (!chunk) return BLOCK_AIR;
  return chunk_get_block(chunk, x & (CHUNK_SIZE - 1), y & (CHUNK_SIZE - 1),
                         z & (CHUNK_SIZE - 1));
}

// ---- time of day ----------------------------------------------------------
extern WeatherSystem *g_weather_system;
f32 survival_get_time_of_day(void) {
  return g_weather_system ? g_weather_system->time_of_day : 0.0f;
}

// ---- math -----------------------------------------------------------------
Vec3 mat4_transform_vec3(Mat4 m, Vec3 v) { return mat4_mul_vec3(m, v, 0.0f); }
Vec3 mat4_transform_point(Mat4 m, Vec3 v) { return mat4_mul_vec3(m, v, 1.0f); }

// ---- audio (null backend) -------------------------------------------------
void audio_system_init(AudioSystem *sys, u32 max_channels) {
  (void)max_channels;
  if (sys) memset(sys, 0, sizeof(*sys));
}
void audio_system_free(AudioSystem *sys) { (void)sys; }
void audio_system_update(AudioSystem *sys, f32 dt) { (void)sys; (void)dt; }
void audio_update_listener(AudioSystem *sys, vec3 position, vec3 forward,
                           vec3 up, vec3 velocity) {
  (void)sys; (void)position; (void)forward; (void)up; (void)velocity;
}
u32 audio_play_sound(AudioSystem *sys, SoundType sound, vec3 position,
                     f32 volume, SoundCategory category) {
  (void)sys; (void)sound; (void)position; (void)volume; (void)category;
  return 0;
}
u32 audio_play_sound_2d(AudioSystem *sys, SoundType sound, f32 volume,
                        SoundCategory category) {
  (void)sys; (void)sound; (void)volume; (void)category;
  return 0;
}
void audio_load_all_sounds(AudioSystem *sys) { (void)sys; }
void audio_update_weather_sounds(AudioSystem *sys, WeatherSystem *weather,
                                 f32 dt) {
  (void)sys; (void)weather; (void)dt;
}
void audio_update_reverb_zones(AudioSystem *sys, PhysicsWorld *physics) {
  (void)sys; (void)physics;
}
static bool s_underwater_enabled = false;
void underwater_filter_set_enabled(bool enabled) { s_underwater_enabled = enabled; }
void underwater_filter_update_depth(f32 depth) { (void)depth; }

// ---- renderer -------------------------------------------------------------
// No GPU backend is linked in this configuration; callers handle NULL.
IRenderer *renderer_create_with_backend(RendererType type, GPUBackend backend,
                                        void *platform_window) {
  (void)type; (void)backend; (void)platform_window;
  return NULL;
}

// ---- particles ------------------------------------------------------------
void particle_emit_burst(ParticleSystem *system, ParticleType type,
                         Vec3 position, Vec3 velocity_base,
                         f32 velocity_spread, u32 count, f32 lifetime) {
  for (u32 i = 0; i < count; i++) {
    Vec3 v = velocity_base;
    f32 t = count > 1 ? ((f32)i / (f32)(count - 1)) - 0.5f : 0.0f;
    v.x += t * velocity_spread;
    v.z -= t * velocity_spread;
    particle_emit(system, type, position, v, lifetime);
  }
}
void particle_renderer_free(ParticleRenderer *renderer) {
  if (renderer) renderer->initialized = false;
}

// ---- combat / npc / vehicle hooks ----------------------------------------
bool combat_ranged_attack(CombatSystem *system, struct World *ecs,
                          EntityID attacker, Vec3 direction, f32 range) {
  (void)system; (void)ecs; (void)attacker; (void)direction; (void)range;
  return false;
}
void combat_system_bind_world(CombatSystem *system, struct World *ecs) {
  (void)system; (void)ecs;
}
void npc_check_special_abilities(struct NPCSystem *system, EntityID entity,
                                 NPCComponent *npc,
                                 TransformComponent *transform, f32 dt) {
  (void)system; (void)entity; (void)npc; (void)transform; (void)dt;
}
void player_vehicle_init(VehicleState *vehicle) {
  if (vehicle) memset(vehicle, 0, sizeof(*vehicle));
}
void player_update_vehicle_control(PlayerSystem *system, f32 dt) {
  (void)system; (void)dt;
}
void player_vehicle_apply_input(PlayerSystem *system, Vec3 move_input,
                                bool jump, bool brake) {
  (void)system; (void)move_input; (void)jump; (void)brake;
}

// ---- virtual file system (direct-to-disk) ---------------------------------
// The mount-table VFS implementation (src/core/resource/vfs.c) targets an
// older VFS layout and no longer compiles. The game only needs lifecycle,
// existence checks and the per-frame pump, so serve paths straight from disk.
#include <core/resource/vfs/vfs.h>
#include <sys/stat.h>

void vfs_init(VFS *vfs) {
  if (vfs) memset(vfs, 0, sizeof(*vfs));
}
bool vfs_exists(VFS *vfs, const char *path) {
  (void)vfs;
  struct stat st;
  return path && stat(path, &st) == 0;
}
void vfs_update(VFS *vfs) { (void)vfs; }
