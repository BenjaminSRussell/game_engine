# Anti-cheat movement, combat, kick, and ban checks.
# Not add_engine_test: that macro links Engine and
# tests/unit/test_framework_unified.c, which is missing. Engine does not
# build on origin/main (missing GLFW, then gpu_profiler.c).
# authentication.c moved to Rust (rust/engine_net_anticheat), so this links
# engine_rs. The test stubs the logger and the engine clock.
add_executable(test_authentication
    tests/authentication_test.c
)
target_include_directories(test_authentication PRIVATE
    ${CMAKE_SOURCE_DIR}/src/engine/include
    ${CMAKE_SOURCE_DIR}/src/engine
    ${CMAKE_SOURCE_DIR}/src
)
target_link_libraries(test_authentication PRIVATE engine_rs m)
add_test(NAME test_authentication COMMAND test_authentication)
set_tests_properties(test_authentication PROPERTIES LABELS "rust")
