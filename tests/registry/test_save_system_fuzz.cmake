# Seeded mutation fuzzer for the C save loader (fixed seed, short run).
add_executable(test_save_system_fuzz
    tests/fuzz/save_system_fuzz.c
    src/engine/gameplay/save_system.c
)
target_include_directories(test_save_system_fuzz PRIVATE
    ${CMAKE_SOURCE_DIR}/src/engine/include
    ${CMAKE_SOURCE_DIR}/src/engine
    ${CMAKE_SOURCE_DIR}/src
)
add_test(NAME test_save_system_fuzz COMMAND test_save_system_fuzz 1 300)
set_tests_properties(test_save_system_fuzz PROPERTIES TIMEOUT 120)
