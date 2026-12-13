engine_rs_add_parity_test(test_string_utils_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/string_utils_parity_test.c
    C_SOURCES ${ENGINE_RS_CORE_STRING_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_CORE_STRING_SYMBOLS})
set_tests_properties(test_string_utils_parity PROPERTIES TIMEOUT 300)
