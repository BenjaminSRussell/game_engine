# Parity: the original C time system (src/engine/platform/time_system.c)
# against the Rust port in libengine_rs (rust/engine_platform_time_system).
# The driver defines clock_gettime itself, so both sides read the same
# scripted clock (forward steps, zero deltas, backward jumps, huge gaps);
# every return value and the whole TimeSystem must match bit for bit.
# Linux only: other platforms read QueryPerformanceCounter or
# mach_absolute_time, which the driver does not replace.
if(CMAKE_SYSTEM_NAME STREQUAL "Linux")
    engine_rs_add_parity_test(test_time_system_parity STRICT
        SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/time_system_parity_test.c
        C_SOURCES ${ENGINE_RS_PLATFORM_TIME_SYSTEM_C_REFERENCE_SOURCES}
        SYMBOLS ${ENGINE_RS_PLATFORM_TIME_SYSTEM_SYMBOLS})
    set_tests_properties(test_time_system_parity PROPERTIES TIMEOUT 300)
endif()
