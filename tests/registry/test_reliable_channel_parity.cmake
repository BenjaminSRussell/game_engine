# Parity: the original C reliable channel
# (src/engine/network/transport/reliable_channel.c) against the Rust port in
# libengine_rs on 200 random operation sequences of 1500 steps over a lossy
# simulated network. Every return value, datagram, log line and channel field
# must match.
engine_rs_add_parity_test(test_reliable_channel_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/reliable_channel_parity_test.c
    C_SOURCES ${ENGINE_RS_NET_RELIABLE_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_NET_RELIABLE_SYMBOLS})
# sequence_diff in the C code computes (i32)b - (i32)a, which overflows once
# sequence numbers are 2^31 apart. -fwrapv gives it the wrapping result the
# Rust port computes.
target_compile_options(test_reliable_channel_parity_c_reference PRIVATE -fwrapv)
