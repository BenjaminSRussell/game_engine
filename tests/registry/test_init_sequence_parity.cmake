# src/engine/core/initialization/private/init_sequence.c against
# rust/engine_core_init_sequence. The driver stubs every function the sequence
# calls (logger, error recovery, platform, subsystem registry) and records
# each call with its config pointer and the running flag; per operation it runs
# the C side then the Rust side under the same stub behaviour (failures and
# re-entrant calls) and compares the two event streams.
engine_rs_add_parity_test(test_init_sequence_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/init_sequence_parity_test.c
    C_SOURCES ${ENGINE_RS_CORE_INIT_SEQUENCE_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_CORE_INIT_SEQUENCE_SYMBOLS})
set_tests_properties(test_init_sequence_parity PROPERTIES TIMEOUT 300)
