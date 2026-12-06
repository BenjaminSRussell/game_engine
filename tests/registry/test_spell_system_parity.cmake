engine_rs_add_parity_test(test_spell_system_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/spell_system_parity_test.c
    C_SOURCES ${ENGINE_RS_GAMEPLAY_SPELL_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_GAMEPLAY_SPELL_SYMBOLS})
set_tests_properties(test_spell_system_parity PROPERTIES TIMEOUT 300)
