engine_rs_add_parity_test(test_damage_system_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/damage_system_parity_test.c
    C_SOURCES ${ENGINE_RS_GAMEPLAY_DAMAGE_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_GAMEPLAY_DAMAGE_SYMBOLS})
set_tests_properties(test_damage_system_parity PROPERTIES TIMEOUT 300)
