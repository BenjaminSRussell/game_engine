engine_rs_add_parity_test(test_gameplay_abilities_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/gameplay_abilities_parity_test.c
    C_SOURCES ${ENGINE_RS_GAMEPLAY_ABILITIES_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_GAMEPLAY_ABILITIES_SYMBOLS})
set_tests_properties(test_gameplay_abilities_parity PROPERTIES TIMEOUT 300)
