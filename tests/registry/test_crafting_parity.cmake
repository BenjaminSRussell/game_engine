engine_rs_add_parity_test(test_crafting_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/crafting_parity_test.c
    C_SOURCES ${ENGINE_RS_CRAFTING_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_CRAFTING_SYMBOLS})
set_tests_properties(test_crafting_parity PROPERTIES TIMEOUT 300)
