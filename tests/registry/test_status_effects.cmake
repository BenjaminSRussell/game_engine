# Issue #162: status_effects.c had no test coverage. add_engine_test links
# Engine, which does not build on main, so this compiles damage_system.c
# directly. status_effects.c moved to Rust (rust/engine_gameplay_status), so
# it comes from engine_rs.
add_executable(test_status_effects
    tests/unit/gameplay/status_effects_test.c
    src/engine/gameplay/combat/damage_system.c
)
target_include_directories(test_status_effects PRIVATE
    ${CMAKE_SOURCE_DIR}/src/engine/include
    ${CMAKE_SOURCE_DIR}/src/engine
    ${CMAKE_SOURCE_DIR}/src
)
target_link_libraries(test_status_effects PRIVATE engine_rs m)
add_test(NAME test_status_effects COMMAND test_status_effects)
set_tests_properties(test_status_effects PROPERTIES LABELS "rust")
