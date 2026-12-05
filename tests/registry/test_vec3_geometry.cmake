# Runs against the Rust port of the math module (libengine_rs, rust/engine_math).
# Issue #369: Vec3 angle, slerp, reflect, and projection helpers.
# Not add_engine_test: that macro links Engine and
# tests/unit/test_framework_unified.c, which is missing. Engine does not
# build on origin/main (missing GLFW, then gpu_profiler.c).
add_executable(test_vec3_geometry
    tests/vec3_geometry_test.c
)
target_include_directories(test_vec3_geometry PRIVATE
    ${CMAKE_SOURCE_DIR}/src/engine/include
    ${CMAKE_SOURCE_DIR}/src/engine
    ${CMAKE_SOURCE_DIR}/src
)
target_link_libraries(test_vec3_geometry PRIVATE engine_rs m)
add_test(NAME test_vec3_geometry COMMAND test_vec3_geometry)
set_tests_properties(test_vec3_geometry PROPERTIES LABELS "rust")
