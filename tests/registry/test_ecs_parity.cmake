# Parity: the original C ECS (src/engine/ecs/ecs.c) against the Rust port in
# libengine_rs, on 200 random operation sequences of 1500 steps each. Return
# values, world state, queries, system callbacks, log messages and save files
# must all match exactly.
engine_rs_add_parity_test(test_ecs_parity
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/ecs_parity_test.c
    C_SOURCES ${ENGINE_RS_ECS_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_ECS_SYMBOLS})
