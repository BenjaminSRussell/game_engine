engine_rs_add_parity_test(test_cinematics_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/cinematics_parity_test.c
    C_SOURCES ${ENGINE_RS_CINEMATICS_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_CINEMATICS_SYMBOLS})
set_tests_properties(test_cinematics_parity PROPERTIES TIMEOUT 300)
