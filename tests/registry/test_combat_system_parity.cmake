engine_rs_add_parity_test(test_combat_system_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/combat_system_parity_test.c
    C_SOURCES ${ENGINE_RS_COMBAT_SYSTEM_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_COMBAT_SYSTEM_SYMBOLS})
set_tests_properties(test_combat_system_parity PROPERTIES TIMEOUT 300)
