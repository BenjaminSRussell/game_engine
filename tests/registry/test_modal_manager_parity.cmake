engine_rs_add_parity_test(test_modal_manager_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/modal_manager_parity_test.c
    C_SOURCES ${ENGINE_RS_UI_MODAL_MANAGER_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_UI_MODAL_MANAGER_SYMBOLS})
set_tests_properties(test_modal_manager_parity PROPERTIES TIMEOUT 300)
