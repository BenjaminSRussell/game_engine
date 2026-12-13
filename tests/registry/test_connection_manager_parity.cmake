# Parity: the original C connection manager
# (src/engine/network/connection_manager.c) against the Rust port in
# libengine_rs: the same random operation sequences over loopback on each
# side, with crafted datagrams from the driver's own sockets and the
# driver's clock. Every return value, callback, info field, statistic,
# queued packet and datagram sent must match.
engine_rs_add_parity_test(test_connection_manager_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/connection_manager_parity_test.c
    C_SOURCES ${ENGINE_RS_NET_CONNECTION_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_NET_CONNECTION_SYMBOLS})
# The C reference uses pthread mutexes; the driver's sendto uses dlsym.
target_link_libraries(test_connection_manager_parity PRIVATE
    Threads::Threads ${CMAKE_DL_LIBS})
set_tests_properties(test_connection_manager_parity PROPERTIES TIMEOUT 600)
