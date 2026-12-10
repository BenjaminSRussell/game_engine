# FINISH.md: game_engine finish line

Generated 2026-12-09 from `gh pr list --state open` (71 open PRs). Owner merges; sessions never merge.

## Open PRs in merge order

Each PR merges after its base. Items with base `main` are independent and can merge in any order relative to each other.

| # | PR | base | branch | title | draft |
|---|---|---|---|---|---|
| 1 | #533 | main | rust/math | Rust conversion 1/n: move the math module to Rust with a C/Rust parity test | yes |
| 2 | #534 | rust/math | rust/ecs | Rust conversion 2/n: ECS world (ecs.c) to Rust with C/Rust parity test | yes |
| 3 | #535 | main | launch/runnable-game | Make the engine build and launch on Linux and macOS (CI-proven) |  |
| 4 | #536 | rust/ecs | rust/net-delta | Rust conversion 3/n: network delta compression to Rust with C/Rust parity test | yes |
| 5 | #537 | rust/net-delta | rust/net-replication | Rust conversion 4/n: network entity replication to Rust with C/Rust parity test | yes |
| 6 | #538 | launch/runnable-game | launch/real-game | Real game launches headless in CI (BlockGameApp, physics demos, 3 tests) |  |
| 7 | #539 | rust/net-replication | rust/net-reliable | Rust port 5/n: reliable UDP channel (engine_net_transport) with C/Rust parity | yes |
| 8 | #540 | rust/net-reliable | rust/net-prediction | Rust port 6/n: client prediction (engine_net_prediction) with C/Rust parity | yes |
| 9 | #541 | rust/net-prediction | rust/net-rpc | Rust port 7/n: packet serialisation and RPC system (engine_net_rpc) with C/Rust parity | yes |
| 10 | #542 | rust/net-rpc | rust/net-tcp | Rust port 8/n: TCP socket wrapper (engine_net_tcp) with C/Rust parity |  |
| 11 | #543 | rust/net-tcp | rust/net-protocol | Rust port 9/n: network protocol layer (engine_net_protocol) with C/Rust parity |  |
| 12 | #544 | rust/net-protocol | rust/net-encryption | Rust port 10/n: player-data encryption (engine_net_encryption) with C/Rust parity |  |
| 13 | #545 | rust/net-encryption | rust/net-anticheat | Rust port 11/n: anti-cheat checks (engine_net_anticheat) with C/Rust parity |  |
| 14 | #546 | rust/net-anticheat | rust/net-lobby | Rust port 12/n: lobby system (engine_net_lobby) with C/Rust parity |  |
| 15 | #547 | rust/net-lobby | rust/net-property-replication | Rust port 13/n: property replication (engine_net_replication) with C/Rust parity |  |
| 16 | #548 | rust/net-property-replication | rust/net-content-sharing | Rust port 14/n: content sharing to Rust (engine_net_content) |  |
| 17 | #549 | rust/net-content-sharing | rust/net-udp-socket | Rust port 15/n: UDP sockets to Rust (engine_net_socket) |  |
| 18 | #550 | rust/net-udp-socket | rust/net-udp-transport | Rust port 16/n: UDP transport sockets to Rust (engine_net_udp) |  |
| 19 | #551 | rust/net-prediction | rust/net-prediction-fixes | Prediction follow-up: true identity quaternion and unit default mass (Rust + C reference) |  |
| 20 | #552 | rust/net-anticheat | rust/net-crypto-upgrade | Player data: ChaCha20-Poly1305 (format v2, HKDF keys, legacy read + migrate); passwords: A |  |
| 21 | #553 | rust/net-udp-transport | rust/net-connection-manager | Rust port 18/n: connection manager (engine_net_connection) with C/Rust parity |  |
| 22 | #555 | rust/net-connection-manager | rust/net-state-sync | Rust port 19/n: entity state sync (engine_net_state_sync) with C/Rust parity |  |
| 23 | #556 | rust/net-state-sync | rust/net-network-replication | Rust port 20/n: network snapshot replication (engine_net_snapshots) with C/Rust parity |  |
| 24 | #557 | launch/real-game | fix/gpu-skinning-compiles | gpu_skinning.c compiles in Engine on Linux+macOS (supersedes #554) |  |
| 25 | #558 | rust/gameplay-status-effects | rust/gameplay-projectile-hitbox | Move hitboxes and projectiles to Rust (engine_gameplay_combat) |  |
| 26 | #559 | rust/gameplay-status-effects | rust/gameplay-status-nan-fix | Status effects: NaN time step must not tick damage (parity fix) |  |
| 27 | #560 | rust/gameplay-projectile-hitbox | rust/gameplay-health | Move health components to Rust (engine_gameplay_health) |  |
| 28 | #561 | rust/gameplay-health | rust/gameplay-damage | Move damage system queue to Rust (engine_gameplay_damage) with a C/Rust parity test |  |
| 29 | #562 | rust/gameplay-damage | rust/gameplay-spell | Move spell combination registry to Rust (engine_gameplay_spell) with a C/Rust parity test |  |
| 30 | #563 | rust/gameplay-spell | rust/gameplay-item | Move item database (item_db.c) to Rust (engine_gameplay_item) with a C/Rust parity test |  |
| 31 | #564 | rust/gameplay-item | rust/gameplay-crafting | Move crafting system (crafting_system.c) to Rust (engine_gameplay_crafting) with a C/Rust  |  |
| 32 | #565 | rust/gameplay-crafting | rust/gameplay-food | Move food system to Rust (engine_gameplay_food) with a C/Rust parity test |  |
| 33 | #566 | rust/gameplay-food | rust/gameplay-player-combat | Move player_attack_entity to Rust (engine_gameplay_player_combat) with a C/Rust parity tes |  |
| 34 | #567 | rust/gameplay-player-combat | rust/gameplay-combat-system | Move combat system glue (combat_system_impl.c) to Rust with a C/Rust parity test |  |
| 35 | #568 | rust/gameplay-combat-system | rust/gameplay-abilities | Move gameplay ability system to Rust (engine_gameplay_abilities) |  |
| 36 | #569 | rust/gameplay-abilities | rust/gameplay-inventory | Move inventory containers to Rust (engine_gameplay_inventory) |  |
| 37 | #570 | rust/gameplay-inventory | rust/gameplay-save | Port save_system to Rust (stacked on #569) |  |
| 38 | #571 | rust/gameplay-save | rust/gameplay-dialogue | Port dialogue_system to Rust, heap storage (stacked on #570) |  |
| 39 | #572 | rust/gameplay-dialogue | rust/gameplay-replay | Port replay_system to Rust (stacked on #571) |  |
| 40 | #573 | rust/gameplay-replay | rust/gameplay-cinematics | Port cinematics to Rust with a parity driver |  |
| 41 | #574 | main | fix/damage-test-ecs-stub | Stub ecs_get_entity_by_id in the damage system test (Apple link fix) |  |
| 42 | #575 | main | fix/dialog-render-vec2-compare | Compare dialog test vec2 values by component (macOS test fix) |  |
| 43 | #576 | main | fix/editor-material-brace-main | Brace the texture-sample case in material_compiler.c (editor compile fix) |  |
| 44 | #577 | main | fix/tonemapping-format-name | Use the TextureFormat name in scope in tonemapping (test_tonemapping build fix) |  |
| 45 | #578 | main | fix/texture-format-typedef | Rename render_types.h's TextureFormat to RenderTextureFormat (reconcile the duplicate type |  |
| 46 | #579 | main | fix/save-system-compile | Make gameplay/save_system.c compile again (missing snprintf line and prototype) |  |
| 47 | #580 | fix/save-system-compile | fix/save-load-buffer-bound | Reject save headers larger than the 1 MiB buffer in load_game (stacked on the save compile |  |
| 48 | #581 | main | fix/connection-datagram-bound | Drop received datagrams whose payload length differs from the declared size (heap overflow |  |
| 49 | #582 | main | fix/ubsan-packet-header-align | Read and write PacketHeader through memcpy (UBSan misaligned access) |  |
| 50 | #583 | main | fix/ubsan-tcp-hostent | Resolve host names with getaddrinfo (UBSan misaligned load on macOS) |  |
| 51 | #584 | main | fix/physics-replay-header-typedef | Fix deterministic_replay.h typedef so the header compiles |  |
| 52 | #585 | main | fix/physics-replay-load-null | Harden the deterministic replay loader against corrupt files (hang, overflow, unchecked al |  |
| 53 | #586 | fix/physics-replay-load-null | fix/physics-replay-fuzz | Seeded mutation fuzzer for the deterministic replay loader |  |
| 54 | #587 | fix/save-load-buffer-bound | fix/save-system-fuzz | Seeded mutation fuzzer for the C save loader |  |
| 55 | #588 | main | fix/mesh-loader-header-decl | Make the OBJ mesh loader compile (duplicate declaration, wrong vertex type) |  |
| 56 | #589 | fix/mesh-loader-header-decl | fix/mesh-obj-fuzz | Seeded fuzzer for the OBJ mesh loader |  |
| 57 | #590 | main | fix/packet-decode-fuzz | Seeded fuzzer for the packet decoder (no findings) |  |
| 58 | #591 | main | fix/material-name-overflow | Bound the material name copy and fix the material loader's compile errors |  |
| 59 | #592 | main | fix/state-sync-delta-size | Reject a state-sync delta whose entity count does not match its payload |  |
| 60 | #593 | main | fix/rpc-process-fuzz | Seeded fuzzer for the RPC wire decoder (no findings) |  |
| 61 | #594 | main | fix/delta-apply-fuzz | Seeded fuzzer for the delta apply path (no findings) |  |
| 62 | #595 | main | fix/replication-snapshot-fuzz | Seeded fuzzer for the snapshot replication decoder (no findings) |  |
| 63 | #596 | main | fix/doc-generator-compile | Make the doc generator compile: restore a broken fprintf and gate inotify to Linux |  |
| 64 | #597 | fix/doc-generator-compile | fix/doc-signature-terminate | Terminate doc signature fields when strncpy truncates them (with test) |  |
| 65 | #598 | main | fix/cgltf-impl-include | Fix the cgltf implementation's include path so it compiles (with parse test) |  |
| 66 | #599 | main | fix/mega-terrain-includes | Mega terrain: add stdio and correct the config header path (partial; two compile errors re |  |
| 67 | #600 | main | fix/renderer-log-warn | renderer.c: use LOG_WARN (LOG_WARNING is undefined; partial, file still fails) |  |
| 68 | #601 | main | fix/material-compiler-case-decl | Material compiler: wrap the texture-sample case in braces so its declaration compiles |  |
| 69 | #602 | rust/gameplay-save | fix/rust-save-load-fuzz | Seeded fuzz test for the Rust save loader (mirrors the C save fuzzer) |  |
| 70 | #603 | rust/gameplay-replay | fix/rust-replay-load-fuzz | Seeded fuzz test for the Rust replay loader (mirrors the C replay fuzzer) |  |
| 71 | #604 | rust/net-protocol | fix/rust-protocol-header-property | Packet header codec: seeded property test and golden layout test (mirrors the C packet fuz |  |

Item count: 71 open PRs.

## Not in Rust, or not verified (owner decisions, logged in DECISIONS_FOR_REVIEW.md)

- [ ] post_processing: TextureDesc API drift across files, including tests/unit/post_processing/tonemapping_test.c (owner)
- [ ] mega_terrain: terrain_get_biome_at name clash with advanced_terrain.h:105 (owner)
- [ ] mega_terrain_advanced.c: fast_noise_lite.h not in tree (owner)
- [ ] stb_image_impl.c: stb_image.h not in tree (owner)
- [ ] blockgame: missing block/*.h and game_common.h (owner)
- [ ] physics demos: API mismatch (owner)
- [ ] renderer.c: Window has no is_valid; Framebuffer opaque (owner; PR #600 partial)
- [ ] gpu_skinning: shader_load_compute undefined (owner)
- [ ] mega_terrain_impl: erosion signature conflict (owner)
- [ ] EntityState pointer fields over the delta wire format (OWNER DECISION)
- [ ] file watcher on platforms other than Linux is not implemented (OWNER DECISION)
- [ ] 14 standard-header-only files not built, intentionally not PR'd (owner)
- [ ] Rust gameplay-cinematics has 0 Rust tests (no parity test yet)
- [ ] Rust golden tests exist only for engine_ecs and engine_math
- [x] Pi sanitizers: ASan cannot start on Pi kernel 6.18; UBSan only there. ASan coverage must come from the iMac. Evidence: ASan CHECK failure at sanitizer_allocator_primary64.h:131 on the Pi (save corruption test, with and without setarch -R); UBSan rerun passes ("save system corrupt tests: ok"); note in ~/work/results.tsv on the Pi.
- [ ] iMac parity run: restarted after a PATH fix; results pending
- [ ] Pi Rust test for PR #604 (queued behind pi.lock); not yet run

## Owner-only

- Merge order above; sessions cannot merge (auto mode blocks gh pr merge).
- Items above marked (owner) need a decision before they can close.

## Updates (2026-12-10)

- [ ] 12. 73 std-only unbuilt candidates (.c/.cpp whose includes are all <std>, not named in any build file). Exact set needs a CMake configure on the iMac (queued, configure-only). Owner.
- [ ] 13. PR #605 (finish/gameplay-cinematics-tests, base rust/gameplay-cinematics): 6 lifecycle tests, PC-verified. Needs iMac run of engine_gameplay_cinematics (queued in imac-lock; log ~/run/cin_test.log on the iMac).
- File watcher correction: every function in the file is an empty stub on all platforms, not only non-Linux.
- Header-only: 921 headers in the tracked tree have no same-stem source (dealforge scan on finish/gameplay-cinematics-tests). The count of 14 is NOT reproduced; treat that item as unverified.

## Results from shared directories: unverified (shared dir)

Re-labelled 2026-12-10 per the NETWORK.md rule (one fresh clone per proof run, SHA on the first log line). These results came from a shared folder that a job switches branches in, so they may mix sources. Treat each as unverified until rerun in an isolated clone.

- [ ] iMac parity driver, all rust/* branches: ~/run/parity_results.txt (driver ran in ~/work/parity). Includes the per-branch counts for rust/ecs, rust/gameplay-abilities (2 of 32), rust/gameplay-cinematics (4 of 37), and the other gameplay-* branches (2-4 failures each).
- [ ] iMac cinematics ctest at ce087856: ~/run/cin_ctest.log (shared ~/work/parity; the four failing tests include the three shared socket tests, which are macOS loopback timing per e-plunder).
- [ ] iMac cinematics ctest at f33b5ff9 (fix branch): ~/run/cin_fix_ctest.log (shared ~/work/parity). Superseded by the isolated run ~/run/cin_fix_iso.log.
- [ ] Pi manifest sanitizer/fuzz results: ~/work/results.tsv on the Pi (runner checked out ~/work/game_engine in place).
- [ ] Earlier iMac run in ~/work/game-engine-cin (6 passing tests): not a git repo, branch unidentified, not valid proof for PR #605.

Still valid (isolated clones): PR #605 cargo test, ~/run/pr605.log on the iMac (fresh clone ~/work/pr605). Verify the SHA on its first line before relying on it.

## Known base failures on every rust/* parity run (shared tests)

These three parity tests fail on the iMac on every branch, because each branch's `ctest -R parity` includes them. A rerun is judged only on failures beyond this list.

- test_server_perf_tracker_parity (macOS platform-call hash mismatch; fix/macos-perf-tracker-parity covers it)
- test_tcp_socket_parity (macOS ECONNREFUSED text and errno mismatch)
- test_udp_transport_parity (macOS loopback timing and stray ECONNREFUSED; fix/macos-socket-parity-settle, commit 9d32fac4, covers it, negative control pending)

Evidence: isolated runs at 653c4eb (rust/gameplay-abilities) and ce08785 (rust/gameplay-cinematics base) both fail exactly these three plus test_cinematics_parity on the cinematics base.
