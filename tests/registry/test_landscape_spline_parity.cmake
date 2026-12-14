engine_rs_add_parity_test(test_landscape_spline_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/landscape_spline_parity_test.c
    C_SOURCES ${ENGINE_RS_ENV_LANDSCAPE_SPLINE_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_ENV_LANDSCAPE_SPLINE_SYMBOLS})
set_tests_properties(test_landscape_spline_parity PROPERTIES TIMEOUT 300)
