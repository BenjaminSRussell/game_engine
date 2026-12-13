# Server CONNECT handling in network_manager.c: slot reuse for a repeated
# CONNECT, per-address slot cap, and timeout of silent clients.
# Not add_engine_test: that macro links Engine, which does not build on
# origin/main (missing GLFW, then gpu_profiler.c). Compiles network_manager.c
# and packet.c directly; sockets, RPC, replication and the logger are stubbed
# in the test.
add_executable(test_network_manager_connect
    tests/network_manager_connect_test.c
    src/engine/network/network_manager.c
    src/engine/network/packet.c
)
target_include_directories(test_network_manager_connect PRIVATE
    ${CMAKE_SOURCE_DIR}/src/engine/include
    ${CMAKE_SOURCE_DIR}/src/engine
    ${CMAKE_SOURCE_DIR}/src
)
target_compile_definitions(test_network_manager_connect PRIVATE _GNU_SOURCE)
add_test(NAME test_network_manager_connect COMMAND test_network_manager_connect)
