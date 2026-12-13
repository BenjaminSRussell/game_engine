engine_rs_add_parity_test(test_utils_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/utils_parity_test.c
    C_SOURCES ${ENGINE_RS_CORE_UTILS_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_CORE_UTILS_SYMBOLS})
set_tests_properties(test_utils_parity PROPERTIES TIMEOUT 300)
