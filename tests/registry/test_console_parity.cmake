# src/engine/scripting/console.c against rust/engine_scripting_console, in the
# Engine configuration (no ENABLE_IMGUI / no `imgui` feature). The cimgui
# render path is compared separately (lane proof) with -DCONSOLE_PARITY_IMGUI and the crate's
# `imgui` feature; engine_rs is built without it.
engine_rs_add_parity_test(test_console_parity
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/console_parity_test.c
    C_SOURCES ${ENGINE_RS_SCRIPTING_CONSOLE_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_SCRIPTING_CONSOLE_SYMBOLS})
set_tests_properties(test_console_parity PROPERTIES TIMEOUT 300)
