# Parity: the original C game configuration (src/engine/core/config.c)
# against the Rust port in libengine_rs (rust/engine_core_config): defaults,
# clamping, merge, save, load of fuzzed INI files and reload by mtime. Every
# field, every saved byte and every logged warning must match.
engine_rs_add_parity_test(test_config_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/config_parity_test.c
    C_SOURCES ${ENGINE_RS_CORE_CONFIG_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_CORE_CONFIG_SYMBOLS})
set_tests_properties(test_config_parity PROPERTIES TIMEOUT 300)
