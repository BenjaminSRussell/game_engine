engine_rs_add_parity_test(test_rendering_mesh_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/rendering_mesh_parity_test.c
    C_SOURCES ${ENGINE_RS_RENDERING_MESH_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_RENDERING_MESH_SYMBOLS})
set_tests_properties(test_rendering_mesh_parity PROPERTIES TIMEOUT 300)
