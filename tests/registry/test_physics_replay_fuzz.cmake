# Seeded mutation fuzzer for the deterministic replay loader (fixed seed, short run).
add_executable(test_physics_replay_fuzz
    tests/fuzz/physics_replay_fuzz.c
    src/engine/physics/replay/deterministic_replay.c
)
target_include_directories(test_physics_replay_fuzz PRIVATE
    ${CMAKE_SOURCE_DIR}/src/engine/include
    ${CMAKE_SOURCE_DIR}/src/engine/physics/replay
    ${CMAKE_SOURCE_DIR}/src/engine
    ${CMAKE_SOURCE_DIR}/src
)
add_test(NAME test_physics_replay_fuzz COMMAND test_physics_replay_fuzz 1 300)
set_tests_properties(test_physics_replay_fuzz PROPERTIES TIMEOUT 120)
