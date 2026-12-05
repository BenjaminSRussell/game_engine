# TCP address parsing, loopback send/receive, and socket stats.
# Not add_engine_test: that macro links Engine, which does not build
# (missing GLFW, then gpu_profiler.c). tcp_socket.c moved to Rust
# (rust/engine_net_tcp), so this links engine_rs. The test stubs the logger.
add_executable(test_tcp_socket
    tests/tcp_socket_test.c
)
target_include_directories(test_tcp_socket PRIVATE
    ${CMAKE_SOURCE_DIR}/src/engine/include
    ${CMAKE_SOURCE_DIR}/src/engine
    ${CMAKE_SOURCE_DIR}/src
)
target_link_libraries(test_tcp_socket PRIVATE engine_rs m)
add_test(NAME test_tcp_socket COMMAND test_tcp_socket)
set_tests_properties(test_tcp_socket PROPERTIES TIMEOUT 20 LABELS "rust")
