# Parity: the original C secure storage
# (src/engine/network/security/encryption.c) against the Rust port in
# libengine_rs: the same random sequences of init/shutdown, encryption,
# decryption, password hashing and verification, salts, key rotation and
# stats on each side, with the driver owning time() and the engine clock.
# Every return value, output buffer, stat, clock read and log line must match.
engine_rs_add_parity_test(test_encryption_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/encryption_parity_test.c
    C_SOURCES ${ENGINE_RS_NET_ENCRYPTION_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_NET_ENCRYPTION_SYMBOLS})
set_tests_properties(test_encryption_parity PROPERTIES TIMEOUT 300)
