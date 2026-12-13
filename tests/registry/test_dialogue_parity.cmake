engine_rs_add_parity_test(test_dialogue_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/dialogue_parity_test.c
    C_SOURCES ${ENGINE_RS_DIALOGUE_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_DIALOGUE_SYMBOLS})
set_tests_properties(test_dialogue_parity PROPERTIES TIMEOUT 300)
