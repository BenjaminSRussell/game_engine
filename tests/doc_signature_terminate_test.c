/*
 * doc_signature_terminate_test.c
 * parse_function_signature copies the return type, name and signature with
 * strncpy and truncates them at 63, 127 and 511 bytes. strncpy writes no
 * terminator when it truncates, so a long signature left those fields without a
 * NUL. The test fills the struct with 0xAA first, so a missing terminator shows
 * up as a field with no NUL inside its bounds.
 */

#include "../src/engine/docs/generator/doc_gen_impl.c"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static void fail(const char *msg) {
    fprintf(stderr, "FAIL: %s\n", msg);
    exit(1);
}

static int terminated(const char *field, size_t size) {
    return memchr(field, '\0', size) != NULL;
}

int main(void) {
    char sig[800];
    DocFunction *f = malloc(sizeof *f);
    if (!f)
        fail("alloc");

    /* Return type 100 chars, name 200 chars, signature 603 chars: all over the bounds. */
    memset(sig, 'R', 100);
    sig[100] = ' ';
    memset(sig + 101, 'n', 200);
    sig[301] = '(';
    memset(sig + 302, 'a', 300);
    sig[602] = ')';
    sig[603] = '\0';

    memset(f, 0xAA, sizeof *f);
    if (!parse_function_signature(sig, f))
        fail("parse returned false");

    if (!terminated(f->return_type, sizeof f->return_type))
        fail("return_type has no terminator inside its bounds");
    if (!terminated(f->name, sizeof f->name))
        fail("name has no terminator inside its bounds");
    if (!terminated(f->signature, sizeof f->signature))
        fail("signature has no terminator inside its bounds");

    free(f);
    printf("doc signature terminate tests: ok\n");
    return 0;
}
