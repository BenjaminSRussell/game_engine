# Seeded fuzzer for the RPC wire decoder (fixed seed, short run).
add_executable(test_rpc_process_fuzz
    tests/fuzz/rpc_process_fuzz.c
    src/engine/network/rpc_system.c
    src/engine/network/packet.c
)
target_include_directories(test_rpc_process_fuzz PRIVATE
    ${CMAKE_SOURCE_DIR}/src/engine/include
    ${CMAKE_SOURCE_DIR}/src/engine
    ${CMAKE_SOURCE_DIR}/src
)
add_test(NAME test_rpc_process_fuzz COMMAND test_rpc_process_fuzz 1 2000)
set_tests_properties(test_rpc_process_fuzz PROPERTIES TIMEOUT 120)
