engine_rs_add_parity_test(test_svg_particle_system_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/svg_particle_system_parity_test.c
    C_SOURCES ${ENGINE_RS_EFFECTS_SVG_PARTICLE_SYSTEM_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_EFFECTS_SVG_PARTICLE_SYSTEM_SYMBOLS})
set_tests_properties(test_svg_particle_system_parity PROPERTIES TIMEOUT 300)
