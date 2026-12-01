
# Issue #334. Time of day, weather, fog, clouds, precipitation, and lightning.
# Not add_engine_test: that macro links Engine, which does not build
# on origin/main (missing GLFW, then gpu_profiler.c:80).
add_executable(test_atmospheric_effects
    tests/atmospheric_effects_test.c
    src/engine/environment/atmosphere/atmospheric_effects.c
)
target_include_directories(test_atmospheric_effects PRIVATE
    ${CMAKE_SOURCE_DIR}/src/engine/environment/atmosphere
    ${CMAKE_SOURCE_DIR}/src/engine/include
    ${CMAKE_SOURCE_DIR}/src/engine
    ${CMAKE_SOURCE_DIR}/src
)
target_compile_definitions(test_atmospheric_effects PRIVATE _GNU_SOURCE)
if(NOT APPLE)
    target_include_directories(test_atmospheric_effects BEFORE PRIVATE
        ${CMAKE_SOURCE_DIR}/tests/compat
    )
endif()
target_link_libraries(test_atmospheric_effects PRIVATE m)
target_compile_options(test_atmospheric_effects PRIVATE
    -Werror=implicit-function-declaration
)
add_test(NAME test_atmospheric_effects COMMAND test_atmospheric_effects)
