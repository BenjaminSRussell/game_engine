engine_rs_add_parity_test(test_mesh_primitives_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/mesh_primitives_parity_test.c
    C_SOURCES ${ENGINE_RS_GEOMETRY_MESH_PRIMITIVES_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_GEOMETRY_MESH_PRIMITIVES_SYMBOLS})
set_tests_properties(test_mesh_primitives_parity PROPERTIES TIMEOUT 300)
