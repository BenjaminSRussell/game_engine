engine_rs_add_parity_test(test_save_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/save_parity_test.c
    C_SOURCES ${ENGINE_RS_SAVE_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_SAVE_SYMBOLS})
set_tests_properties(test_save_parity PROPERTIES TIMEOUT 300)
