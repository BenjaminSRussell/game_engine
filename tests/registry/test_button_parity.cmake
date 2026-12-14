engine_rs_add_parity_test(test_button_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/button_parity_test.c
    C_SOURCES ${ENGINE_RS_UI_BUTTON_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_UI_BUTTON_SYMBOLS})
set_tests_properties(test_button_parity PROPERTIES TIMEOUT 300)
