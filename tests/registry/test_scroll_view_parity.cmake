engine_rs_add_parity_test(test_scroll_view_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/scroll_view_parity_test.c
    C_SOURCES ${ENGINE_RS_UI_SCROLL_VIEW_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_UI_SCROLL_VIEW_SYMBOLS})
set_tests_properties(test_scroll_view_parity PROPERTIES TIMEOUT 300)
