# Connection lifecycle, info, timeout, and server bind.
# Not add_engine_test: that macro links Engine, which does not build on
# origin/main (missing GLFW, then gpu_profiler.c). connection_manager.c moved
# to Rust (rust/engine_net_connection), so this links engine_rs.
add_executable(test_connection_manager
    tests/connection_manager_test.c
)
target_include_directories(test_connection_manager PRIVATE
    ${CMAKE_SOURCE_DIR}/src/engine/include
    ${CMAKE_SOURCE_DIR}/src/engine
    ${CMAKE_SOURCE_DIR}/src
)
target_link_libraries(test_connection_manager PRIVATE engine_rs m)
add_test(NAME test_connection_manager COMMAND test_connection_manager)
set_tests_properties(test_connection_manager PROPERTIES LABELS "rust")
