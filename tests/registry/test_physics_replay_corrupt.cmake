# Corrupt replay files through the deterministic replay loader (physics/replay).
add_executable(test_physics_replay_corrupt
    tests/physics_replay_corrupt_test.c
    src/engine/physics/replay/deterministic_replay.c
)
target_include_directories(test_physics_replay_corrupt PRIVATE
    ${CMAKE_SOURCE_DIR}/src/engine/include
    ${CMAKE_SOURCE_DIR}/src/engine/physics/replay
    ${CMAKE_SOURCE_DIR}/src/engine
    ${CMAKE_SOURCE_DIR}/src
)
add_test(NAME test_physics_replay_corrupt COMMAND test_physics_replay_corrupt)
set_tests_properties(test_physics_replay_corrupt PROPERTIES TIMEOUT 60)
