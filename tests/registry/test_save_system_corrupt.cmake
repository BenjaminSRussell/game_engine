# Corrupt and oversized save files through the C save system (gameplay/save_system.c).
add_executable(test_save_system_corrupt
    tests/save_system_corrupt_test.c
    src/engine/gameplay/save_system.c
)
target_include_directories(test_save_system_corrupt PRIVATE
    ${CMAKE_SOURCE_DIR}/src/engine/include
    ${CMAKE_SOURCE_DIR}/src/engine
    ${CMAKE_SOURCE_DIR}/src
)
target_link_libraries(test_save_system_corrupt PRIVATE m)
add_test(NAME test_save_system_corrupt COMMAND test_save_system_corrupt)
