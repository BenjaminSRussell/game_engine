engine_rs_add_parity_test(test_progressbar_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/progressbar_parity_test.c
    C_SOURCES ${ENGINE_RS_UI_PROGRESSBAR_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_UI_PROGRESSBAR_SYMBOLS})
set_tests_properties(test_progressbar_parity PROPERTIES TIMEOUT 300)
