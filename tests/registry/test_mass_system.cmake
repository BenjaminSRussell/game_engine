# Issue #331: unit test for the mass system. mass_system.c moved to Rust
# (rust/engine_ecs_mass_system), so the test now runs against libengine_rs,
# which supplies the mass_system_* / mass_entity_* exports and the quaternion
# helpers. It still compiles directly, not against Engine, because Engine does
# not build on main.
add_executable(test_mass_system
    tests/unit/ecs/mass_system_test.c)
target_include_directories(test_mass_system PRIVATE
    ${CMAKE_SOURCE_DIR}/src/engine/include
    ${CMAKE_SOURCE_DIR}/src/engine
    ${CMAKE_SOURCE_DIR}/src)
target_link_libraries(test_mass_system PRIVATE engine_rs m)
add_test(NAME test_mass_system COMMAND test_mass_system)
set_tests_properties(test_mass_system PROPERTIES LABELS "rust")
