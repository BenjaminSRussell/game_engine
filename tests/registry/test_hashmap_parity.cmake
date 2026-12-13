engine_rs_add_parity_test(test_hashmap_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/hashmap_parity_test.c
    C_SOURCES ${ENGINE_RS_CORE_HASHMAP_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_CORE_HASHMAP_SYMBOLS})
set_tests_properties(test_hashmap_parity PROPERTIES TIMEOUT 300)
