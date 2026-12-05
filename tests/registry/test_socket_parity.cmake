# Parity: the original C UDP sockets (src/engine/network/socket.c) against
# the Rust port in libengine_rs: the same random socket operation sequences
# over loopback on each side (IPv4, dual-stack IPv6, busy and fixed ports,
# refused families, oversized and cut datagrams). Every return value, field,
# stat, received byte and sender, error text and log line must match.
engine_rs_add_parity_test(test_socket_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/socket_parity_test.c
    C_SOURCES ${ENGINE_RS_NET_SOCKET_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_NET_SOCKET_SYMBOLS})
set_tests_properties(test_socket_parity PROPERTIES TIMEOUT 300)
