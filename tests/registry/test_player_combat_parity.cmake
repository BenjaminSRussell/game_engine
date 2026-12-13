engine_rs_add_parity_test(test_player_combat_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/player_combat_parity_test.c
    C_SOURCES ${ENGINE_RS_PLAYER_COMBAT_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_PLAYER_COMBAT_SYMBOLS})
set_tests_properties(test_player_combat_parity PROPERTIES TIMEOUT 300)
