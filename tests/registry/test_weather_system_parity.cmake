# Parity: src/engine/scene/world_building/weather/weather_system.c (C reference)
# against rust/engine_world_weather_system. The driver defines
# unified_memory_free (UNIFIED_FREE in weather_manager_shutdown) and records it.
engine_rs_add_parity_test(test_weather_system_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/weather_system_parity_test.c
    C_SOURCES ${ENGINE_RS_WORLD_WEATHER_SYSTEM_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_WORLD_WEATHER_SYSTEM_SYMBOLS})
set_tests_properties(test_weather_system_parity PROPERTIES TIMEOUT 120)
