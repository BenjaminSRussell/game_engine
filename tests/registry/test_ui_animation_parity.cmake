engine_rs_add_parity_test(test_ui_animation_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/ui_animation_parity_test.c
    C_SOURCES ${ENGINE_RS_UI_ANIMATION_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_UI_ANIMATION_SYMBOLS})
set_tests_properties(test_ui_animation_parity PROPERTIES TIMEOUT 300)
