# Parity: the original C content-sharing system
# (src/engine/network/content_sharing_system.c) against the Rust port in
# libengine_rs: the same random packages, files, ratings, comments, server
# requests (which fail without libcurl), auto-sync and statistics on each
# side, with the driver owning the engine clock and srand(). Every return
# value, stored record, callback, clock read and log line must match.
engine_rs_add_parity_test(test_content_sharing_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/content_sharing_parity_test.c
    C_SOURCES ${ENGINE_RS_NET_CONTENT_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_NET_CONTENT_SYMBOLS})
set_tests_properties(test_content_sharing_parity PROPERTIES TIMEOUT 600)
