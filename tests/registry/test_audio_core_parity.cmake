# Parity: the original audio core (src/engine/audio/audio_core.c) against the
# Rust port in libengine_rs (rust/engine_audio_core): the same seeded load,
# tone, play, stop, volume / pitch / pan, mix, pause / resume and init /
# shutdown sequences on each side. Every return value, log line, volume and
# voice count, and every mixed output sample (by bits) must match.
engine_rs_add_parity_test(test_audio_core_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/audio_core_parity_test.c
    C_SOURCES ${ENGINE_RS_AUDIO_CORE_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_AUDIO_CORE_SYMBOLS})
set_tests_properties(test_audio_core_parity PROPERTIES TIMEOUT 300)
