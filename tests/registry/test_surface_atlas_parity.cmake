engine_rs_add_parity_test(test_surface_atlas_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/surface_atlas_parity_test.c
    C_SOURCES ${ENGINE_RS_LIGHTING_SURFACE_ATLAS_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_LIGHTING_SURFACE_ATLAS_SYMBOLS})
set_tests_properties(test_surface_atlas_parity PROPERTIES TIMEOUT 300)
