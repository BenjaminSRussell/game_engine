# src/engine/scripting/visual_scripting.c against rust/engine_scripting_visual.
# The driver defines the unified allocator both sides call and redirects
# stdout/stderr to files in the working directory to compare the execution
# trace byte for byte.
engine_rs_add_parity_test(test_visual_scripting_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/visual_scripting_parity_test.c
    C_SOURCES ${ENGINE_RS_SCRIPTING_VISUAL_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_SCRIPTING_VISUAL_SYMBOLS})
set_tests_properties(test_visual_scripting_parity PROPERTIES TIMEOUT 300)
