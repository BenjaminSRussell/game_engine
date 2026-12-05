# Parity: the original C state synchronizer (src/engine/network/state_sync.c)
# against the Rust port in libengine_rs: the same random operation sequences
# on each side, with the driver's clock. Every return value, snapshot,
# interpolated and predicted state, compressed buffer and statistic must
# match bit for bit.
engine_rs_add_parity_test(test_state_sync_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/state_sync_parity_test.c
    C_SOURCES ${ENGINE_RS_NET_STATE_SYNC_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_NET_STATE_SYNC_SYMBOLS})
# The C reference uses a pthread mutex.
target_link_libraries(test_state_sync_parity PRIVATE Threads::Threads)
set_tests_properties(test_state_sync_parity PROPERTIES TIMEOUT 300)
