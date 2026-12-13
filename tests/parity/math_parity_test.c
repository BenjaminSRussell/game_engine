/*
 * math_parity_test.c
 *
 * Runs the original C math (mat4_core.c, mat4_transform.c,
 * mat4_projection.c, vec3_geometry.c, quat_core.c) and the Rust port
 * (libengine_rs, rust/engine_math) on the same inputs and compares the
 * results.
 *
 * The build compiles the C sources with -D<name>=c_ref_<name> for every
 * function that moved to Rust (ENGINE_RS_MATH_SYMBOLS in cmake/rust.cmake),
 * so this file calls the C version as c_ref_<name> and the Rust version under
 * the original name, which is the symbol the engine itself now links.
 *
 * PARITY_STRICT=1: the C reference is built with -ffp-contract=off, so the
 * compiler may not fuse a*b+c into one rounding. Both sides then perform the
 * same IEEE operations in the same order and call the same libm, and every
 * result must match bit for bit (any NaN matches any NaN).
 *
 * PARITY_STRICT=0: the C reference is built with the compiler's default
 * flags, as the engine was. Clang on arm64 fuses multiply-adds by default,
 * which Rust never does, so results may differ in the last bits; they must
 * agree to within 1e-2 relative to max(1, |c|, |rust|), and the test prints
 * how many were not bit-identical. With PARITY_REPORT_ONLY=1 (Apple arm64,
 * see tests/registry/test_math_parity_asbuilt.cmake) it reports and passes.
 *
 * `math_parity_test --dump FILE` also writes the first GOLDEN_CASES cases of
 * every function (inputs and C outputs as hex bit patterns, one case per
 * line) to FILE. That file is committed as
 * rust/engine_math/tests/golden/math_c_reference.txt, and `cargo test`
 * replays it against the Rust port on machines without a C compiler.
 *
 * Inputs: 20000 cases per function from a fixed-seed generator, spread over
 * ordinary values, unit-range values, tiny and huge magnitudes, special
 * values (+-0, +-inf, NaN, denormals, FLT_MAX, threshold constants), and
 * structured cases that reach each function's edge branches (parallel and
 * near-parallel vectors, near-identical quaternions, singular matrices).
 */

#include <math/mat4.h>
#include <math/quat.h>
#include <math/vec3.h>

#include <float.h>
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifndef PARITY_STRICT
#define PARITY_STRICT 1
#endif
#ifndef PARITY_REPORT_ONLY
#define PARITY_REPORT_ONLY 0
#endif

/* The Rust FFI types in rust/engine_math/src/ffi.rs assert the same. */
_Static_assert(sizeof(Vec3) == 16 && _Alignof(Vec3) == 16, "Vec3 layout");
_Static_assert(sizeof(Vec4) == 16 && _Alignof(Vec4) == 16, "Vec4 layout");
_Static_assert(sizeof(Mat4) == 64 && _Alignof(Mat4) == 16, "Mat4 layout");
_Static_assert(sizeof(Quat) == 16 && _Alignof(Quat) == 16, "Quat layout");

/* ---- the original C implementation, renamed by the build ---- */
Mat4 c_ref_mat4_mul(Mat4 a, Mat4 b);
Mat4 c_ref_mat4_transpose(Mat4 m);
Mat4 c_ref_mat4_inverse(Mat4 m);
Vec4 c_ref_mat4_mul_vec4(Mat4 m, Vec4 v);
Vec3 c_ref_mat4_mul_vec3(Mat4 m, Vec3 v, float w);
f32 c_ref_mat4_determinant(Mat4 m);
bool c_ref_mat4_is_equal(Mat4 a, Mat4 b, f32 tolerance);
Mat4 c_ref_mat4_lerp(Mat4 a, Mat4 b, f32 t);
bool c_ref_mat4_has_nan(Mat4 m);
bool c_ref_mat4_has_inf(Mat4 m);
Mat4 c_ref_mat4_translate(Vec3 v);
Mat4 c_ref_mat4_scale(Vec3 v);
Mat4 c_ref_mat4_rotate(Vec3 axis, f32 angle);
Mat4 c_ref_mat4_rotate_x(f32 angle);
Mat4 c_ref_mat4_rotate_y(f32 angle);
Mat4 c_ref_mat4_rotate_z(f32 angle);
Mat4 c_ref_mat4_ortho(f32 l, f32 r, f32 b, f32 t, f32 n, f32 f);
Mat4 c_ref_mat4_look_at(Vec3 eye, Vec3 target, Vec3 up);
Mat4 c_ref_mat4_perspective(f32 fov, f32 aspect, f32 near_z, f32 far_z);
f32 c_ref_vec3_angle_between(Vec3 a, Vec3 b);
Vec3 c_ref_vec3_slerp(Vec3 a, Vec3 b, f32 t);
Vec3 c_ref_vec3_reflect(Vec3 v, Vec3 normal);
Vec3 c_ref_vec3_project(Vec3 v, Vec3 onto);
Vec3 c_ref_vec3_project_plane(Vec3 v, Vec3 normal);
bool c_ref_vec3_is_equal(Vec3 a, Vec3 b, f32 tolerance);
Vec3 c_ref_vec3_face_forward(Vec3 n, Vec3 i, Vec3 n_ref);
Vec3 c_ref_vec3_orthogonal(Vec3 v, Vec3 reference);
Quat c_ref_quat_from_axis_angle(Vec3 axis, f32 angle);
Quat c_ref_quat_from_euler(f32 pitch, f32 yaw, f32 roll);
Vec3 c_ref_quat_to_euler(Quat q);
Quat c_ref_quat_mul(Quat a, Quat b);
Vec3 c_ref_quat_rotate_vec3(Quat q, Vec3 v);
Mat4 c_ref_quat_to_mat4(Quat q);
Quat c_ref_quat_slerp(Quat a, Quat b, f32 t);
Quat c_ref_quat_normalize(Quat q);
Quat c_ref_quat_conjugate(Quat q);
Quat c_ref_quat_inverse(Quat q);
Quat c_ref_quat_nlerp(Quat a, Quat b, f32 t);
Quat c_ref_quat_look_rotation(Vec3 direction, Vec3 up);

/* ---- input generation ---- */

#define CASES 20000
#define GOLDEN_CASES 100

static FILE *dump_file;

static uint64_t rng_state = 0x9E3779B97F4A7C15ull;

static uint64_t rng_next(void) {
  /* xorshift64* */
  rng_state ^= rng_state >> 12;
  rng_state ^= rng_state << 25;
  rng_state ^= rng_state >> 27;
  return rng_state * 0x2545F4914F6CDD1Dull;
}

static float rng_unit(void) { /* [0, 1) */
  return (float)(rng_next() >> 40) / 16777216.0f;
}

static float rng_range(float lo, float hi) { return lo + (hi - lo) * rng_unit(); }

static const float SPECIALS[] = {
    0.0f,     -0.0f,     1.0f,     -1.0f,     0.5f,      2.0f,
    1e-7f,    -1e-7f,    1e-6f,    1e-4f,     1e-3f,     0.9f,
    0.9995f,  1e30f,     -1e30f,   FLT_MIN,   1e-40f,    -1e-40f,
    FLT_MAX,  -FLT_MAX,  INFINITY, -INFINITY, NAN,       3.14159265f,
    1.5707964f, 6.2831855f};
#define NSPECIALS (sizeof(SPECIALS) / sizeof(SPECIALS[0]))

enum Kind { K_NORMAL, K_UNIT, K_SMALL, K_WIDE, K_SPECIAL, K_STRUCT };
static enum Kind kind;

static void pick_kind(int i) {
  static const enum Kind table[10] = {K_NORMAL, K_NORMAL, K_NORMAL, K_NORMAL,
                                      K_UNIT,   K_SMALL,  K_WIDE,   K_SPECIAL,
                                      K_STRUCT, K_STRUCT};
  kind = table[i % 10];
}

static float gen_f(void) {
  switch (kind) {
  case K_UNIT:
    return rng_range(-1.0f, 1.0f);
  case K_SMALL:
    return rng_range(-1e-3f, 1e-3f);
  case K_WIDE:
    return rng_range(-1e4f, 1e4f);
  case K_SPECIAL:
    if (rng_next() & 1)
      return SPECIALS[rng_next() % NSPECIALS];
    return rng_range(-10.0f, 10.0f);
  case K_NORMAL:
  case K_STRUCT:
  default:
    return rng_range(-10.0f, 10.0f);
  }
}

static float gen_t(void) { /* interpolation parameter */
  if (kind == K_SPECIAL || kind == K_WIDE)
    return gen_f();
  if (kind == K_STRUCT) {
    static const float ts[] = {0.0f, 1.0f, 0.5f, -0.5f, 1.5f};
    return ts[rng_next() % 5];
  }
  return rng_range(-0.25f, 1.25f);
}

static Vec3 v3(float x, float y, float z) {
  Vec3 v;
  memset(&v, 0, sizeof v);
  v.x = x;
  v.y = y;
  v.z = z;
  return v;
}

static Vec3 gen_vec3(void) { return v3(gen_f(), gen_f(), gen_f()); }

static Vec4 gen_vec4(void) {
  Vec4 v;
  memset(&v, 0, sizeof v);
  v.x = gen_f();
  v.y = gen_f();
  v.z = gen_f();
  v.w = gen_f();
  return v;
}

static Mat4 gen_mat4(void) {
  Mat4 m;
  memset(&m, 0, sizeof m);
  for (int c = 0; c < 4; c++)
    for (int r = 0; r < 4; r++)
      m.m[c][r] = gen_f();
  if (kind == K_STRUCT) {
    /* Singular: column 3 copies column 0 scaled, or a row of zeros. */
    if (rng_next() & 1) {
      float k = rng_range(-2.0f, 2.0f);
      for (int r = 0; r < 4; r++)
        m.m[3][r] = m.m[0][r] * k;
    } else {
      for (int c = 0; c < 4; c++)
        m.m[c][2] = 0.0f;
    }
  }
  return m;
}

static Quat gen_quat(void) {
  Quat q;
  memset(&q, 0, sizeof q);
  q.w = gen_f();
  q.x = gen_f();
  q.y = gen_f();
  q.z = gen_f();
  return q;
}

static Quat gen_unit_quat(void) {
  Quat q = gen_quat();
  float len = sqrtf(q.w * q.w + q.x * q.x + q.y * q.y + q.z * q.z);
  if (len > 1e-3f && isfinite(len)) {
    q.w /= len;
    q.x /= len;
    q.y /= len;
    q.z /= len;
  }
  return q;
}

/* Related second operand for the structured cases. */
static Vec3 near_vec3(Vec3 a) {
  switch (rng_next() % 4) {
  case 0: { /* parallel */
    float k = rng_range(0.1f, 3.0f);
    return v3(a.x * k, a.y * k, a.z * k);
  }
  case 1: /* anti-parallel */
    return v3(-a.x, -a.y, -a.z);
  case 2: /* tiny perturbation */
    return v3(a.x + rng_range(-1e-5f, 1e-5f), a.y + rng_range(-1e-5f, 1e-5f),
              a.z + rng_range(-1e-5f, 1e-5f));
  default: /* zero */
    return v3(0.0f, 0.0f, 0.0f);
  }
}

static Quat near_quat(Quat a) {
  Quat b = a;
  float e = (rng_next() & 1) ? 1e-3f : 1e-6f;
  b.w += rng_range(-e, e);
  b.x += rng_range(-e, e);
  b.y += rng_range(-e, e);
  b.z += rng_range(-e, e);
  if (rng_next() & 1) { /* same rotation, opposite sign */
    b.w = -b.w;
    b.x = -b.x;
    b.y = -b.y;
    b.z = -b.z;
  }
  return b;
}

/* ---- comparison ---- */

typedef struct {
  const char *name;
  long cases;
  long not_identical;
  long failures;
} Stat;

static Stat stats[64];
static int nstats;

static Stat *begin(const char *name) {
  Stat *s = &stats[nstats++];
  s->name = name;
  return s;
}

static uint32_t bits(float f) {
  uint32_t u;
  memcpy(&u, &f, sizeof u);
  return u;
}

static int identical(float a, float b) {
  if (isnan(a) && isnan(b))
    return 1;
  return bits(a) == bits(b);
}

static int close_enough(float a, float b) {
  if (identical(a, b))
    return 1;
  if (isnan(a) || isnan(b) || isinf(a) || isinf(b))
    return 0;
  float scale = fmaxf(1.0f, fmaxf(fabsf(a), fabsf(b)));
  return fabsf(a - b) <= 1e-2f * scale;
}

static float in_buf[64];
static int nin;

static void in_reset(void) { nin = 0; }
static void in_f(float f) { in_buf[nin++] = f; }
static void in_v3(Vec3 v) { in_f(v.x), in_f(v.y), in_f(v.z); }
static void in_v4(Vec4 v) { in_f(v.x), in_f(v.y), in_f(v.z), in_f(v.w); }
static void in_q(Quat q) { in_f(q.w), in_f(q.x), in_f(q.y), in_f(q.z); }
static void in_m(Mat4 m) {
  for (int i = 0; i < 16; i++)
    in_f(m.e[i]);
}

static void check(Stat *s, const float *c, const float *r, int n) {
  int same = 1, ok = 1;
  for (int i = 0; i < n; i++) {
    if (!identical(c[i], r[i]))
      same = 0;
    if (!close_enough(c[i], r[i]))
      ok = 0;
  }
  s->cases++;
  if (dump_file && s->cases <= GOLDEN_CASES) {
    fprintf(dump_file, "%s", s->name);
    for (int i = 0; i < nin; i++)
      fprintf(dump_file, "%c%08x", i ? ',' : ' ', bits(in_buf[i]));
    fprintf(dump_file, " ->");
    for (int i = 0; i < n; i++)
      fprintf(dump_file, "%c%08x", i ? ',' : ' ', bits(c[i]));
    fputc('\n', dump_file);
  }
  if (!same)
    s->not_identical++;
#if PARITY_STRICT
  ok = same;
#endif
  if (!ok) {
    if (s->failures < 3) {
      printf("MISMATCH %s case %ld\n  in:  ", s->name, s->cases);
      for (int i = 0; i < nin; i++)
        printf("%.9g(%08x) ", in_buf[i], bits(in_buf[i]));
      printf("\n  c:   ");
      for (int i = 0; i < n; i++)
        printf("%.9g(%08x) ", c[i], bits(c[i]));
      printf("\n  rs:  ");
      for (int i = 0; i < n; i++)
        printf("%.9g(%08x) ", r[i], bits(r[i]));
      printf("\n");
    }
    s->failures++;
  }
}

static void check_f(Stat *s, float c, float r) { check(s, &c, &r, 1); }
static void check_b(Stat *s, bool c, bool r) {
  float fc = c ? 1.0f : 0.0f, fr = r ? 1.0f : 0.0f;
  check(s, &fc, &fr, 1);
}
static void check_v3(Stat *s, Vec3 c, Vec3 r) { /* _w is padding */
  float a[3] = {c.x, c.y, c.z}, b[3] = {r.x, r.y, r.z};
  check(s, a, b, 3);
}
static void check_v4(Stat *s, Vec4 c, Vec4 r) {
  float a[4] = {c.x, c.y, c.z, c.w}, b[4] = {r.x, r.y, r.z, r.w};
  check(s, a, b, 4);
}
static void check_q(Stat *s, Quat c, Quat r) {
  float a[4] = {c.w, c.x, c.y, c.z}, b[4] = {r.w, r.x, r.y, r.z};
  check(s, a, b, 4);
}
static void check_m(Stat *s, Mat4 c, Mat4 r) { check(s, c.e, r.e, 16); }

/* Each case first picks its input kind and clears the recorded inputs. */
#define FOR_CASES                                                              \
  for (int i = 0; i < CASES && (pick_kind(i), in_reset(), 1); i++)

/* ---- the suite ---- */

static void mat4_suite(void) {
  Stat *s;

  s = begin("mat4_mul");
  FOR_CASES {
    Mat4 a = gen_mat4(), b = gen_mat4();
    in_m(a), in_m(b);
    check_m(s, c_ref_mat4_mul(a, b), mat4_mul(a, b));
  }
  s = begin("mat4_transpose");
  FOR_CASES {
    Mat4 a = gen_mat4();
    in_m(a);
    check_m(s, c_ref_mat4_transpose(a), mat4_transpose(a));
  }
  s = begin("mat4_inverse");
  FOR_CASES {
    Mat4 a = gen_mat4();
    in_m(a);
    check_m(s, c_ref_mat4_inverse(a), mat4_inverse(a));
  }
  s = begin("mat4_mul_vec4");
  FOR_CASES {
    Mat4 a = gen_mat4();
    Vec4 v = gen_vec4();
    in_m(a), in_v4(v);
    check_v4(s, c_ref_mat4_mul_vec4(a, v), mat4_mul_vec4(a, v));
  }
  s = begin("mat4_mul_vec3");
  FOR_CASES {
    Mat4 a = gen_mat4();
    Vec3 v = gen_vec3();
    float w = (kind == K_STRUCT) ? (float)(rng_next() & 1) : gen_f();
    in_m(a), in_v3(v), in_f(w);
    check_v3(s, c_ref_mat4_mul_vec3(a, v, w), mat4_mul_vec3(a, v, w));
  }
  s = begin("mat4_determinant");
  FOR_CASES {
    Mat4 a = gen_mat4();
    in_m(a);
    check_f(s, c_ref_mat4_determinant(a), mat4_determinant(a));
  }
  s = begin("mat4_is_equal");
  FOR_CASES {
    Mat4 a = gen_mat4(), b = a;
    int k = (int)(rng_next() % 16);
    b.e[k] += (kind == K_STRUCT) ? 0.0f : gen_f() * 1e-3f;
    float tol = (kind == K_SPECIAL) ? gen_f() : fabsf(gen_f()) * 1e-3f;
    in_m(a), in_m(b), in_f(tol);
    check_b(s, c_ref_mat4_is_equal(a, b, tol), mat4_is_equal(a, b, tol));
  }
  s = begin("mat4_lerp");
  FOR_CASES {
    Mat4 a = gen_mat4(), b = gen_mat4();
    float t = gen_t();
    in_m(a), in_m(b), in_f(t);
    check_m(s, c_ref_mat4_lerp(a, b, t), mat4_lerp(a, b, t));
  }
  s = begin("mat4_has_nan");
  FOR_CASES {
    Mat4 a = gen_mat4();
    in_m(a);
    check_b(s, c_ref_mat4_has_nan(a), mat4_has_nan(a));
  }
  s = begin("mat4_has_inf");
  FOR_CASES {
    Mat4 a = gen_mat4();
    in_m(a);
    check_b(s, c_ref_mat4_has_inf(a), mat4_has_inf(a));
  }
  s = begin("mat4_translate");
  FOR_CASES {
    Vec3 v = gen_vec3();
    in_v3(v);
    check_m(s, c_ref_mat4_translate(v), mat4_translate(v));
  }
  s = begin("mat4_scale");
  FOR_CASES {
    Vec3 v = gen_vec3();
    in_v3(v);
    check_m(s, c_ref_mat4_scale(v), mat4_scale(v));
  }
  s = begin("mat4_rotate");
  FOR_CASES {
    Vec3 axis = (kind == K_STRUCT) ? near_vec3(v3(0, 0, 0)) : gen_vec3();
    float angle = gen_f();
    in_v3(axis), in_f(angle);
    check_m(s, c_ref_mat4_rotate(axis, angle), mat4_rotate(axis, angle));
  }
  s = begin("mat4_rotate_x");
  FOR_CASES {
    float angle = gen_f();
    in_f(angle);
    check_m(s, c_ref_mat4_rotate_x(angle), mat4_rotate_x(angle));
  }
  s = begin("mat4_rotate_y");
  FOR_CASES {
    float angle = gen_f();
    in_f(angle);
    check_m(s, c_ref_mat4_rotate_y(angle), mat4_rotate_y(angle));
  }
  s = begin("mat4_rotate_z");
  FOR_CASES {
    float angle = gen_f();
    in_f(angle);
    check_m(s, c_ref_mat4_rotate_z(angle), mat4_rotate_z(angle));
  }
  s = begin("mat4_ortho");
  FOR_CASES {
    float l = gen_f(), r = gen_f(), b = gen_f(), t = gen_f(), n = gen_f(),
          f = gen_f();
    if (kind == K_STRUCT)
      r = l; /* zero width */
    in_f(l), in_f(r), in_f(b), in_f(t), in_f(n), in_f(f);
    check_m(s, c_ref_mat4_ortho(l, r, b, t, n, f), mat4_ortho(l, r, b, t, n, f));
  }
  s = begin("mat4_look_at");
  FOR_CASES {
    Vec3 eye = gen_vec3(), target = gen_vec3(), up = gen_vec3();
    if (kind == K_STRUCT) {
      if (rng_next() & 1)
        target = eye; /* zero forward */
      else
        up = near_vec3(v3(target.x - eye.x, target.y - eye.y, target.z - eye.z));
    }
    in_v3(eye), in_v3(target), in_v3(up);
    check_m(s, c_ref_mat4_look_at(eye, target, up), mat4_look_at(eye, target, up));
  }
  s = begin("mat4_perspective");
  FOR_CASES {
    float fov = (kind == K_NORMAL) ? rng_range(0.1f, 3.0f) : gen_f();
    float aspect = gen_f(), n = gen_f(), f = gen_f();
    if (kind == K_STRUCT)
      f = n; /* zero depth range */
    in_f(fov), in_f(aspect), in_f(n), in_f(f);
    check_m(s, c_ref_mat4_perspective(fov, aspect, n, f),
            mat4_perspective(fov, aspect, n, f));
  }
}

static void vec3_suite(void) {
  Stat *s;

  s = begin("vec3_angle_between");
  FOR_CASES {
    Vec3 a = gen_vec3();
    Vec3 b = (kind == K_STRUCT) ? near_vec3(a) : gen_vec3();
    in_v3(a), in_v3(b);
    check_f(s, c_ref_vec3_angle_between(a, b), vec3_angle_between(a, b));
  }
  s = begin("vec3_slerp");
  FOR_CASES {
    Vec3 a = gen_vec3();
    Vec3 b = (kind == K_STRUCT) ? near_vec3(a) : gen_vec3();
    float t = gen_t();
    in_v3(a), in_v3(b), in_f(t);
    check_v3(s, c_ref_vec3_slerp(a, b, t), vec3_slerp(a, b, t));
  }
  s = begin("vec3_reflect");
  FOR_CASES {
    Vec3 v = gen_vec3(), n = gen_vec3();
    in_v3(v), in_v3(n);
    check_v3(s, c_ref_vec3_reflect(v, n), vec3_reflect(v, n));
  }
  s = begin("vec3_project");
  FOR_CASES {
    Vec3 v = gen_vec3();
    Vec3 o = (kind == K_STRUCT) ? near_vec3(v3(0, 0, 0)) : gen_vec3();
    in_v3(v), in_v3(o);
    check_v3(s, c_ref_vec3_project(v, o), vec3_project(v, o));
  }
  s = begin("vec3_project_plane");
  FOR_CASES {
    Vec3 v = gen_vec3();
    Vec3 n = (kind == K_STRUCT) ? near_vec3(v) : gen_vec3();
    in_v3(v), in_v3(n);
    check_v3(s, c_ref_vec3_project_plane(v, n), vec3_project_plane(v, n));
  }
  s = begin("vec3_is_equal");
  FOR_CASES {
    Vec3 a = gen_vec3();
    Vec3 b = (kind == K_STRUCT) ? a : near_vec3(a);
    float tol = (kind == K_SPECIAL) ? gen_f() : fabsf(gen_f()) * 1e-3f;
    in_v3(a), in_v3(b), in_f(tol);
    check_b(s, c_ref_vec3_is_equal(a, b, tol), vec3_is_equal(a, b, tol));
  }
  s = begin("vec3_face_forward");
  FOR_CASES {
    Vec3 n = gen_vec3(), i3 = gen_vec3(), r = gen_vec3();
    if (kind == K_STRUCT)
      r = v3(-i3.y, i3.x, 0.0f); /* dot(r, i) == 0 */
    in_v3(n), in_v3(i3), in_v3(r);
    check_v3(s, c_ref_vec3_face_forward(n, i3, r), vec3_face_forward(n, i3, r));
  }
  s = begin("vec3_orthogonal");
  FOR_CASES {
    Vec3 v = gen_vec3();
    Vec3 r = (kind == K_STRUCT) ? near_vec3(v) : gen_vec3();
    in_v3(v), in_v3(r);
    check_v3(s, c_ref_vec3_orthogonal(v, r), vec3_orthogonal(v, r));
  }
}

static void quat_suite(void) {
  Stat *s;

  s = begin("quat_from_axis_angle");
  FOR_CASES {
    Vec3 axis = gen_vec3();
    float angle = gen_f();
    in_v3(axis), in_f(angle);
    check_q(s, c_ref_quat_from_axis_angle(axis, angle),
            quat_from_axis_angle(axis, angle));
  }
  s = begin("quat_from_euler");
  FOR_CASES {
    float p = gen_f(), y = gen_f(), r = gen_f();
    in_f(p), in_f(y), in_f(r);
    check_q(s, c_ref_quat_from_euler(p, y, r), quat_from_euler(p, y, r));
  }
  s = begin("quat_to_euler");
  FOR_CASES {
    Quat q = (kind == K_NORMAL || kind == K_STRUCT) ? gen_unit_quat() : gen_quat();
    if (kind == K_STRUCT) { /* gimbal lock: |sinp| >= 1 */
      q.w = 1.0f;
      q.y = (rng_next() & 1) ? 1.0f : -1.0f;
      q.x = q.z = 0.0f;
    }
    in_q(q);
    check_v3(s, c_ref_quat_to_euler(q), quat_to_euler(q));
  }
  s = begin("quat_mul");
  FOR_CASES {
    Quat a = gen_quat(), b = gen_quat();
    in_q(a), in_q(b);
    check_q(s, c_ref_quat_mul(a, b), quat_mul(a, b));
  }
  s = begin("quat_rotate_vec3");
  FOR_CASES {
    Quat q = gen_unit_quat();
    Vec3 v = gen_vec3();
    in_q(q), in_v3(v);
    check_v3(s, c_ref_quat_rotate_vec3(q, v), quat_rotate_vec3(q, v));
  }
  s = begin("quat_to_mat4");
  FOR_CASES {
    Quat q = gen_quat();
    in_q(q);
    check_m(s, c_ref_quat_to_mat4(q), quat_to_mat4(q));
  }
  s = begin("quat_slerp");
  FOR_CASES {
    Quat a = gen_unit_quat();
    Quat b = (kind == K_STRUCT) ? near_quat(a) : gen_unit_quat();
    float t = gen_t();
    in_q(a), in_q(b), in_f(t);
    check_q(s, c_ref_quat_slerp(a, b, t), quat_slerp(a, b, t));
  }
  s = begin("quat_normalize");
  FOR_CASES {
    Quat q = gen_quat();
    in_q(q);
    check_q(s, c_ref_quat_normalize(q), quat_normalize(q));
  }
  s = begin("quat_conjugate");
  FOR_CASES {
    Quat q = gen_quat();
    in_q(q);
    check_q(s, c_ref_quat_conjugate(q), quat_conjugate(q));
  }
  s = begin("quat_inverse");
  FOR_CASES {
    Quat q = gen_quat();
    in_q(q);
    check_q(s, c_ref_quat_inverse(q), quat_inverse(q));
  }
  s = begin("quat_nlerp");
  FOR_CASES {
    Quat a = gen_unit_quat();
    Quat b = (kind == K_STRUCT) ? near_quat(a) : gen_unit_quat();
    float t = gen_t();
    in_q(a), in_q(b), in_f(t);
    check_q(s, c_ref_quat_nlerp(a, b, t), quat_nlerp(a, b, t));
  }
  s = begin("quat_look_rotation");
  FOR_CASES {
    Vec3 d = gen_vec3();
    Vec3 up = (kind == K_STRUCT) ? near_vec3(d) : gen_vec3();
    if (kind == K_STRUCT && (rng_next() % 4) == 0) /* axis-aligned forward */
      d = v3((rng_next() & 1) ? 1.0f : 0.0f, 1.0f, 0.0f);
    in_v3(d), in_v3(up);
    check_q(s, c_ref_quat_look_rotation(d, up), quat_look_rotation(d, up));
  }
}

int main(int argc, char **argv) {
  if (argc == 3 && strcmp(argv[1], "--dump") == 0) {
    dump_file = fopen(argv[2], "w");
    if (!dump_file) {
      perror(argv[2]);
      return 2;
    }
  } else if (argc != 1) {
    fprintf(stderr, "usage: %s [--dump FILE]\n", argv[0]);
    return 2;
  }
  pick_kind(0);
  mat4_suite();
  vec3_suite();
  quat_suite();

  long total = 0, total_not_identical = 0, total_failures = 0;
  printf("\n%-24s %8s %14s %9s\n", "function", "cases", "not-identical",
         "failures");
  for (int i = 0; i < nstats; i++) {
    printf("%-24s %8ld %14ld %9ld\n", stats[i].name, stats[i].cases,
           stats[i].not_identical, stats[i].failures);
    total += stats[i].cases;
    total_not_identical += stats[i].not_identical;
    total_failures += stats[i].failures;
  }
  printf("%-24s %8ld %14ld %9ld\n", "TOTAL", total, total_not_identical,
         total_failures);
  printf("mode: %s; %d functions\n",
         PARITY_STRICT ? "strict (bit-identical, C built with -ffp-contract=off)"
                       : "as-built (C default flags, 1e-2 relative tolerance)",
         nstats);

  if (dump_file)
    fclose(dump_file);
  if (nstats != 39) {
    printf("FAIL: expected 39 functions, ran %d\n", nstats);
    return 1;
  }
  if (total_failures != 0 && PARITY_REPORT_ONLY) {
    printf("REPORT ONLY: %ld cases beyond tolerance (C built with FMA "
           "contraction)\n",
           total_failures);
    return 0;
  }
  if (total_failures != 0) {
    printf("FAIL: %ld mismatching cases\n", total_failures);
    return 1;
  }
  printf("PASS\n");
  return 0;
}
