engine_rs_add_parity_test(test_combobox_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/combobox_parity_test.c
    C_SOURCES ${ENGINE_RS_UI_COMBOBOX_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_UI_COMBOBOX_SYMBOLS})
set_tests_properties(test_combobox_parity PROPERTIES TIMEOUT 300)
