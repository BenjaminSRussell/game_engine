// string_format, kept in C: it is variadic, which stable Rust cannot define.
// The other helpers from string_utils.c are in rust/engine_core_string.
#include <core/string_utils.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>

char *string_format(const char *fmt, ...) {
  if (!fmt)
    return NULL;

  va_list args;
  va_start(args, fmt);

  u32 size = 256;
  char *buffer = (char *)malloc(size);

  while (buffer) {
    va_list args_copy;
    va_copy(args_copy, args);
    int needed = vsnprintf(buffer, size, fmt, args_copy);
    va_end(args_copy);

    if (needed < 0) { /* encoding or format error: the buffer is undefined */
      free(buffer);
      va_end(args);
      return NULL;
    }
    if (needed < (int)size)
      break;

    size = needed + 1;
    char *new_buffer = (char *)realloc(buffer, size);
    if (!new_buffer) {
      free(buffer);
      va_end(args);
      return NULL;
    }
    buffer = new_buffer;
  }

  va_end(args);
  return buffer;
}
