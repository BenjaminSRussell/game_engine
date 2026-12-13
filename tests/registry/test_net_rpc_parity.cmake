# Parity: the original C packet serialisation and RPC system
# (src/engine/network/packet.c, src/engine/network/rpc_system.c) against the
# Rust port in libengine_rs on random packet and RPC operation sequences.
# Every return value, byte written, send, handler call and log line must match.
engine_rs_add_parity_test(test_net_rpc_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/net_rpc_parity_test.c
    C_SOURCES ${ENGINE_RS_NET_RPC_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_NET_RPC_SYMBOLS})
