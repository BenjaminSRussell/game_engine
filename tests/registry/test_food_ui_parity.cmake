engine_rs_add_parity_test(test_food_ui_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/food_ui_parity_test.c
    C_SOURCES ${ENGINE_RS_FOOD_UI_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_FOOD_UI_SYMBOLS})
set_tests_properties(test_food_ui_parity PROPERTIES TIMEOUT 300)
