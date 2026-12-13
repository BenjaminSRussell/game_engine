# Runnable smoke target: links the full Engine library and runs it headless for
# a few frames. Registered as a test so ctest launches it; CI also runs it
# directly (see .github/workflows/ci.yml).
add_executable(engine_headless tools/engine_headless/main.c)
target_link_libraries(engine_headless PRIVATE Engine m)
target_include_directories(engine_headless PRIVATE
    ${CMAKE_SOURCE_DIR}/src/engine/include
    ${CMAKE_SOURCE_DIR}/src/engine
    ${CMAKE_SOURCE_DIR}/src
)
add_test(NAME engine_headless COMMAND engine_headless 30)
