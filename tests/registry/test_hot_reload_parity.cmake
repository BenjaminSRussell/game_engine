# src/engine/core/hot_reload.c against rust/engine_core_hot_reload. The driver
# defines stat, dlopen, dlclose, dlsym, dlerror, usleep and the logger itself,
# so both sides see the same scripted file system and loader; each operation
# runs on the C side, then the Rust side, and the recorded call streams,
# return values and module fields are compared. Needs <dlfcn.h>, so not on
# Windows (hot_reload.c itself does not build there).
if(NOT WIN32)
    engine_rs_add_parity_test(test_hot_reload_parity STRICT
        SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/hot_reload_parity_test.c
        C_SOURCES ${ENGINE_RS_CORE_HOT_RELOAD_C_REFERENCE_SOURCES}
        SYMBOLS ${ENGINE_RS_CORE_HOT_RELOAD_SYMBOLS})
    set_tests_properties(test_hot_reload_parity PROPERTIES TIMEOUT 300)
endif()
