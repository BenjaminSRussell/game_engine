// Constructor-style helpers the game code was written against: vec2(x, y),
// vec3(x, y, z), vec4(x, y, z, w). Function-like macros only expand when
// followed by '(', so the vec2/vec3/vec4 type names keep working.
#ifndef GAME_MATH_COMPAT_H
#define GAME_MATH_COMPAT_H

#include <math/vec2.h>
#include <math/vec3.h>
#include <math/vec4.h>

#ifndef vec2
#define vec2(x, y) vec2_create((x), (y))
#endif
#ifndef vec3
#define vec3(x, y, z) vec3_create((x), (y), (z))
#endif
#ifndef vec4
#define vec4(x, y, z, w) vec4_create((x), (y), (z), (w))
#endif

#endif // GAME_MATH_COMPAT_H
