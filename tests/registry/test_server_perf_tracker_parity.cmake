# Parity: the original C server performance tracker
# (src/engine/network/server_performance_tracker.c) against the Rust port in
# libengine_rs (rust/engine_net_perf): the same random operation sequences on
# each side. Every return value, tracker field, callback, printed report, CSV
# file and log line must match.
engine_rs_add_parity_test(test_server_perf_tracker_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/server_perf_tracker_parity_test.c
    C_SOURCES ${ENGINE_RS_NET_PERF_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_NET_PERF_SYMBOLS})
set_tests_properties(test_server_perf_tracker_parity PROPERTIES TIMEOUT 300)
