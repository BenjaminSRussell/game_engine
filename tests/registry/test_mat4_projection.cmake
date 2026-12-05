# Runs against the Rust port of the math module (libengine_rs, rust/engine_math).
# Orthographic, perspective, and look-at (mat4_projection.c, now in Rust).
# Not add_engine_test: that macro links Engine, which does not build on
# origin/main (missing GLFW, then gpu_profiler.c).
add_executable(test_mat4_projection
    tests/mat4_projection_test.c
)
target_include_directories(test_mat4_projection PRIVATE
    ${CMAKE_SOURCE_DIR}/src/engine/include
    ${CMAKE_SOURCE_DIR}/src/engine
    ${CMAKE_SOURCE_DIR}/src
)
target_link_libraries(test_mat4_projection PRIVATE engine_rs m)
add_test(NAME test_mat4_projection COMMAND test_mat4_projection)
set_tests_properties(test_mat4_projection PROPERTIES LABELS "rust")
