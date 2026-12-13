# Parity: the original C status effects
# (src/engine/gameplay/combat/status_effects.c) against the Rust port in
# libengine_rs (rust/engine_gameplay_status): the same random operation
# sequences on each side, with the driver playing the damage system. Every
# return value, damage event, log line and statistic must match.
engine_rs_add_parity_test(test_status_effects_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/status_effects_parity_test.c
    C_SOURCES ${ENGINE_RS_GAMEPLAY_STATUS_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_GAMEPLAY_STATUS_SYMBOLS})
set_tests_properties(test_status_effects_parity PROPERTIES TIMEOUT 300)
