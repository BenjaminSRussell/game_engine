# Parity: the original C math built with the compiler's default flags, as the
# engine built it, against the Rust port. On arm64 clang fuses multiply-adds by
# default and Rust does not, so this mode allows a 1e-2 relative difference and
# reports how many results were not bit-identical.
engine_rs_add_parity_test(test_math_parity_asbuilt
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/math_parity_test.c
    C_SOURCES ${ENGINE_RS_MATH_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_MATH_SYMBOLS})
