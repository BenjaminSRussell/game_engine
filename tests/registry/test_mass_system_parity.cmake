# Parity: the original C mass system (src/engine/ecs/mass_system.c) against
# the Rust port in libengine_rs (rust/engine_ecs_mass_system), on 200 random
# operation sequences of 1500 steps each. Spawn ids and every transform
# (position, rotation, velocity, scale) must match bit for bit.
engine_rs_add_parity_test(test_mass_system_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/mass_system_parity_test.c
    C_SOURCES ${ENGINE_RS_ECS_MASS_SYSTEM_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_ECS_MASS_SYSTEM_SYMBOLS})
