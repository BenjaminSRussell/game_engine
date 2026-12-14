# constraint_layout.c only calls the C allocator and printf, so the reference
# needs no dependencies or stubs. The driver captures stdout around the calls
# that print and compares the text.
engine_rs_add_parity_test(test_constraint_layout_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/constraint_layout_parity_test.c
    C_SOURCES ${ENGINE_RS_UI_CONSTRAINT_LAYOUT_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_UI_CONSTRAINT_LAYOUT_SYMBOLS})
set_tests_properties(test_constraint_layout_parity PROPERTIES TIMEOUT 300)
