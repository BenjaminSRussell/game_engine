# src/engine/tools/analytics.c against rust/engine_tools_analytics. Each side
# keeps its own process-global tracker; the driver runs every operation on
# the C side, then the Rust side, and compares the recorded logger, clock
# (time is replaced by a scripted clock both sides read), return-value and
# metrics-probe streams.
engine_rs_add_parity_test(test_analytics_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/analytics_parity_test.c
    C_SOURCES ${ENGINE_RS_TOOLS_ANALYTICS_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_TOOLS_ANALYTICS_SYMBOLS})
set_tests_properties(test_analytics_parity PROPERTIES TIMEOUT 300)
