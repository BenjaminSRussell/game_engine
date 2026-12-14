# Geometry LOD generator: C reference (lod_generator.c) vs the Rust port
# (rust/engine_geometry_lod_generator). mesh.c is linked once, shared by both
# sides, with mesh_create / mesh_destroy / mesh_allocate_buffers renamed
# real_* so the driver can log every call and inject failures.
engine_rs_add_parity_test(test_lod_generator_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/lod_generator_parity_test.c
    C_SOURCES ${ENGINE_RS_GEOMETRY_LOD_GENERATOR_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_GEOMETRY_LOD_GENERATOR_SYMBOLS})
add_library(test_lod_generator_parity_mesh OBJECT
    ${CMAKE_SOURCE_DIR}/src/engine/geometry/mesh.c)
target_include_directories(test_lod_generator_parity_mesh PRIVATE
    ${CMAKE_SOURCE_DIR}/src/engine/include
    ${CMAKE_SOURCE_DIR}/src/engine
    ${CMAKE_SOURCE_DIR}/src)
target_compile_definitions(test_lod_generator_parity_mesh PRIVATE
    mesh_create=real_mesh_create
    mesh_destroy=real_mesh_destroy
    mesh_allocate_buffers=real_mesh_allocate_buffers)
target_compile_options(test_lod_generator_parity_mesh PRIVATE -ffp-contract=off)
target_sources(test_lod_generator_parity PRIVATE
    $<TARGET_OBJECTS:test_lod_generator_parity_mesh>)
set_tests_properties(test_lod_generator_parity PROPERTIES TIMEOUT 300)
