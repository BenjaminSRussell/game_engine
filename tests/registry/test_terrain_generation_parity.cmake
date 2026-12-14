engine_rs_add_parity_test(test_terrain_generation_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/terrain_generation_parity_test.c
    C_SOURCES ${ENGINE_RS_ENV_TERRAIN_GENERATION_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_ENV_TERRAIN_GENERATION_SYMBOLS})
set_tests_properties(test_terrain_generation_parity PROPERTIES TIMEOUT 300)
