engine_rs_add_parity_test(test_slider_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/slider_parity_test.c
    C_SOURCES ${ENGINE_RS_UI_SLIDER_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_UI_SLIDER_SYMBOLS})
set_tests_properties(test_slider_parity PROPERTIES TIMEOUT 300)
