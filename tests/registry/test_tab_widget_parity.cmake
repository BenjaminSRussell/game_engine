engine_rs_add_parity_test(test_tab_widget_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/tab_widget_parity_test.c
    C_SOURCES ${ENGINE_RS_UI_TAB_WIDGET_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_UI_TAB_WIDGET_SYMBOLS})
set_tests_properties(test_tab_widget_parity PROPERTIES TIMEOUT 300)
