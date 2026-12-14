# Lumen card placement registry: C reference (card_placement.c) vs the Rust
# port (rust/engine_lighting_card_placement).
engine_rs_add_parity_test(test_card_placement_parity STRICT
    SOURCE ${CMAKE_SOURCE_DIR}/tests/parity/card_placement_parity_test.c
    C_SOURCES ${ENGINE_RS_LIGHTING_CARD_PLACEMENT_C_REFERENCE_SOURCES}
    SYMBOLS ${ENGINE_RS_LIGHTING_CARD_PLACEMENT_SYMBOLS})
set_tests_properties(test_card_placement_parity PROPERTIES TIMEOUT 300)
