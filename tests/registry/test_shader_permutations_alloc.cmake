# Allocation-failure test for src/engine/materials/shader_permutations.c. The unit is not in
# Engine, so it is compiled directly. The test supplies unified_memory_alloc/realloc/free (what
# MALLOC/REALLOC/FREE expand to) with fault injection, and stubs unified_logger_log.
add_executable(test_shader_permutations_alloc
    tests/unit/materials/shader_permutations_alloc_test.c
    src/engine/materials/shader_permutations.c
)
target_include_directories(test_shader_permutations_alloc PRIVATE
    ${CMAKE_SOURCE_DIR}/src/engine/include
    ${CMAKE_SOURCE_DIR}/src/engine
    ${CMAKE_SOURCE_DIR}/src
)
add_test(NAME test_shader_permutations_alloc COMMAND test_shader_permutations_alloc)
