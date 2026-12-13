# Parity: the original C protocol layer
# (src/engine/network/protocol/network_protocol.c) against the Rust port in
# libengine_rs: checksum, header codec and address parsing on random input,
# and the same random protocol sessions on each side (connections, sends,
# received packets, handlers, heartbeats and timeouts). Every return value,
# protocol and connection field, handler call and log line must match.
engine_rs_add_parity_test(test_network_protocol_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/network_protocol_parity_test.c
    C_SOURCES ${ENGINE_RS_NET_PROTOCOL_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_NET_PROTOCOL_SYMBOLS})
set_tests_properties(test_network_protocol_parity PROPERTIES TIMEOUT 300)
