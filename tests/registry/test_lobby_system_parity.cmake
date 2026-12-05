# Parity: the original C lobby system
# (src/engine/network/matchmaking/lobby_system.c) against the Rust port in
# libengine_rs: one LobbySystem per side driven through its method table
# with the same random operations, NULL and over-long strings, shutdown and
# re-init included. Every return value and every field of the system, its
# event queue, the local player and the lobby must match.
engine_rs_add_parity_test(test_lobby_system_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/lobby_system_parity_test.c
    C_SOURCES ${ENGINE_RS_NET_LOBBY_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_NET_LOBBY_SYMBOLS})
set_tests_properties(test_lobby_system_parity PROPERTIES TIMEOUT 300)
