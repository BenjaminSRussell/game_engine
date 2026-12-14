# src/engine/scripting/script_system.c against rust/engine_scripting_script_system.
# One process-wide command and variable table, so the driver runs each
# operation on the C side, then on the Rust side, and compares return values,
# captured stdout, logger calls and callbacks. Inputs whose C output depends on
# the C library (sscanf/printf edge cases) run only where the reference is glibc.
engine_rs_add_parity_test(test_script_system_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/script_system_parity_test.c
    C_SOURCES ${ENGINE_RS_SCRIPTING_SCRIPT_SYSTEM_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_SCRIPTING_SCRIPT_SYSTEM_SYMBOLS})
set_tests_properties(test_script_system_parity PROPERTIES TIMEOUT 300)
