engine_rs_add_parity_test(test_surface_card_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/surface_card_parity_test.c
    C_SOURCES ${ENGINE_RS_LIGHTING_SURFACE_CARD_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_LIGHTING_SURFACE_CARD_SYMBOLS})
set_tests_properties(test_surface_card_parity PROPERTIES TIMEOUT 300)
