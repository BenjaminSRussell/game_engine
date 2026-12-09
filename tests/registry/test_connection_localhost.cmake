# Loopback client against a scripted peer: bad datagrams and disconnect.
add_executable(test_connection_localhost
    tests/connection_localhost_test.c
    src/engine/network/connection_manager.c
)
target_include_directories(test_connection_localhost PRIVATE
    ${CMAKE_SOURCE_DIR}/src/engine/include
    ${CMAKE_SOURCE_DIR}/src/engine
    ${CMAKE_SOURCE_DIR}/src
)
target_compile_definitions(test_connection_localhost PRIVATE _GNU_SOURCE)
target_link_libraries(test_connection_localhost PRIVATE Threads::Threads)
add_test(NAME test_connection_localhost COMMAND test_connection_localhost)
