# Runs against the Rust port of the math module (libengine_rs, rust/engine_math).
# 4x4 multiply, transpose, determinant, vector transforms, lerp, NaN/Inf.
# Not add_engine_test: that macro links Engine and
# tests/unit/test_framework_unified.c, which is missing. Engine does not
# build on origin/main (missing GLFW, then gpu_profiler.c).
add_executable(test_mat4_core
    tests/mat4_core_test.c
)
target_include_directories(test_mat4_core PRIVATE
    ${CMAKE_SOURCE_DIR}/src/engine/include
    ${CMAKE_SOURCE_DIR}/src/engine
    ${CMAKE_SOURCE_DIR}/src
)
target_link_libraries(test_mat4_core PRIVATE engine_rs m)
add_test(NAME test_mat4_core COMMAND test_mat4_core)

set_tests_properties(test_mat4_core PROPERTIES LABELS "rust")
