# The solver calls the flexbox and grid layouts and the invalidation system,
# which stay in C. They are compiled into the reference objects un-renamed
# (none of them defines a renamed symbol), so the C solver and the Rust port
# call the same objects. The driver supplies get_time_nanos and
# unified_logger_log.
engine_rs_add_parity_test(test_layout_solver_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/layout_solver_parity_test.c
    C_SOURCES ${ENGINE_RS_UI_LAYOUT_SOLVER_C_REFERENCE_SOURCES}
              ${ENGINE_RS_UI_LAYOUT_SOLVER_C_DEPENDENCY_SOURCES}
    SYMBOLS ${ENGINE_RS_UI_LAYOUT_SOLVER_SYMBOLS})
set_tests_properties(test_layout_solver_parity PROPERTIES TIMEOUT 300)
