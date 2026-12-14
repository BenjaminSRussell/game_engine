engine_rs_add_parity_test(test_text_field_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/text_field_parity_test.c
    C_SOURCES ${ENGINE_RS_UI_TEXT_FIELD_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_UI_TEXT_FIELD_SYMBOLS})
set_tests_properties(test_text_field_parity PROPERTIES TIMEOUT 300)
