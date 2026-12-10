# Parity: the original C UDP transport sockets
# (src/engine/network/transport/udp_socket.c) against the Rust port in
# libengine_rs: address parsing and formatting on random input, and the same
# random socket operation sequences over loopback on each side. Every return
# value, field, stat, received byte and sender, error text and log line must
# match.
engine_rs_add_parity_test(test_udp_transport_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/udp_transport_parity_test.c
    C_SOURCES ${ENGINE_RS_NET_UDP_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_NET_UDP_SYMBOLS})
# See test_tcp_socket_parity.cmake: never run together with it.
set_tests_properties(test_udp_transport_parity PROPERTIES TIMEOUT 600
    RESOURCE_LOCK parity_loopback_sockets)
