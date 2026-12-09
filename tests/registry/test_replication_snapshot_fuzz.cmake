# Seeded fuzzer for the snapshot replication decoder (fixed seed, short run).
add_executable(test_replication_snapshot_fuzz
    tests/fuzz/replication_snapshot_fuzz.c
    src/engine/network/network_replication.c
)
target_include_directories(test_replication_snapshot_fuzz PRIVATE
    ${CMAKE_SOURCE_DIR}/src/engine/include
    ${CMAKE_SOURCE_DIR}/src/engine
    ${CMAKE_SOURCE_DIR}/src
)
add_test(NAME test_replication_snapshot_fuzz COMMAND test_replication_snapshot_fuzz 1 2000)
set_tests_properties(test_replication_snapshot_fuzz PROPERTIES TIMEOUT 120)
