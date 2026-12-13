# Parity: the original C math built with the compiler's default flags, as the
# engine built it, against the Rust port, with a 1e-2 relative tolerance.
#
# On Linux (GCC, x86-64) the default flags do not fuse multiply-adds, so this
# gates like the strict test. Apple clang on arm64 fuses a*b+c into one FMA by
# default; Rust never does, and its choice of which expressions to fuse cannot
# be reproduced. Fused results differ in rounding, in overflow (inf vs NaN)
# and in the sign of near-zero values that pick branches, so on Apple this test
# only reports. test_math_parity_strict is the gate there.
if(APPLE)
    set(_math_parity_report_only REPORT_ONLY)
else()
    set(_math_parity_report_only "")
endif()
engine_rs_add_parity_test(test_math_parity_asbuilt ${_math_parity_report_only}
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/math_parity_test.c
    C_SOURCES ${ENGINE_RS_MATH_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_MATH_SYMBOLS})
