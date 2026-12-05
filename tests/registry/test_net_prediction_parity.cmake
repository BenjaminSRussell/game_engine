# Parity: the original C client prediction
# (src/engine/network/prediction/net_prediction_impl.c, built with
# -ffp-contract=off) against the Rust port in libengine_rs on 120 random
# operation sequences of 2500 steps. Every return value, log line and field
# of the prediction state must match bit for bit.
engine_rs_add_parity_test(test_net_prediction_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/net_prediction_parity_test.c
    C_SOURCES ${ENGINE_RS_NET_PREDICTION_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_NET_PREDICTION_SYMBOLS})
