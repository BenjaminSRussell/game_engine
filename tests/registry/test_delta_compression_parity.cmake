# Parity: the original C delta compression
# (src/engine/network/replication/delta_compression.c) against the Rust port
# in libengine_rs on random bit-stream, compressor and quantization cases.
# Every result must be bit-identical.
engine_rs_add_parity_test(test_delta_compression_parity
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/delta_compression_parity_test.c
    C_SOURCES ${ENGINE_RS_NET_DELTA_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_NET_DELTA_SYMBOLS})
