# Parity: the original C network manager (src/engine/network/network_manager.c)
# against the Rust port in libengine_rs (rust/engine_net_manager): the same
# random operation sequences over loopback on each side, with the driver's
# own sockets playing the clients and servers. Every return value, datagram
# sent, RPC handler call, replication state and log line must match.
#
# The manager calls the socket layer, packets, RPC and replication, and RPC
# and replication call back into the manager. So the C side is a whole C
# world: the C originals of all five files, renamed together, and the Rust
# side is all Rust. Neither side shares state (sockets' last error, the
# fragment id counter, the RPC registry, replication) with the other.
engine_rs_add_parity_test(test_net_manager_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/net_manager_parity_test.c
    C_SOURCES ${ENGINE_RS_NET_MANAGER_C_REFERENCE_SOURCES}
              ${ENGINE_RS_NET_SOCKET_C_REFERENCE_SOURCES}
              ${ENGINE_RS_NET_RPC_C_REFERENCE_SOURCES}
              ${ENGINE_RS_NET_SNAPSHOTS_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_NET_MANAGER_SYMBOLS} ${ENGINE_RS_NET_SOCKET_SYMBOLS}
            ${ENGINE_RS_NET_RPC_SYMBOLS} ${ENGINE_RS_NET_SNAPSHOTS_SYMBOLS})
# The driver's bind() forwards to the real one through dlsym.
target_link_libraries(test_net_manager_parity PRIVATE ${CMAKE_DL_LIBS})
set_tests_properties(test_net_manager_parity PROPERTIES TIMEOUT 600)
# macOS only: the C reference has to run without the SDK's default
# _FORTIFY_SOURCE. On failover, C's network_client_connect copies the stored
# user name onto itself (strncpy(g_network.current_username,
# g_network.current_username, ...), an overlapping copy). glibc lets that
# through, but macOS's checked __strncpy_chk traps on overlap (SIGTRAP, no
# message), so every seed with a failover died in the C reference. Plain
# strncpy copies the string onto itself, which is what the Rust port does.
if(APPLE)
    target_compile_options(test_net_manager_parity_c_reference PRIVATE
        -U_FORTIFY_SOURCE -D_FORTIFY_SOURCE=0)
endif()
