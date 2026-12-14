# ui_layout_engine.c only calls the C allocator, printf, fmaxf and clock, so
# the reference needs no dependencies or stubs. The driver defines clock()
# itself (a deterministic fake both sides link to), captures stdout around
# every operation and compares the text.
engine_rs_add_parity_test(test_ui_layout_engine_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/ui_layout_engine_parity_test.c
    C_SOURCES ${ENGINE_RS_UI_LAYOUT_ENGINE_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_UI_LAYOUT_ENGINE_SYMBOLS})
set_tests_properties(test_ui_layout_engine_parity PROPERTIES TIMEOUT 300)
