# linear_algebra: moved to Rust

The engine no longer compiles these C files. Its vector, matrix and
quaternion functions now come from the Rust crate `rust/engine_math`, linked
into `Engine` as `libengine_rs` (see `cmake/rust.cmake`). The Rust functions
export the same names and signatures that `src/engine/include/math/*.h`
declare, so callers did not change.

| C file | Rust module |
|---|---|
| `matrices/mat4/mat4_core.c` | `rust/engine_math/src/mat4.rs` |
| `matrices/mat4/mat4_transform.c` | `rust/engine_math/src/mat4.rs` |
| `matrices/mat4/mat4_projection.c` | `rust/engine_math/src/mat4.rs` |
| `vectors/vec3/vec3_geometry.c` | `rust/engine_math/src/vec3.rs` |
| `quaternions/quat/quat_core.c` | `rust/engine_math/src/quat.rs` |

The `.c` files stay as the reference implementation for
`tests/parity/math_parity_test.c`, which builds them with renamed symbols and
checks that the Rust port returns the same bits on 780,000 generated inputs.
Change the Rust code, not these files. The headers (`*_ops.h`, `*_types.h`)
are still used by C callers.
