engine_rs_add_parity_test(test_radio_button_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/radio_button_parity_test.c
    C_SOURCES ${ENGINE_RS_UI_RADIO_BUTTON_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_UI_RADIO_BUTTON_SYMBOLS})
set_tests_properties(test_radio_button_parity PROPERTIES TIMEOUT 300)
