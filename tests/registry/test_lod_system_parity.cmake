# Geometry LOD system: C reference (lod_system.c) vs the Rust port
# (rust/engine_geometry_lod_system). The driver stubs lod_generator.c
# (lod_generate_chain, lod_generate_chain_advanced, lod_chain_destroy) and
# records every call on both sides.
engine_rs_add_parity_test(test_lod_system_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/lod_system_parity_test.c
    C_SOURCES ${ENGINE_RS_GEOMETRY_LOD_SYSTEM_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_GEOMETRY_LOD_SYSTEM_SYMBOLS})
set_tests_properties(test_lod_system_parity PROPERTIES TIMEOUT 300)
