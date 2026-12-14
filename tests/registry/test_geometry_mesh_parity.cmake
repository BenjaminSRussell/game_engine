engine_rs_add_parity_test(test_geometry_mesh_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/geometry_mesh_parity_test.c
    C_SOURCES ${ENGINE_RS_GEOMETRY_MESH_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_GEOMETRY_MESH_SYMBOLS})
set_tests_properties(test_geometry_mesh_parity PROPERTIES TIMEOUT 300)
