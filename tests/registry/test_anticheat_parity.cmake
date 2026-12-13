# Parity: the original C anti-cheat
# (src/engine/network/security/authentication.c) against the Rust port in
# libengine_rs: the same random movement, combat, client, kick, ban and
# settings sequences on each side, NaN and infinite coordinates and limits
# included. Every return value, stat, ban state, clock read and log line
# must match.
engine_rs_add_parity_test(test_anticheat_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/anticheat_parity_test.c
    C_SOURCES ${ENGINE_RS_NET_ANTICHEAT_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_NET_ANTICHEAT_SYMBOLS})
set_tests_properties(test_anticheat_parity PROPERTIES TIMEOUT 300)
