# Seeded fuzzer for the packet decoder (fixed seed, short run).
add_executable(test_packet_decode_fuzz
    tests/fuzz/packet_decode_fuzz.c
    src/engine/network/packet.c
)
target_include_directories(test_packet_decode_fuzz PRIVATE
    ${CMAKE_SOURCE_DIR}/src/engine/include
    ${CMAKE_SOURCE_DIR}/src/engine
    ${CMAKE_SOURCE_DIR}/src
)
add_test(NAME test_packet_decode_fuzz COMMAND test_packet_decode_fuzz 1 2000)
set_tests_properties(test_packet_decode_fuzz PROPERTIES TIMEOUT 120)
