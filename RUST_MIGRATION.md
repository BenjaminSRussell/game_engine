# Rust Migration Plan

## Current stack

The repository is a C voxel game engine with some Swift and Objective-C.

- About 3,600 `.c` and 2,500 `.h` files under `src/`, `include/`, `tests/` and `Vendor/`.
- 275 Swift files, 120 Objective-C `.m` files, plus Metal (`.metal`) and GLSL/frag/vert shaders.
- Build with CMake (`CMakeLists.txt`) and a top-level `Makefile`. `Package.swift` covers the Swift side.
- Subsystems include ECS, physics (XPBD), rendering (Metal/Vulkan), audio, networking and replication, PCG, and an editor.
- Many of the top-level `*.md` files are status and audit reports. Treat them as history, not spec.

## What converts to Rust, and why

Rust fits pure logic with clear inputs and outputs: data structures, graph algorithms, state
management and parsers. It also fits anything that must be memory-safe and easy to test in
isolation. Phase 1 ports the **entity hierarchy** (`src/ecs/entity_hierarchy.c`), a
self-contained parent/child forest with cycle detection and traversal.

Good candidates for later phases, in rough order:

1. ECS core and query/iteration helpers (`src/ecs/`), which need an ABI decision first.
2. PCG graph execution (`src/pcg/pcg_graph.c`), which is pure data flow.
3. Networking, replication and snapshot code (`src/networking`, `src/replication`, `src/state`).
4. Asset and data tooling (`tools/`, `remove_emojis.py` and other scripts), as CLIs.
5. Physics solvers (XPBD), once the engine's math types are settled.

## What stays, and why

- **Swift and Objective-C UI and platform glue** (`src/frontend`, `editor`, `Package.swift`): the
  UI is tied to AppKit/UIKit and Apple toolchains. Keep it.
- **Metal and Vulkan shaders and render-pass code**: keep the shader sources and the platform APIs
  they target.
- **Vendored third-party C code** (`Vendor/`): leave it alone. Replace it only when a Rust crate
  does the same job.
- **Asset files** (`assets/`, `.png`, `.ogg`, `.gltf`): these are data, not code.

## Phase 1 (this branch)

Delivered in `rust/`, an additive crate. No existing code was changed except `.gitignore` (adds `target/`).

- `game_entity_hierarchy` crate, dependencies: `thiserror`.
- `Hierarchy` type with `set_parent`, `parent`, `detach`, `has_parent`, `has_children`,
  `child_count`, `children`, `traverse` (depth-first, pre-order), `is_ancestor_of` and `root`.
- Behaviour mirrors the C module: IDs are `u64`, `0` is reserved, a parent holds at most 32
  children, and removal from a parent uses swap-remove so child order matches the C code.
- Intentional differences from the C module:
  - A `HashMap` replaces the fixed 4096-slot table indexed by `id % 4096`, which could map two
    live entities to one slot.
  - Mutations validate before changing state, so a rejected `set_parent` (cycle, self-parent,
    child limit) leaves the hierarchy unchanged. The C code could detach a child first and then
    fail.
  - Errors are returned as `Result<_, HierarchyError>`, not logged and ignored.

## How to build and test

```sh
cd rust
cargo build
cargo test
cargo clippy --all-targets
```

Toolchain: stable Rust (tested with 1.97). The C/CMake build is unchanged.

## Crate choices

| Need | Choice | Reason |
| --- | --- | --- |
| Error types | `thiserror` | Small, standard, no runtime cost |
| Storage | `std::collections::HashMap` | No dependency needed; keeps the API simple |

Later phases will likely need `glam` or `nalgebra` for math, `serde` for asset and scene formats,
`clap` for tools, `tokio` for networking, and `cbindgen`/`cxx` or `uniffi` for FFI back into the C
and Swift code.

## Risks

- **FFI boundary.** The C code calls into this module through `src/ecs/entity_hierarchy.h`. A
  Rust version will need an `extern "C"` shim and a header generated with `cbindgen`. Nothing in
  this branch changes the C ABI, so the existing callers still link against the C version.
- **Behaviour drift.** Fixing the collision bug and the partial-update bug means the Rust
  version is not a byte-for-byte copy. Any caller that depends on the old behaviour needs review.
- **Documentation drift.** Many repo docs claim features that the code does not contain. Do not
  treat those docs as the spec when porting; read the code.
- **Scope.** Porting the ECS core in one step would be large and risky. Port one module at a time
  behind a stable C header.
