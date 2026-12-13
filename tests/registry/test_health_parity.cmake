engine_rs_add_parity_test(test_health_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/health_parity_test.c
    C_SOURCES ${ENGINE_RS_GAMEPLAY_HEALTH_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_GAMEPLAY_HEALTH_SYMBOLS})
set_tests_properties(test_health_parity PROPERTIES TIMEOUT 300)
