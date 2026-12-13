# Bitstream delta snapshots: pack changed bytes, then apply them.
# Not add_engine_test: that macro links Engine, which does not build
# (missing GLFW, then gpu_profiler.c). delta_compression.c moved to Rust
# (rust/engine_net), so this links engine_rs.
add_executable(test_delta_compression
    tests/delta_compression_test.c
)
target_include_directories(test_delta_compression PRIVATE
    ${CMAKE_SOURCE_DIR}/src/engine/include
    ${CMAKE_SOURCE_DIR}/src/engine
    ${CMAKE_SOURCE_DIR}/src
)
target_link_libraries(test_delta_compression PRIVATE engine_rs m)
add_test(NAME test_delta_compression COMMAND test_delta_compression)
set_tests_properties(test_delta_compression PROPERTIES LABELS "rust")
