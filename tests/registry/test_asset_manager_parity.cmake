# src/engine/core/resource/asset_manager.c against
# rust/engine_core_asset_manager. The driver stubs and records the module's
# outside calls (logger, VFS) identically for both sides, forwards the
# instance registry calls to the real core/resource/asset_instance.c (which
# it #includes), and compares the event streams and the full manager state
# after every operation.
engine_rs_add_parity_test(test_asset_manager_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/asset_manager_parity_test.c
    C_SOURCES ${ENGINE_RS_CORE_ASSET_MANAGER_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_CORE_ASSET_MANAGER_SYMBOLS})
set_tests_properties(test_asset_manager_parity PROPERTIES TIMEOUT 300)
