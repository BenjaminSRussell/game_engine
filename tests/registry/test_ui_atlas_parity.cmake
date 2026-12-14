engine_rs_add_parity_test(test_ui_atlas_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/ui_atlas_parity_test.c
    C_SOURCES ${ENGINE_RS_UI_ATLAS_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_UI_ATLAS_SYMBOLS})
set_tests_properties(test_ui_atlas_parity PROPERTIES TIMEOUT 300)
