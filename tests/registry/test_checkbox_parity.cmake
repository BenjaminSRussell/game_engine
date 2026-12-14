engine_rs_add_parity_test(test_checkbox_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/checkbox_parity_test.c
    C_SOURCES ${ENGINE_RS_UI_CHECKBOX_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_UI_CHECKBOX_SYMBOLS})
set_tests_properties(test_checkbox_parity PROPERTIES TIMEOUT 300)
