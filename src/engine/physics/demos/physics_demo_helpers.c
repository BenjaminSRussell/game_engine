// Helpers the demos use to spawn bodies and poll keys. Kept apart from the
// framework so the framework can be compiled without the physics engine.
#include "physics_demo_framework.h"

extern PhysicsWorld* g_physics_demo_world;


RigidBody* physics_demo_create_box(Vec3 position, Vec3 size, float mass) {
    return physics_create_box(g_physics_demo_world, position, size, mass, NULL);
}

RigidBody* physics_demo_create_sphere(Vec3 position, float radius, float mass) {
    if (!g_physics_demo_world) return NULL;
    RigidBody* body = rigid_body_create(BODY_TYPE_DYNAMIC, position);
    if (!body) return NULL;
    rigid_body_set_mass(body, mass);
    Collider* collider = collider_create_sphere(radius);
    if (!collider) {
        rigid_body_destroy(body);
        return NULL;
    }
    rigid_body_attach_collider(body, collider);
    physics_world_add_body(g_physics_demo_world, body);
    return body;
}

void physics_demo_create_plane(Vec3 normal, float offset) {
    (void)normal; // demos only use an upward-facing ground plane
    if (!g_physics_demo_world) return;
    RigidBody* body = rigid_body_create(BODY_TYPE_STATIC, (Vec3){0.0f, offset - 0.5f, 0.0f});
    if (!body) return;
    Collider* collider = collider_create_box((Vec3){500.0f, 0.5f, 500.0f});
    if (!collider) {
        rigid_body_destroy(body);
        return;
    }
    rigid_body_attach_collider(body, collider);
    physics_world_add_body(g_physics_demo_world, body);
}

// The demos poll keys through these; no keyboard backend is wired to the
// framework yet, so they report "not pressed".
bool key_pressed(int key) { (void)key; return false; }
bool key_down(int key) { (void)key; return false; }

