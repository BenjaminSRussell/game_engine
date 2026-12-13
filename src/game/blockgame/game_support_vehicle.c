// Inert vehicle hooks: vehicles are not part of the launch build
// (player_vehicle.c is excluded); the player system only needs these to link.
#include <ecs/ecs.h>
#include <game_common.h>
#include <math/vec3.h>
#include <physics/physics.h>
#include <player/player.h>
#include <player/player_vehicle.h>
#include <string.h>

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

