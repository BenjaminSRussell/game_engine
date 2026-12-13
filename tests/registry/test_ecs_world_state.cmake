# Issue #184: ECS archetype count, world save/load and system destruction.
# Not add_engine_test: that macro links Engine, which does not build on
# origin/main. ecs.c moved to Rust, so this links engine_rs (rust/engine_ecs);
# the test file supplies the logger stub.
add_executable(test_ecs_world_state
    tests/unit/ecs/ecs_world_state_test.c
)
target_link_libraries(test_ecs_world_state PRIVATE engine_rs)
add_test(NAME test_ecs_world_state COMMAND test_ecs_world_state)
set_tests_properties(test_ecs_world_state PROPERTIES LABELS "rust")
