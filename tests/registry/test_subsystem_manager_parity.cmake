# src/engine/core/initialization/private/subsystem_manager.c against
# rust/engine_core_subsystem_manager. The registry is one process-wide table
# with no reset, so the driver runs each seed in a fresh child process and,
# inside it, each operation on the C side then the Rust side, comparing the
# recorded logger, callback, return-value and lookup streams.
engine_rs_add_parity_test(test_subsystem_manager_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/subsystem_manager_parity_test.c
    C_SOURCES ${ENGINE_RS_CORE_SUBSYSTEM_MANAGER_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_CORE_SUBSYSTEM_MANAGER_SYMBOLS})
set_tests_properties(test_subsystem_manager_parity PROPERTIES TIMEOUT 300)
