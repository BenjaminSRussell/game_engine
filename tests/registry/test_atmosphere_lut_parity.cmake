# rust/engine_env_atmosphere_lut against the original atmosphere_lut.c, bit for
# bit. Both sides call the same real C scattering and parameterization code
# (the C_REFERENCE_SOURCES list carries those two files unrenamed). Off Apple
# only: on Apple simd_float3 is Apple's vector type and the crate exports
# nothing.
if(NOT APPLE)
    engine_rs_add_parity_test(test_atmosphere_lut_parity STRICT
        SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/atmosphere_lut_parity_test.c
        C_SOURCES ${ENGINE_RS_ENV_ATMOSPHERE_LUT_C_REFERENCE_SOURCES}
        SYMBOLS ${ENGINE_RS_ENV_ATMOSPHERE_LUT_SYMBOLS})
    set_tests_properties(test_atmosphere_lut_parity PROPERTIES TIMEOUT 600)
endif()
