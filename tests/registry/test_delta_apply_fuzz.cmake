# Seeded fuzzer for delta_compressor_apply_delta (fixed seed, short run).
add_executable(test_delta_apply_fuzz
    tests/fuzz/delta_apply_fuzz.c
    src/engine/network/replication/delta_compression.c
)
target_include_directories(test_delta_apply_fuzz PRIVATE
    ${CMAKE_SOURCE_DIR}/src/engine/include
    ${CMAKE_SOURCE_DIR}/src/engine
    ${CMAKE_SOURCE_DIR}/src
)
add_test(NAME test_delta_apply_fuzz COMMAND test_delta_apply_fuzz 1 2000)
set_tests_properties(test_delta_apply_fuzz PROPERTIES TIMEOUT 120)
