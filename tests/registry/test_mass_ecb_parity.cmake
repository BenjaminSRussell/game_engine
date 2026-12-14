# Parity: the original C mass command buffer (src/engine/ecs/mass_ecb.c)
# against the Rust port in libengine_rs (rust/engine_ecs/src/mass_ecb.rs):
# random command batches recorded, played back, cleared or dropped over two
# worlds that must stay identical.
engine_rs_add_parity_test(test_mass_ecb_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/mass_ecb_parity_test.c
    C_SOURCES ${ENGINE_RS_ECS_MASS_ECB_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_ECS_MASS_ECB_SYMBOLS})
set_tests_properties(test_mass_ecb_parity PROPERTIES TIMEOUT 300)
