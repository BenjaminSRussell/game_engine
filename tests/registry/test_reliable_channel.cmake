# Reliable-UDP send, in-order delivery, acks, and retransmission.
# Not add_engine_test: that macro links Engine, which does not build
# (missing GLFW, then gpu_profiler.c). reliable_channel.c moved to Rust
# (rust/engine_net_transport), so this links engine_rs. The test provides
# the clock, UDP send and logger the channel calls.
add_executable(test_reliable_channel
    tests/reliable_channel_test.c
)
target_include_directories(test_reliable_channel PRIVATE
    ${CMAKE_SOURCE_DIR}/src/engine/include
    ${CMAKE_SOURCE_DIR}/src/engine
    ${CMAKE_SOURCE_DIR}/src
)
target_link_libraries(test_reliable_channel PRIVATE engine_rs m)
add_test(NAME test_reliable_channel COMMAND test_reliable_channel)
set_tests_properties(test_reliable_channel PROPERTIES LABELS "rust")
