# Parity: the original C entity replication
# (src/engine/network/replication/entity_replication.c, built with
# -ffp-contract=off) against the Rust port in libengine_rs on 300 random
# operation sequences of 2000 steps. Every observable result must match.
engine_rs_add_parity_test(test_entity_replication_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/entity_replication_parity_test.c
    C_SOURCES ${ENGINE_RS_NET_REPLICATION_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_NET_REPLICATION_SYMBOLS})
