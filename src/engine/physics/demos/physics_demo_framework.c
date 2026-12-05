// Physics Demo Framework - Common utilities for physics demonstrations
#include "physics_demo_framework.h"
#include "engine/include/core/logger.h"
#include "rendering/renderer.h"
#include "engine/include/math/math_all.h"
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

// Demo registry
static PhysicsDemo* active_demo = NULL;
static PhysicsDemo demos[16];
static int demo_count = 0;
static Vec3 g_draw_color = {1.0f, 1.0f, 1.0f};

extern int physics_world_get_body_count(PhysicsWorld *world);

void physics_demo_render_body(IRenderer* renderer, RigidBody* body) {
    if (!renderer || !body || !renderer->render_debug_box) return;

    Vec3 pos = rigid_body_get_position(body);
    Vec3 scale = {1.0f, 1.0f, 1.0f};
    Quat rotation = {0, 0, 0, 1};
    Vec3 color = {0.2f, 0.6f, 1.0f};
    renderer->render_debug_box(renderer, pos, scale, rotation, color);
}

void physics_demo_render_debug_info(IRenderer* renderer, PhysicsWorld* world) {
    if (!renderer || !world) return;

    int body_count = physics_world_get_body_count(world);
    char debug_text[256];
    snprintf(debug_text, sizeof(debug_text), "Bodies: %d", body_count);

    renderer_set_text_color(renderer, (Vec3){1.0f, 1.0f, 1.0f});
    renderer_draw_text(renderer, debug_text, 10, 300, 12);
}

void renderer_set_text_color(IRenderer* renderer, Vec3 color) {
    (void)renderer;
    g_draw_color = color;
}

void renderer_set_color(IRenderer* renderer, Vec3 color) {
    (void)renderer;
    g_draw_color = color;
}

void renderer_draw_text(IRenderer* renderer, const char* text, int x, int y, int size) {
    if (!renderer || !text || !renderer->render_text) return;
    Vec2 pos = vec2_create((f32)x, (f32)y);
    renderer->render_text(renderer, text, pos, (f32)size, g_draw_color);
}

void renderer_draw_line(IRenderer* renderer, Vec3 start, Vec3 end) {
    if (!renderer || !renderer->render_debug_line) return;
    renderer->render_debug_line(renderer, start, end, g_draw_color);
}

void renderer_draw_sphere(IRenderer* renderer, float radius, Vec3 center) {
    if (!renderer || !renderer->render_debug_sphere) return;
    renderer->render_debug_sphere(renderer, center, radius, g_draw_color);
}

void physics_demo_register(const char* name, 
                          PhysicsDemoInit init_fn,
                          PhysicsDemoUpdate update_fn,
                          PhysicsDemoRender render_fn,
                          PhysicsDemoCleanup cleanup_fn) {
    if (demo_count >= 16) {
        LOG_ERROR("Maximum demo count reached");
        return;
    }
    
    PhysicsDemo* demo = &demos[demo_count++];
    strncpy(demo->name, name, sizeof(demo->name) - 1);
    demo->name[sizeof(demo->name) - 1] = '\0';
    demo->init = init_fn;
    demo->update = update_fn;
    demo->render = render_fn;
    demo->cleanup = cleanup_fn;
}

static PhysicsWorld* g_demo_world = NULL;

RigidBody* physics_demo_create_box(Vec3 position, Vec3 size, float mass) {
    return physics_create_box(g_demo_world, position, size, mass, NULL);
}

RigidBody* physics_demo_create_sphere(Vec3 position, float radius, float mass) {
    if (!g_demo_world) return NULL;
    RigidBody* body = rigid_body_create(BODY_TYPE_DYNAMIC, position);
    if (!body) return NULL;
    rigid_body_set_mass(body, mass);
    Collider* collider = collider_create_sphere(radius);
    if (!collider) {
        rigid_body_destroy(body);
        return NULL;
    }
    rigid_body_attach_collider(body, collider);
    physics_world_add_body(g_demo_world, body);
    return body;
}

void physics_demo_create_plane(Vec3 normal, float offset) {
    (void)normal; // demos only use an upward-facing ground plane
    if (!g_demo_world) return;
    RigidBody* body = rigid_body_create(BODY_TYPE_STATIC, (Vec3){0.0f, offset - 0.5f, 0.0f});
    if (!body) return;
    Collider* collider = collider_create_box((Vec3){500.0f, 0.5f, 500.0f});
    if (!collider) {
        rigid_body_destroy(body);
        return;
    }
    rigid_body_attach_collider(body, collider);
    physics_world_add_body(g_demo_world, body);
}

// The demos poll keys through these; no keyboard backend is wired to the
// framework yet, so they report "not pressed".
bool key_pressed(int key) { (void)key; return false; }
bool key_down(int key) { (void)key; return false; }

bool physics_demo_load(const char* name, PhysicsWorld* world) {
    g_demo_world = world;
    for (int i = 0; i < demo_count; i++) {
        if (strcmp(demos[i].name, name) == 0) {
            active_demo = &demos[i];
            if (active_demo->init) {
                active_demo->init(world);
            }
            return true;
        }
    }
    return false;
}

void physics_demo_update(PhysicsWorld* world, float dt) {
    if (active_demo && active_demo->update) {
        active_demo->update(world, dt);
    }
}

void physics_demo_render(IRenderer* renderer, PhysicsWorld* world) {
    if (active_demo && active_demo->render) {
        active_demo->render(renderer, world);
    }
}

void physics_demo_cleanup(PhysicsWorld* world) {
    if (active_demo && active_demo->cleanup) {
        active_demo->cleanup(world);
    }
    active_demo = NULL;
}

PhysicsDemo* physics_demo_get_active() {
    return active_demo;
}

int physics_demo_get_count() {
    return demo_count;
}

PhysicsDemo* physics_demo_get_all() {
    return demos;
}

bool physics_demo_framework_init(void) {
    return true;
}

void physics_demo_framework_run(void) {
}

void physics_demo_framework_cleanup(void) {
    physics_demo_cleanup(NULL);
}