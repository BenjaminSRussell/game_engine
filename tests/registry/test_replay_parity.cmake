engine_rs_add_parity_test(test_replay_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/replay_parity_test.c
    C_SOURCES ${ENGINE_RS_REPLAY_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_REPLAY_SYMBOLS})
set_tests_properties(test_replay_parity PROPERTIES TIMEOUT 300)
