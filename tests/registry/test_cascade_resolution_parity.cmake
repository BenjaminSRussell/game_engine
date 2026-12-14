# Shadow-cascade resolution helpers: C reference (cascade_resolution.c) vs
# the Rust port (rust/engine_lighting_cascade_resolution).
engine_rs_add_parity_test(test_cascade_resolution_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/cascade_resolution_parity_test.c
    C_SOURCES ${ENGINE_RS_LIGHTING_CASCADE_RESOLUTION_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_LIGHTING_CASCADE_RESOLUTION_SYMBOLS})
set_tests_properties(test_cascade_resolution_parity PROPERTIES TIMEOUT 300)
