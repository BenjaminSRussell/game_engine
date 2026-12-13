# Handler registration, dispatch by name, received-packet dispatch, and response
# callbacks in rpc_system.c (issue #238).
# Not add_engine_test: that macro links Engine, which does not build on origin/main
# (missing GLFW, then gpu_profiler.c). rpc_system.c and packet.c moved to Rust
# (rust/engine_net_rpc), so this links engine_rs. The logger and the network
# send functions are stubbed in the test.
add_executable(test_rpc_system
    tests/rpc_system_test.c
)
target_include_directories(test_rpc_system PRIVATE
    ${CMAKE_SOURCE_DIR}/src/engine/include
    ${CMAKE_SOURCE_DIR}/src/engine
    ${CMAKE_SOURCE_DIR}/src
)
target_link_libraries(test_rpc_system PRIVATE engine_rs m)
add_test(NAME test_rpc_system COMMAND test_rpc_system)
set_tests_properties(test_rpc_system PROPERTIES LABELS "rust")
