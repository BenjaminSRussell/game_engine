# Parity: the original C math (mat4_core.c, mat4_transform.c,
# mat4_projection.c, vec3_geometry.c, quat_core.c, built with
# -ffp-contract=off) against the Rust port in libengine_rs on the same
# 780,000 generated inputs. Every result must be bit-identical.
engine_rs_add_parity_test(test_math_parity_strict STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/math_parity_test.c
    C_SOURCES ${ENGINE_RS_MATH_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_MATH_SYMBOLS})
