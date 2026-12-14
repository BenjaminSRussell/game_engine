engine_rs_add_parity_test(test_light_system_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/light_system_parity_test.c
    C_SOURCES ${ENGINE_RS_LIGHTING_LIGHT_SYSTEM_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_LIGHTING_LIGHT_SYSTEM_SYMBOLS})
set_tests_properties(test_light_system_parity PROPERTIES TIMEOUT 300)
