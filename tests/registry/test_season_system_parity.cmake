engine_rs_add_parity_test(test_season_system_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/season_system_parity_test.c
    C_SOURCES ${ENGINE_RS_ENV_SEASON_SYSTEM_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_ENV_SEASON_SYSTEM_SYMBOLS})
set_tests_properties(test_season_system_parity PROPERTIES TIMEOUT 300)
