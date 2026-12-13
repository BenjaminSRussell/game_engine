if(TRUE)
# Unit tests for src/engine/rendering/animation/gpu_skinning.c (issue #211).
# Not add_engine_test: the unit is compiled directly. It reaches the GPU only
# through the GPUSkinningBackend table (gpu_skinning_backend.h), which the test
# fills with fakes. Logger/allocator headers resolve to small stand-ins in
# tests/gpu_skinning/stubs so the test needs no Engine link.
add_executable(test_gpu_skinning
    tests/gpu_skinning/gpu_skinning_test.c
    src/engine/rendering/animation/gpu_skinning.c
)
# BEFORE: the root's directory-level include dirs (src/engine/include, src/engine,
# src) would otherwise come first and shadow the stand-ins with the real headers.
target_include_directories(test_gpu_skinning BEFORE PRIVATE
    ${CMAKE_SOURCE_DIR}/tests/gpu_skinning/stubs
)
target_include_directories(test_gpu_skinning PRIVATE
    ${CMAKE_SOURCE_DIR}/src/engine/include
    ${CMAKE_SOURCE_DIR}/src/engine
    ${CMAKE_SOURCE_DIR}/src
)
target_link_libraries(test_gpu_skinning PRIVATE m)
add_test(NAME test_gpu_skinning COMMAND test_gpu_skinning)

endif()
