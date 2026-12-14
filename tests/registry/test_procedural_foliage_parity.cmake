engine_rs_add_parity_test(test_procedural_foliage_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/procedural_foliage_parity_test.c
    C_SOURCES ${ENGINE_RS_ENV_PROCEDURAL_FOLIAGE_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_ENV_PROCEDURAL_FOLIAGE_SYMBOLS})
set_tests_properties(test_procedural_foliage_parity PROPERTIES TIMEOUT 300)
