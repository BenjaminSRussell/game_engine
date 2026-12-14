engine_rs_add_parity_test(test_context_menu_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/context_menu_parity_test.c
    C_SOURCES ${ENGINE_RS_UI_CONTEXT_MENU_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_UI_CONTEXT_MENU_SYMBOLS})
set_tests_properties(test_context_menu_parity PROPERTIES TIMEOUT 300)
