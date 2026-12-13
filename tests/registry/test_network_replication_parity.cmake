# Parity: the original C snapshot replication
# (src/engine/network/network_replication.c) against the Rust port in
# libengine_rs (rust/engine_net_snapshots): the same random operation
# sequences on each side, with the driver playing the network manager. Every
# return value, sent packet and log line must match.
engine_rs_add_parity_test(test_network_replication_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/network_replication_parity_test.c
    C_SOURCES ${ENGINE_RS_NET_SNAPSHOTS_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_NET_SNAPSHOTS_SYMBOLS})
set_tests_properties(test_network_replication_parity PROPERTIES TIMEOUT 300)
