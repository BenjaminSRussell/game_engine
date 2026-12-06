engine_rs_add_parity_test(test_item_db_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/item_db_parity_test.c
    C_SOURCES ${ENGINE_RS_INVENTORY_ITEM_DB_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_INVENTORY_ITEM_DB_SYMBOLS})
set_tests_properties(test_item_db_parity PROPERTIES TIMEOUT 300)
