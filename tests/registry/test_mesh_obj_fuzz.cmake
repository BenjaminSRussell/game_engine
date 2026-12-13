# Seeded fuzzer for the OBJ mesh loader (fixed seed, short run).
add_executable(test_mesh_obj_fuzz
    tests/fuzz/mesh_obj_fuzz.c
    src/engine/geometry/mesh/mesh_loader.c
    src/engine/geometry/mesh.c
)
target_include_directories(test_mesh_obj_fuzz PRIVATE
    ${CMAKE_SOURCE_DIR}/src/engine/include
    ${CMAKE_SOURCE_DIR}/src/engine/geometry
    ${CMAKE_SOURCE_DIR}/src/engine/geometry/mesh
    ${CMAKE_SOURCE_DIR}/src/engine
    ${CMAKE_SOURCE_DIR}/src
)
add_test(NAME test_mesh_obj_fuzz COMMAND test_mesh_obj_fuzz 1 300)
set_tests_properties(test_mesh_obj_fuzz PROPERTIES TIMEOUT 120)
