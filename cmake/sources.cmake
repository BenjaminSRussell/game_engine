# cmake/sources.cmake
# Auto-generated source file lists for BlockGame engine and game

# ===========================================
# ENGINE SOURCES
# ===========================================
file(GLOB_RECURSE ENGINE_SOURCES
    # Block subdirectory - DISABLED lighting due to missing constants
    "src/game/blockgame/block/block.c"
    "src/game/blockgame/block/block_states.c"
    "src/game/blockgame/block/falling_blocks.c"
    # "src/game/blockgame/block/lighting.c"
    "src/game/blockgame/block/interaction.c"
    
    # AI subdirectory - using modern implementations
    # "src/engine/ai/legacy/npc.c"  # Disabled: legacy directory doesn't exist, modern npc.c in src/engine/ai/ is used instead
    # "src/engine/ai/*.c"  # Disabled: too many errors in npc.c, npc_ai.c, and visual_cortex.c
    
    # AI pathfinding - advanced caching system (Disabled)
    # "src/engine/ai/pathfinding/pathfinding_complete.c"
    # "src/engine/ai/pathfinding/pathfinding_optimizer.c"
    # "src/engine/ai/pathfinding/pathfinding_cache_advanced.c"
    
    # Animation subdirectory - excluding broken implementations
    # "src/engine/animation/*.c"  # Disabled: struct Pose definition mismatch in blend_tree_impl.c
    
    # GPU skinning for animation
    "src/engine/rendering/animation/gpu_skinning.c"
    
    # Assets subdirectory (importers, loaders) - excluding Linux-specific inotify code
    # "src/engine/assets/*.c"  # Disabled: inotify.h not available on macOS
    # Re-enable specific asset files that work
    "src/engine/assets/asset_loader.c"
    
    # Audio subdirectory - including legacy implementations
    "src/engine/audio/audio_core.c"
    # Audio subdirectory - disabled due to struct definition mismatches
    # "src/engine/audio/*.c"
    # "src/engine/audio/audio_system.c"
    # "src/engine/audio/audio_reverb.c"
    # "src/engine/audio/underwater_filter.c"
    # "src/engine/audio/audio_loader.c"
    # "src/engine/audio/audio_core.c"
    
    # Core systems
    "src/engine/core/misc_stubs.c"
    # Legacy core systems
    "src/engine/core/legacy/memory_allocator.c"
    "src/engine/core/legacy/logger.c"
    # "src/engine/core/legacy/hot_reload.c"  # Removed: empty // Disabled stub. Real impl is src/engine/core/hot_reload.c
    # New unified systems
    "src/engine/core/memory/unified_allocator.c"
    # Vulkan GPU memory manager. Compiled on non-Apple; Apple exclusion is below.
    "src/engine/core/memory/gpu_memory.c"
    "src/engine/core/logging/unified_logger.c"
    # Core systems
    "src/engine/core/window.c"
    "src/engine/core/clock.c"  # the rest of utils.c is in rust/engine_core_utils
    "src/engine/core/string_format.c"  # the rest of string_utils.c is in rust/engine_core_string
    "src/engine/core/thread_pool.c"
    # Additional core systems needed for linking
    "src/engine/core/profiler.c"
    "src/engine/core/profiling/gpu_profiler.c"
    "src/engine/core/hot_reload.c"
    "src/engine/core/data_structures/hashmap.c"

    # Core Initialization Subsystem (New Modular Architecture)
    "src/engine/core/initialization/private/init_sequence.c"
    "src/engine/core/initialization/private/subsystem_manager.c"
    "src/engine/core/initialization/private/error_recovery.c"
    "src/engine/core/initialization/platform/desktop/desktop_init.c"
    "src/engine/core/initialization/platform/desktop/window_system.c"
    
    # Engine core systems and globals
    "src/engine/core/engine.c"
    "src/engine/core/config.c"
    # "src/engine/core/game_stubs.c"  # Disabled due to duplicate symbols
    
    # Math impl: mat4_core.c, mat4_transform.c, mat4_projection.c,
    # quat_core.c and vec3_geometry.c moved to Rust (rust/engine_math). Engine
    # links engine_rs (cmake/rust.cmake); the C files stay as the parity
    # reference for tests/parity/math_parity_test.c.
    "src/engine/math/math_common.c"

    # Exclude math stubs since we have real implementations
    # "src/engine/math/mat4_stubs.c"
    
    # Rendering 
    "src/engine/rendering/core/mesh.c"
    "src/engine/rendering/texture/texture.c"
    "src/engine/rendering/voxel_renderer.c"
    "src/engine/rendering/renderer_factory.c"
    "src/engine/rendering/camera.c"
    "src/engine/rendering/particles/particle_renderer.c"
    "src/engine/rendering/core/texture_atlas.c"
    # Add camera implementation file
    "src/engine/rendering/camera_impl.c"
    
    # Backend subdirectory - Handled separately below to avoid Vulkan inclusion
    # "src/engine/backend/*.c"

    # Platform subdirectory - DISABLED swift_bridge due to function call issues
    # "src/engine/platform/swift_bridge.c"
    
    # Input system - compiled via the "src/engine/platform/input/*.c" glob below
    # "src/engine/input/input_system.c"  # Removed: dead duplicate, real file is in src/engine/platform/input/
    # "src/engine/input/input_profiles.c"  # Removed: file does not exist anywhere
    
    # Engine subsystems
    "src/engine/engine.c"
    "src/engine/core/resource/asset_manager.c"
    
    # Renderer and scene systems
    "src/engine/rendering/core/renderer.c"
    "src/engine/scene/scene_manager.c"
    "src/engine/rendering/post_process/post_process.c"

    # Post-processing pipeline with compute shaders
    "src/engine/rendering/post_processing/post_processing_pipeline.c"
    "src/engine/rendering/post_processing/taa.c"
    "src/engine/rendering/post_processing/bloom.c"
    "src/engine/rendering/post_processing/taa_compute.c"
    "src/engine/rendering/post_processing/bloom_compute.c"
    "src/engine/rendering/post_processing/ssao_compute.c"
    "src/engine/rendering/post_processing/ssr_compute.c"
    "src/engine/rendering/post_processing/ssao_horizon.c"
    "src/engine/rendering/post_processing/ssr.c"
    "src/engine/rendering/post_processing/tonemapping.c"
    "src/engine/rendering/post_processing/post_processing_test.c"

    # Physics SIMD Optimization
    "src/engine/physics/solver/physics_simd_integration.c"

    # Pathfinding Optimization
    # "src/engine/ai/pathfinding/pathfinding_optimizer.c"

    # Threading and synchronization
    "src/engine/core/threading/mutex.c"
    "src/engine/core/threading/job.c"
    
    # Platform and time systems
    # "src/engine/platform/time_system.c"  # now rust/engine_platform_time_system
    "src/engine/platform/window/window.c"
    
    # VFS and core systems
    "src/engine/core/resource/vfs.c"
    "src/engine/core/resource/vfs_async.c"
    
    # Character subdirectory - disabled due to build errors
    # "src/engine/character/*.c"
    
    # Cinematic subdirectory
    "src/engine/cinematic/*.c"
    "src/engine/cinematics/*.c"
    
    # ECS subdirectory
    "src/engine/ecs/*.c"
    
    # Editor subdirectory
    "src/engine/editor/*.c"
    
    # Effects subdirectory - CONSOLIDATED: Only essential particle implementations
    # "src/engine/effects/particles/particle_emitter.c"
    
    # SVG Particles - Minimum viable implementation with physics and rendering
    "src/engine/effects/svg_particles/svg_particle_system.c"
    "src/engine/effects/svg_particles/svg_particle_renderer.c"
    "src/engine/effects/svg_particles/svg_particles_example.c"
    "src/engine/effects/particles/particle_simulation.m"
    "src/engine/effects/destruction/fracture_system.c"
    
    # Environment subdirectory
    "src/engine/environment/*.c"
    
    # World generation
    "src/engine/world/generator.c"
    "src/engine/world/world.c"
    
    # Particles - CONSOLIDATED: Primary GPU particle system and renderers
    "src/engine/core/services/particle_system.c"
    "src/engine/core/services/voxel_renderer.m"
    # GPU Particle system - Metal version for macOS
    # "src/engine/effects/gpu_particles/gpu_particle_system.m"
    "src/engine/effects/gpu_particles/spawn_compute.c"
    "src/engine/effects/gpu_particles/update_compute.c"
    "src/engine/rendering/particles/particle_system.c"
    "src/game/blockgame/weather/weather_particles.c"
    
    # Advanced Rendering - Lumen GI and Ray Tracing (Unreal Engine quality)
    "src/engine/rendering/lighting/lumen_gi.m"
    "src/engine/rendering/advanced/ray_tracing.c"
    "src/engine/rendering/ray_tracing/ray_tracing_system.c"
    
    # Nanite-like Geometry System (Unreal Engine quality)
    "src/engine/geometry/nanite/nanite_cluster.c"
    "src/engine/geometry/nanite/nanite_render.m"
    "src/engine/geometry/nanite/nanite_render_cpu.c"
    "src/engine/geometry/nanite/cluster_builder.m"
    
    # Virtual Texturing and Temporal Upscaling (Unreal Engine quality)
    "src/engine/rendering/texturing/virtual_texture.c"
    "src/engine/rendering/terrain/runtime_virtual_texture.c"
    "src/engine/rendering/occlusion/hzb/hzb_temporal.c"
    "src/engine/rendering/raytracing/denoising/temporal_accumulation.c"
    
    # Hybrid Rendering Pipeline (Deferred + Forward + Ray Tracing)
    "src/engine/rendering/hybrid_renderer.c"
    "src/engine/rendering/deferred/deferred_lighting.c"
    "src/engine/rendering/visibility/deferred_texturing.c"
    
    # Missing stubs for game systems (create minimal implementations)
    "src/engine/npc/npc_system.c"
    "src/engine/npc/npc_jobs.c" 
    "src/engine/npc/npc_visuals.c"
    # "src/engine/housing/housing_system.c"
    # "src/engine/dialogue/dialogue_manager.c"
    
    # Player vehicle and magic systems (create minimal implementations)
    # "src/engine/player/player_vehicle.c"
    # "src/engine/player/player_magic.c"
    # "src/engine/player/player_spells.c"
    
    # Geometry subdirectory - TEMPORARILY DISABLED mesh_gpu due to missing header
    # "src/engine/geometry/*.c"
    # Core geometry primitives (needed for mesh creation functions)
    "src/engine/geometry/mesh_primitives.c"
    "src/engine/geometry/mesh.c"
    "src/engine/geometry/cluster/cluster_hierarchy.c"
    "src/engine/geometry/cluster/cluster_lod.c"
    "src/engine/geometry/cluster/visibility_buffer.c"
    "src/engine/geometry/culling/frustum/frustum_debug.c"
    "src/engine/geometry/culling/frustum/frustum_planes.c"
    "src/engine/geometry/culling/frustum/simd_frustum_cull.c"
    "src/engine/geometry/culling/gpu_culling/cull_output_buffer.c"
    "src/engine/geometry/culling/gpu_culling/cull_statistics.c"
    "src/engine/geometry/culling/gpu_culling/draw_indirect_gen.c"
    "src/engine/geometry/culling/gpu_culling/gpu_cull_compute.c"
    "src/engine/geometry/culling/gpu_culling/meshlet_cull_gpu.c"
    "src/engine/geometry/culling/gpu_culling/two_phase_occlusion.c"
    "src/engine/geometry/culling/occlusion/hzb_builder.c"
    "src/engine/geometry/culling/occlusion/occlusion_feedback.c"
    "src/engine/geometry/culling/occlusion/occlusion_queries.c"
    "src/engine/geometry/culling/occlusion/software_rasterizer.c"
    "src/engine/geometry/culling/occlusion/temporal_occlusion.c"
    "src/engine/geometry/instancing/debug_visualization.c"
    "src/engine/geometry/instancing/gpu_culling.c"
    "src/engine/geometry/instancing/gpu_instance_data.c"
    "src/engine/geometry/instancing/indirect_instancing.c"
    "src/engine/geometry/instancing/instance_batching.c"
    "src/engine/geometry/instancing/instance_buffer.c"
    "src/engine/geometry/instancing/instance_buffer_stubs.c"
    "src/engine/geometry/instancing/instance_culler.c"
    "src/engine/geometry/instancing/instance_data.c"
    "src/engine/geometry/instancing/instance_lod.c"
    "src/engine/geometry/instancing/instancing.c"
    "src/engine/geometry/instancing/performance_profiling.c"
    "src/engine/geometry/lod/continuous_lod.c"
    "src/engine/geometry/lod/distance_lod.c"
    "src/engine/geometry/lod/lod_bias.c"
    "src/engine/geometry/lod/lod_crossfade.c"
    "src/engine/geometry/lod/lod_distance.c"
    "src/engine/geometry/lod/lod_dithering.c"
    "src/engine/geometry/lod/lod_error_metric.c"
    "src/engine/geometry/lod/lod_forcing.c"
    "src/engine/geometry/lod/lod_generator.c"
    "src/engine/geometry/lod/lod_gpu_selection.c"
    "src/engine/geometry/lod/lod_hysteresis.c"
    "src/engine/geometry/lod/lod_memory.c"
    "src/engine/geometry/lod/lod_screen_size.c"
    "src/engine/geometry/lod/lod_selector.c"
    "src/engine/geometry/lod/lod_streaming.c"
    "src/engine/geometry/lod/lod_streaming_priority.c"
    "src/engine/geometry/lod/lod_system.c"
    "src/engine/geometry/lod/screen_size_lod.c"
    
    # Lighting subdirectory
    "src/engine/lighting/*.c"
    
    # Materials subdirectory - RE-ENABLED customization system
    "src/engine/materials/*.c"
    # "src/engine/materials/customization_loader.c"  # Disabled due to missing includes
    "src/engine/materials/standard_material.c"
    "src/engine/materials/texture_manager.c"
    "src/engine/materials/shader_manager.c"
    "src/engine/materials/material_library.c"
    "src/engine/materials/special_materials/hair_material.c"
    "src/engine/materials/special_materials/skin_material.c"
    "src/engine/materials/special_materials/water_material.c"
    "src/engine/materials/templates/ai/ai_advanced_impl.c"
    "src/engine/materials/templates/ai/ai_impl.c"
    "src/engine/materials/templates/ai/ai_utils_impl.c"
    "src/engine/materials/templates/ai/behavior_tree_impl.c"
    "src/engine/materials/templates/animation/animation_impl.c"
    "src/engine/materials/templates/animation/animation_state_machine_impl.c"
    "src/engine/materials/templates/asset_templates_batch.c"
    "src/engine/materials/templates/characters/body_morph_blending.c"
    "src/engine/materials/templates/characters/character_templates.c"
    
    # Math subdirectory - DISABLED due to old type names (headers provide inline implementations)
    # "src/engine/math/*.c"
    
    # Network subdirectory
    "src/engine/network/*.c"
    "src/engine/networking/*.c"
    # Network files moved to Rust are filtered out below (GLOB_RECURSE).
    
    # Physics subdirectory - including experimental and legacy systems
    "src/engine/physics/*.c"
    "src/engine/physics/legacy/physics_integration.c"
    "src/engine/physics/experimental/*.c"

# Network/Networking subsystems - Disabled due to header include issues
# Networking system - RE-ENABLED for multiplayer functionality
# list(FILTER ENGINE_SOURCES EXCLUDE REGEX ".*/network/.*\\.c$")
# list(FILTER ENGINE_SOURCES EXCLUDE REGEX ".*/network_.*\\.c$")
    
    # Physics subdirectory - CONSOLIDATED: Only essential files
    "src/engine/physics/block_physics.c"
    "src/engine/physics/collision/collision_gjk_epa.c"
    "src/engine/physics/collision/gjk_solver.c"
    "src/engine/physics/collision/epa_solver.c"
    "src/engine/physics/broadphase/aabb_tree.c"
    "src/engine/physics/narrowphase/contact_manifold.c"
    "src/engine/physics/integration/physics_integration.c"
    "src/engine/physics/physics_world_stubs.c"
    "src/engine/physics/particle_physics/particle_forces.c"
    "src/engine/physics/queries/physics_queries.c"
    "src/engine/physics/vehicle_physics.c"
    "src/engine/physics/simulation_impl.c"
    "src/engine/physics/simulation_loop.c"
    "src/engine/physics/demos/physics_demo_framework.c"
    "src/engine/physics/demos/demo_stack_collapse.c"
    "src/engine/physics/simd/physics_simd.c"
    
    # Platform subdirectory - DISABLED due to swift_bridge issues (except input system)
    "src/engine/platform/input/*.c"
    # "src/engine/platform/memory/memory_manager.c"  # Removed: file does not exist anywhere
    # "src/engine/platform/*.c"
    
    # Post-processing subdirectory
    "src/engine/postprocess/*.c"
    
    # Rendering subdirectory - DISABLED ai_ml due to missing functions
    # "src/engine/rendering/*.c"
    "src/engine/rendering/advanced/ambient_occlusion.c"
    "src/engine/rendering/advanced/extended_rendering_complete.c"
    "src/engine/rendering/advanced/global_illumination.c"
    "src/engine/rendering/advanced/hdr_tonemap.c"
    "src/engine/rendering/advanced/material_reflection.c"
    "src/engine/rendering/advanced/normal_mapping.c"
    "src/engine/rendering/advanced/ray_tracing.c"
    "src/engine/rendering/advanced/rendering_complete.c"
    "src/engine/rendering/advanced/rendering_final_batch.c"
    
    # Scene subdirectory
    "src/engine/scene/*.c"
    
    # Scripting subdirectory
    "src/engine/scripting/*.c"
    
    # Shading subdirectory
    "src/engine/shading/*.c"
    
    # Testing subdirectory
    "src/engine/testing/*.c"
    
    # Tools subdirectory
    "src/engine/tools/*.c"

    # UI subdirectory
    "src/engine/ui/*.c"

    # UI Batch Rendering System - Geometry batching, text, effects, GPU integration
    "src/engine/editor/ui/canvas/ui_batch.c"
    "src/engine/editor/ui/canvas/ui_batch_gpu.c"
    "src/engine/editor/ui/canvas/ui_batch_text.c"
    "src/engine/editor/ui/canvas/ui_batch_effects.c"
    "src/engine/editor/ui/canvas/ui_batch_optimize.c"
    "src/engine/editor/ui/canvas/ui_batch_renderer.c"

    # Advanced Text Rendering System - COMPLETE IMPLEMENTATION (2026-01-12)
    "src/engine/rendering/text_rendering_advanced.c"
    
    # Text processing and UI text systems
    "src/engine/ui/text/*.c"

    # Gameplay and Combat systems - CRITICAL PATH IMPLEMENTATIONS (2026-01-12)
    "src/engine/gameplay/inventory/item_db.c"
    "src/engine/gameplay/combat/damage_system.c"
    "src/engine/gameplay/combat/status_effects.c"
    "src/engine/gameplay/combat/hitbox.c"
    "src/engine/gameplay/combat/projectile.c"
    "src/engine/gameplay/combat/player_combat.c"
    "src/engine/gameplay/food_system.c"
    "src/engine/gameplay/food_ui.c"
    "src/engine/gameplay/crafting_system.c"

    # Vendor subdirectory
    "src/engine/vendor/*.c"
)

# Add Backend sources explicitly to exclude Vulkan/OpenGL
# We do this here instead of in the GLOB_RECURSE above to have fine-grained control
file(GLOB BACKEND_ROOT_SOURCES "src/engine/backend/*.c")
# file(GLOB_RECURSE BACKEND_METAL_SOURCES "src/engine/backend/metal/*.c")
# list(APPEND ENGINE_SOURCES ${BACKEND_ROOT_SOURCES} ${BACKEND_METAL_SOURCES})

# Metal sources are now handled by CMakeLists.txt with proper ARC flags
list(APPEND ENGINE_SOURCES ${BACKEND_ROOT_SOURCES})

# Objective-C / Metal sources - Metal backend is now handled by CMakeLists.txt with proper ARC flags
if(APPLE)
    message(STATUS "Metal Objective-C files ENABLED for compilation with -fobjc-arc")
endif()

# Exclude test files, main.c (added separately), and SIMD platform-specific (added via CMakeLists.txt)
list(FILTER ENGINE_SOURCES EXCLUDE REGEX ".*test.*\\.c$")
list(FILTER ENGINE_SOURCES EXCLUDE REGEX ".*/main\\.c$")
list(FILTER ENGINE_SOURCES EXCLUDE REGEX ".*\\.disabled$")
list(FILTER ENGINE_SOURCES EXCLUDE REGEX ".*/old/.*")

# Objective-C (.m) sources only build with the Apple toolchain (cc1obj). The
# explicit .m entries above are kept for macOS and dropped everywhere else.
if(NOT APPLE)
    list(FILTER ENGINE_SOURCES EXCLUDE REGEX ".*\\.m$")
endif()

# Temporarily exclude problematic subsystem files that have incomplete header scaffolding
# Animation subsystem is completely excluded in GLOB_RECURSE above (via commenting out)

# Audio core and dsp - RE-ENABLED for testing
# list(FILTER ENGINE_SOURCES EXCLUDE REGEX ".*/audio/core/.*\\.c$")
# list(FILTER ENGINE_SOURCES EXCLUDE REGEX ".*/audio/dsp/.*\\.c$")

# Vulkan backend - opt-in (does not compile yet)
if(NOT APPLE AND ENABLE_VULKAN)
    # On Linux/Windows, include Vulkan backend
    file(GLOB_RECURSE BACKEND_VULKAN_SOURCES "src/engine/backend/vulkan/*.c")
    list(APPEND ENGINE_SOURCES ${BACKEND_VULKAN_SOURCES})
    message(STATUS "Vulkan backend enabled for non-Apple platform")
else()
    # On macOS, exclude Vulkan (use Metal instead)
    list(FILTER ENGINE_SOURCES EXCLUDE REGEX ".*/backend/vulkan/.*\\.c$")
    message(STATUS "Vulkan backend disabled on macOS, using Metal backend")
endif()

# Sources that do not compile yet (stale APIs, missing headers). Excluded off
# Apple so the Linux build can go green; fix and remove entries one by one.
if(NOT APPLE)
    foreach(_broken
        rendering/animation/gpu_skinning
        rendering/post_processing/ssao_compute
        rendering/post_processing/bloom_compute
        rendering/post_processing/ssr_compute
        rendering/post_processing/taa_compute
        rendering/post_processing/taa
        rendering/post_processing/ssr
        rendering/post_processing/ssao_horizon
        rendering/post_processing/tonemapping
        rendering/core/renderer
        scene/world_building/weather/weather_serialization
        scene/world_building/weather/weather_rendering
        scene/world_building/ecosystem/ecosystem
        scene/world/terrain_mega/mega_terrain
        scene/world/terrain_mega/mega_terrain_advanced
        scene/world/terrain/mega_terrain_impl
        vendor/stb_image/stb_image_impl
        vendor/cgltf/cgltf_impl
        backend/vulkan_backend
    )
        list(FILTER ENGINE_SOURCES EXCLUDE REGEX ".*/src/engine/${_broken}\.c$")
    endforeach()
endif()


# Metal backend C files - RE-ENABLED with proper ARC compilation
if(APPLE)
    # On macOS, Metal backend RE-ENABLED with proper ARC flags
    file(GLOB_RECURSE BACKEND_METAL_C_SOURCES "src/engine/backend/metal/*.c")
    list(APPEND ENGINE_SOURCES ${BACKEND_METAL_C_SOURCES})
    message(STATUS "Metal backend C files ENABLED on macOS with -fobjc-arc")
else()
    # On Linux/Windows, exclude Metal (Objective-C specific)
    list(FILTER ENGINE_SOURCES EXCLUDE REGEX ".*/backend/metal/.*\\.c$")
    message(STATUS "Metal backend excluded on non-Apple platforms")
endif()

# Editor subsystem - DISABLED (causes many build errors)
list(FILTER ENGINE_SOURCES EXCLUDE REGEX ".*/editor/.*\\.c$")

# UI Batch Rendering System lives under editor/ui/canvas/ but must be compiled.
# The editor/ exclusion above removes these paths, so append them again after
# that filter. The svg_importer / orthographic_camera lines below are further
# excludes, not inclusions — do not copy them as an exception.
list(APPEND ENGINE_SOURCES
    "src/engine/editor/ui/canvas/ui_batch.c"
    "src/engine/editor/ui/canvas/ui_batch_gpu.c"
    "src/engine/editor/ui/canvas/ui_batch_text.c"
    "src/engine/editor/ui/canvas/ui_batch_effects.c"
    "src/engine/editor/ui/canvas/ui_batch_optimize.c"
    "src/engine/editor/ui/canvas/ui_batch_renderer.c"
)

# Network/Networking subsystems - Disabled due to header include issues
# Networking system - RE-ENABLED for multiplayer functionality  
# list(FILTER ENGINE_SOURCES EXCLUDE REGEX ".*/network/.*\\.c$")
# list(FILTER ENGINE_SOURCES EXCLUDE REGEX ".*/networking/.*\\.c$")
# list(FILTER ENGINE_SOURCES EXCLUDE REGEX ".*/include/network/.*\\.h$")

# SVG importer has missing function definitions - disable for now
list(FILTER ENGINE_SOURCES EXCLUDE REGEX ".*/editor/importer/svg_importer\\.c$")

# Orthographic camera has type mismatches - disable for now
list(FILTER ENGINE_SOURCES EXCLUDE REGEX ".*/editor/viewports/camera_system/orthographic_camera\\.c$")

# Skeleton template files have type issues - disable for now
list(FILTER ENGINE_SOURCES EXCLUDE REGEX ".*/materials/templates/characters/skeleton_.*\\.c$")
list(FILTER ENGINE_SOURCES EXCLUDE REGEX ".*/animation/skeleton_system_2\\.c$")

# NPC system has type mismatches - disable for now
list(FILTER ENGINE_SOURCES EXCLUDE REGEX ".*/npc/.*\\.c$")

# Materials system has type issues - disable for now
list(FILTER ENGINE_SOURCES EXCLUDE REGEX ".*/materials/.*\\.c$")

# Exclude all physics files due to type conflicts
list(FILTER ENGINE_SOURCES EXCLUDE REGEX ".*/physics/.*\\.c$")
list(FILTER ENGINE_SOURCES EXCLUDE REGEX ".*/physics/.*\\.h$")
list(FILTER ENGINE_SOURCES EXCLUDE REGEX ".*/physics/vehicle_physics\\.c$")

# Particle system has function signature mismatches - disable
list(FILTER ENGINE_SOURCES EXCLUDE REGEX ".*/rendering/particles/.*\\.c$")

# Voxel renderer has issues - disable for now
list(FILTER ENGINE_SOURCES EXCLUDE REGEX ".*/rendering/voxel_renderer\\.c$")
list(FILTER ENGINE_SOURCES EXCLUDE REGEX ".*/rendering/renderer_factory\\.c$")

# Exclude broken asset_loader (contains syntax errors)
list(FILTER ENGINE_SOURCES EXCLUDE REGEX ".*/asset_loader\\.c$")

# ecs.c moved to Rust (rust/engine_ecs, linked through engine_rs). The C file
# stays as the reference for tests/parity/ecs_parity_test.c.
list(FILTER ENGINE_SOURCES EXCLUDE REGEX ".*/src/engine/ecs/ecs\\.c$")
# mass_system.c moved to Rust (rust/engine_ecs_mass_system). The C file stays as
# the reference for tests/parity/mass_system_parity_test.c.
list(FILTER ENGINE_SOURCES EXCLUDE REGEX ".*/src/engine/ecs/mass_system\\.c$")
# mass_ecb.c moved to Rust too (rust/engine_ecs/src/mass_ecb.rs); the C file
# is the reference for tests/parity/mass_ecb_parity_test.c.
list(FILTER ENGINE_SOURCES EXCLUDE REGEX ".*/src/engine/ecs/mass_ecb\\.c$")

# Network modules moved to Rust (rust/engine_net*, linked through engine_rs).
# The "src/engine/network/*.c" entry above is a GLOB_RECURSE, so each ported
# file is filtered out here; the C files stay as the parity references in
# cmake/rust.cmake. replication/rpc_system.c is an older, smaller copy of the
# RPC registry that defines rpc_register/rpc_dispatch/rpc_send again; it goes
# too, so Engine has one RPC implementation. network_manager.c moved to
# rust/engine_net_manager. multiplayer/network_impl.c is an older raw-socket
# copy of the same network_manager.h API (network_server_start,
# network_update, ...) with its own wire format and no
# network_server_get_clients; nothing calls it except its own test
# (tests/registry/test_network_impl.cmake compiles it directly), and with
# both in Engine a link that pulled both would fail on duplicate symbols. It
# goes too, so Engine has one network manager.
set(_ENGINE_RS_PORTED_NETWORK
    packet rpc_system
    replication/rpc_system
    replication/delta_compression replication/entity_replication
    transport/reliable_channel transport/tcp_socket
    protocol/network_protocol security/encryption security/authentication
    matchmaking/lobby_system replication/net_replication
    content_sharing_system socket transport/udp_socket connection_manager
    state_sync network_replication server_performance_tracker
    prediction/net_prediction_impl
    network_manager multiplayer/network_impl)
foreach(_ported IN LISTS _ENGINE_RS_PORTED_NETWORK)
    list(FILTER ENGINE_SOURCES EXCLUDE REGEX ".*/src/engine/network/${_ported}\\.c$")
endforeach()

# state/state_synchronization.c is a second, unrelated state synchronizer
# (API in include/network/network_state_sync.h: bool state_sync_init/
# shutdown/update/update_entity, ...). Nothing in src/, editor/ or tools/
# calls it; its only user is tests/state_synchronization_test.c, which
# compiles the file directly and links neither Engine nor engine_rs. Five of
# its exports (state_sync_register_entity, state_sync_unregister_entity,
# state_sync_create_snapshot, state_sync_apply_snapshot,
# state_sync_get_statistics) share names with the state_sync.c API that
# libengine_rs exports (rust/engine_net_state_sync), with different
# signatures. Engine is a static library linked ahead of engine_rs, so a
# reference to any of its four unique names would pull this object in and
# either collide with engine_rs or bind callers of state_sync.h to the wrong
# ABI. It is excluded so Engine has one state_sync_* implementation; the file
# stays for its standalone test.
list(FILTER ENGINE_SOURCES EXCLUDE REGEX ".*/src/engine/network/state/state_synchronization\\.c$")

# environment/procedural/procedural_city.c is a stubbed duplicate of
# scene/world/procedural_city/city_generator.c: all 60 of its exported names
# are also defined there, with different, incompatible signatures (for example
# generate_castle returns bool in one and uint32_t in the other). About 51 of
# the 60 are return-false/return-0 stubs. The link only stays clean because
# nothing calls them yet; the first caller would get whichever definition the
# linker picked. Its only user is tests/procedural_city_test.c, which
# compiles it directly (tests/registry/test_procedural_city.cmake) and still
# works. city_generator.c stays as the one implementation in Engine.
list(FILTER ENGINE_SOURCES EXCLUDE REGEX ".*/src/engine/environment/procedural/procedural_city\\.c$")

# Gameplay modules moved to Rust (rust/engine_gameplay_*, linked through
# engine_rs). The C files stay as the parity references in cmake/rust.cmake.
set(_ENGINE_RS_PORTED_GAMEPLAY
    combat/status_effects
    combat/hitbox
    combat/projectile
    combat/health
    combat/damage_system
    magic/spell_system
    inventory/item_db
    crafting_system
    food_system
    food_ui
    combat/player_combat
    combat_system_impl
    gameplay_abilities
    inventory_system
    save_system
    dialogue_system
    replay_system
    cinematics)
foreach(_ported IN LISTS _ENGINE_RS_PORTED_GAMEPLAY)
    list(FILTER ENGINE_SOURCES EXCLUDE REGEX ".*/src/engine/gameplay/${_ported}\\.c$")
endforeach()

# Core modules moved to Rust (rust/engine_core_*). The C files stay as the
# parity references in cmake/rust.cmake.
set(_ENGINE_RS_PORTED_CORE
    containers/hashmap
    string_utils
    utils
    config
    initialization/private/subsystem_manager
    resource/asset_manager
    hot_reload
    initialization/private/init_sequence)
foreach(_ported IN LISTS _ENGINE_RS_PORTED_CORE)
    list(FILTER ENGINE_SOURCES EXCLUDE REGEX ".*/src/engine/core/${_ported}\\.c$")
endforeach()

# src/engine/rendering/core/mesh.c moved to Rust
# (rust/engine_rendering_core_mesh); the C file stays as the parity reference
# in cmake/rust.cmake.
list(FILTER ENGINE_SOURCES EXCLUDE REGEX ".*/src/engine/rendering/core/mesh\\.c$")

# Weather system moved to Rust (rust/engine_world_weather_system). The C file
# stays as the parity reference in cmake/rust.cmake.
list(FILTER ENGINE_SOURCES EXCLUDE REGEX ".*/src/engine/scene/world_building/weather/weather_system\\.c$")

# Audio modules moved to Rust (rust/engine_audio_*). The C files stay as the
# parity references in cmake/rust.cmake.
set(_ENGINE_RS_PORTED_AUDIO
    audio_core)
foreach(_ported IN LISTS _ENGINE_RS_PORTED_AUDIO)
    list(FILTER ENGINE_SOURCES EXCLUDE REGEX ".*/src/engine/audio/${_ported}\\.c$")
endforeach()

# Geometry files moved to Rust (rust/engine_geometry_*). The C files stay as
# the parity references in cmake/rust.cmake.
set(_ENGINE_RS_PORTED_GEOMETRY
    mesh_primitives
    lod/lod_system
    mesh
    lod/lod_generator)
foreach(_ported IN LISTS _ENGINE_RS_PORTED_GEOMETRY)
    list(FILTER ENGINE_SOURCES EXCLUDE REGEX ".*/src/engine/geometry/${_ported}\\.c$")
endforeach()

# Tools modules moved to Rust (rust/engine_tools_*). The C files stay as the
# parity references in cmake/rust.cmake.
set(_ENGINE_RS_PORTED_TOOLS
    analytics)
foreach(_ported IN LISTS _ENGINE_RS_PORTED_TOOLS)
    list(FILTER ENGINE_SOURCES EXCLUDE REGEX ".*/src/engine/tools/${_ported}\\.c$")
endforeach()

# Environment files moved to Rust (rust/engine_env_*). The C files stay as the
# parity references in cmake/rust.cmake. Apple keeps the C: there simd_float3
# is Apple's vector type, which the Rust ports do not mirror yet.
if(NOT APPLE)
    set(_ENGINE_RS_PORTED_ENVIRONMENT_NOT_APPLE
        atmosphere/sky/atmosphere_lut)
    foreach(_ported IN LISTS _ENGINE_RS_PORTED_ENVIRONMENT_NOT_APPLE)
        list(FILTER ENGINE_SOURCES EXCLUDE REGEX ".*/src/engine/environment/${_ported}\\.c$")
    endforeach()
endif()

# Effects modules moved to Rust (rust/engine_effects_*). The C files stay as
# the parity references in cmake/rust.cmake.
set(_ENGINE_RS_PORTED_EFFECTS
    svg_particles/svg_particle_system)
foreach(_ported IN LISTS _ENGINE_RS_PORTED_EFFECTS)
    list(FILTER ENGINE_SOURCES EXCLUDE REGEX ".*/src/engine/effects/${_ported}\\.c$")
endforeach()

# Environment sources moved to Rust (rust/engine_env_*). The C files stay as
# the parity references in cmake/rust.cmake.
set(_ENGINE_RS_PORTED_ENVIRONMENT
    procedural/procedural_foliage
    season_system
    landscape/landscape_spline
    landscape_spline)
foreach(_ported IN LISTS _ENGINE_RS_PORTED_ENVIRONMENT)
    list(FILTER ENGINE_SOURCES EXCLUDE REGEX ".*/src/engine/environment/${_ported}\\.c$")
endforeach()

# Lighting modules moved to Rust (rust/engine_lighting_*). The C files stay as
# the parity references in cmake/rust.cmake.
set(_ENGINE_RS_PORTED_LIGHTING
    light_system
    cascades/cascade_resolution
    lumen/surface_cache/surface_card
    lumen/surface_cache/card_placement
    lumen/surface_cache/surface_atlas)
foreach(_ported IN LISTS _ENGINE_RS_PORTED_LIGHTING)
    list(FILTER ENGINE_SOURCES EXCLUDE REGEX ".*/src/engine/lighting/${_ported}\\.c$")
endforeach()

# Scripting modules moved to Rust (rust/engine_scripting_*). The C files stay
# as the parity references in cmake/rust.cmake.
set(_ENGINE_RS_PORTED_SCRIPTING
    console
    visual_scripting
    script_system)
foreach(_ported IN LISTS _ENGINE_RS_PORTED_SCRIPTING)
    list(FILTER ENGINE_SOURCES EXCLUDE REGEX ".*/src/engine/scripting/${_ported}\\.c$")
endforeach()

# UI modules moved to Rust (rust/engine_ui_*). The C files stay as the parity
# references in cmake/rust.cmake.
set(_ENGINE_RS_PORTED_UI
    widgets/progressbar
    widgets/checkbox
    layout/layout_solver
    widgets/radio_button
    widgets/text_field
    widgets/slider
    widgets/context_menu
    widgets/tab_widget
    widgets/combobox
    ui_atlas
    widgets/scroll_view
    widgets/button
    modal_manager
    ui_animation
    layout/constraint_layout
    core/ui_layout_engine)
foreach(_ported IN LISTS _ENGINE_RS_PORTED_UI)
    list(FILTER ENGINE_SOURCES EXCLUDE REGEX ".*/src/engine/ui/${_ported}\\.c$")
endforeach()

# Cinematic subsystems (currently broken)
list(FILTER ENGINE_SOURCES EXCLUDE REGEX ".*/cinematic/.*\\.c$")
list(FILTER ENGINE_SOURCES EXCLUDE REGEX ".*/cinematics/.*\\.c$")

# macOS platform optimizations (broken SDK calls)
list(FILTER ENGINE_SOURCES EXCLUDE REGEX ".*/platform/macos/macos_optimizations\\..*$")

# Metal advanced rendering - RE-ENABLED with proper ARC support
# (Was disabled due to ARC issues, now properly configured)

# Character subsystem (depends on excluded animation system and has broken includes)
# list(FILTER ENGINE_SOURCES EXCLUDE REGEX ".*/character/.*\\.c$")
list(FILTER ENGINE_SOURCES EXCLUDE REGEX ".*/character/animation/animation_system\\.c$")

# ===========================================
# GAME SOURCES
# ===========================================
file(GLOB_RECURSE GAME_SOURCES
    "src/game/blockgame/*.c"
)

# Exclude broken NPC systems due to
# Exclude broken game ECS and legacy recipe
list(FILTER GAME_SOURCES EXCLUDE REGEX ".*/ecs/ecs\\.c$")
list(FILTER GAME_SOURCES EXCLUDE REGEX ".*/crafting/recipe\\.c$")
if(NOT APPLE)
    foreach(_broken_game player player_combat spell_effects spell_upgrade)
        list(FILTER GAME_SOURCES EXCLUDE REGEX ".*/src/game/blockgame/player/${_broken_game}\.c$")
    endforeach()
endif()

# Vulkan-specific GPU memory manager follows the Vulkan backend gate above:
# listed in ENGINE_SOURCES, dropped only on Apple (Metal, Vulkan disabled).
if(APPLE)
    list(FILTER ENGINE_SOURCES EXCLUDE REGEX ".*/core/memory/gpu_memory\\.c$")
    message(STATUS "Vulkan-specific GPU memory manager excluded on macOS")
else()
    message(STATUS "Vulkan-specific GPU memory manager included for non-Apple platform")
endif()

list(FILTER ENGINE_SOURCES EXCLUDE REGEX ".*/core/optimization/optimization_systems_complete\\.c$")

# Exclude broken mob system  
list(FILTER GAME_SOURCES EXCLUDE REGEX ".*/mobs/mob_spawning\\.c$")
# Exclude lighting system due to missing constants
list(FILTER GAME_SOURCES EXCLUDE REGEX ".*/blockgame/block/lighting\\.c$")
list(FILTER GAME_SOURCES EXCLUDE REGEX ".*/mobs/mob_system\\.c$")

# Exclude broken AI logic (re-added)
list(FILTER GAME_SOURCES EXCLUDE REGEX ".*/ai/enemy_ai\\.c$")

# NPC system - re-enabled since functions are needed
list(FILTER GAME_SOURCES EXCLUDE REGEX ".*/npc/.*\\.c$")

# Exclude broken player modules with undefined component APIs
list(FILTER GAME_SOURCES EXCLUDE REGEX ".*/player/player_vehicle\\.c$")
list(FILTER GAME_SOURCES EXCLUDE REGEX ".*/player/player_magic\\.c$")
# list(FILTER GAME_SOURCES EXCLUDE REGEX ".*/player/spirit_model\\.c$")

# Exclude core/engine.c due to input system issues (incomplete InputSystem definition)
list(FILTER ENGINE_SOURCES EXCLUDE REGEX ".*/core/engine\\.c$")

# Exclude platform input systems that need more work
list(FILTER ENGINE_SOURCES EXCLUDE REGEX ".*/platform/input/.*\\.c$")
list(FILTER ENGINE_SOURCES EXCLUDE REGEX ".*/platform/.*input.*\\.c$")

# Exclude unified allocator due to header redefinition issues
list(FILTER ENGINE_SOURCES EXCLUDE REGEX ".*/core/memory/unified_allocator\\.c$")

# Exclude logger systems with issues
list(FILTER ENGINE_SOURCES EXCLUDE REGEX ".*/logging/unified_logger\\.c$")
list(FILTER ENGINE_SOURCES EXCLUDE REGEX ".*/core/legacy/logger\\.c$")
# list(FILTER GAME_SOURCES EXCLUDE REGEX ".*/player/player_damage\\.c$")
list(FILTER GAME_SOURCES EXCLUDE REGEX ".*/player/player_system_update\\.c$")
list(FILTER GAME_SOURCES EXCLUDE REGEX ".*/player/experience_test\\.c$")
list(FILTER GAME_SOURCES EXCLUDE REGEX ".*/crafting/recipe_expansion\\.c$")
list(FILTER GAME_SOURCES EXCLUDE REGEX ".*/crafting/advanced_crafting\\.c$")

# Exclude broken vehicle system
list(FILTER GAME_SOURCES EXCLUDE REGEX ".*/vehicle/.*\\.c$")

# Exclude main module with too many dependencies - RE-ENABLING
# list(FILTER GAME_SOURCES EXCLUDE REGEX ".*/minecraft_v2_module\\.c$")

# Exclude duplicate main file (conflicts with gamestate_main.c)
list(FILTER ENGINE_SOURCES EXCLUDE REGEX ".*/monolithic_main\\.c$")

# Exclude duplicate HUD implementation (conflicts with hud_main.c)
list(FILTER GAME_SOURCES EXCLUDE REGEX ".*/ui/hud_impl\\.c$")

# Modding system - DISABLED due to missing key definitions
list(FILTER GAME_SOURCES EXCLUDE REGEX ".*/mods/.*\\.c$")

# ===========================================
# LEGACY TEST SOURCES (Recovered)
# ===========================================
set(LEGACY_TEST_SOURCES
    "tests/legacy/test_physics_integration.c"
    "tests/legacy/test_physics_integration 2.c"
    "tests/legacy/test_crafting.c"
    "tests/legacy/test_frame_graph.c"
    "tests/legacy/test_framebuffer.c"
    "tests/legacy/test_gbuffer_resize.c"
    "tests/legacy/test_instance_data.c"
    "tests/legacy/test_material_system.c"
    "tests/legacy/test_networking.c"
    "tests/legacy/test_normal_encoding.c"
    "tests/legacy/test_player_food.c"
    "tests/legacy/test_procedural_city.c"
)

# Include recovered sources
include(cmake/recovered_sources.cmake)

message(STATUS "ENGINE_SOURCES count: ${ENGINE_SOURCES}")
message(STATUS "GAME_SOURCES count: ${GAME_SOURCES}")
message(STATUS "LEGACY_TEST_SOURCES count: ${LEGACY_TEST_SOURCES}")

# Issue #177: later filters must not drop the UI batch sources re-added above.
set(_UI_BATCH_REQUIRED_SOURCES
    "src/engine/editor/ui/canvas/ui_batch.c"
    "src/engine/editor/ui/canvas/ui_batch_gpu.c"
    "src/engine/editor/ui/canvas/ui_batch_text.c"
    "src/engine/editor/ui/canvas/ui_batch_effects.c"
    "src/engine/editor/ui/canvas/ui_batch_optimize.c"
    "src/engine/editor/ui/canvas/ui_batch_renderer.c"
)
foreach(_ui_batch_src IN LISTS _UI_BATCH_REQUIRED_SOURCES)
    if(NOT _ui_batch_src IN_LIST ENGINE_SOURCES)
        message(FATAL_ERROR "Issue #177: ${_ui_batch_src} is missing from ENGINE_SOURCES")
    endif()
endforeach()
unset(_ui_batch_src)
unset(_UI_BATCH_REQUIRED_SOURCES)
