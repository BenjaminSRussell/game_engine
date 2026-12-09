# Regression check: parse_function_signature leaves its fields NUL-terminated
# when a signature is longer than the field bounds. Includes doc_gen_impl.c
# directly (the DocFunction type is defined there).
add_executable(test_doc_signature_terminate
    tests/doc_signature_terminate_test.c
)
target_include_directories(test_doc_signature_terminate PRIVATE
    ${CMAKE_SOURCE_DIR}/src/engine/docs/generator
)
target_link_libraries(test_doc_signature_terminate PRIVATE m)
add_test(NAME test_doc_signature_terminate COMMAND test_doc_signature_terminate)
