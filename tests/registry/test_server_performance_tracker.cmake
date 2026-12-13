# Server performance load, threshold health, history, and recovery.
# Not add_engine_test: that macro links Engine, which does not build on
# origin/main (missing GLFW, then gpu_profiler.c). The tracker moved to Rust
# (rust/engine_net_perf), so this links engine_rs. The test stubs the logger
# and clock.
add_executable(test_server_performance_tracker
    tests/server_performance_tracker_test.c
)
target_include_directories(test_server_performance_tracker PRIVATE
    ${CMAKE_SOURCE_DIR}/src/engine/include
    ${CMAKE_SOURCE_DIR}/src/engine
    ${CMAKE_SOURCE_DIR}/src
)
target_link_libraries(test_server_performance_tracker PRIVATE engine_rs m)
add_test(NAME test_server_performance_tracker COMMAND test_server_performance_tracker)
set_tests_properties(test_server_performance_tracker PROPERTIES LABELS "rust")
