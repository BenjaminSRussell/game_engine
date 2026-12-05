# Parity: the original C property replication
# (src/engine/network/replication/net_replication.c) against the Rust port in
# libengine_rs: one system per side over the same game objects, with the
# same random registrations, relevancy changes, object edits and server
# ticks. Every field of both systems, every packet sent and every log line
# must match.
engine_rs_add_parity_test(test_net_replication_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/net_replication_parity_test.c
    C_SOURCES ${ENGINE_RS_NET_PROPERTY_REPLICATION_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_NET_PROPERTY_REPLICATION_SYMBOLS})
set_tests_properties(test_net_replication_parity PROPERTIES TIMEOUT 600)
