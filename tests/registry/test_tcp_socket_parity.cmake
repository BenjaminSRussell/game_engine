# Parity: the original C TCP socket wrapper
# (src/engine/network/transport/tcp_socket.c) against the Rust port in
# libengine_rs: address parsing and formatting on random input, and the same
# random socket operation sequences over loopback on each side. Every return
# value, flag, stat, address, error text and log line must match.
engine_rs_add_parity_test(test_tcp_socket_parity
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/tcp_socket_parity_test.c
    C_SOURCES ${ENGINE_RS_NET_TCP_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_NET_TCP_SYMBOLS})
# Both socket parity tests use loopback ports; one stray datagram from the
# other changes counts and errors, so ctest -j never runs them together.
set_tests_properties(test_tcp_socket_parity PROPERTIES TIMEOUT 300
    RESOURCE_LOCK parity_loopback_sockets)
